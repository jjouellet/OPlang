import busboy from "busboy";
import type { Request } from "express";
import { HttpError } from "./errors.js";

export const maxFile = 1_000_000;
const maxBody = maxFile + 100_000;

export interface Upload { fields: Map<string, string>; file?: { name: string; data: Buffer } }

/** Browsers write quotes and line breaks in file names as %22, %0D and %0A. */
function fileName(raw: string): string {
  const name = raw.replaceAll("%22", '"').replace(/[\p{Cc}\u202a-\u202e\u2066-\u2069]/gu, "").toWellFormed();
  return [...name].slice(0, 255).join("");
}

export function readUpload(req: Request): Promise<Upload> {
  return new Promise((resolve, reject) => {
    const tooLarge = () => new HttpError(413, "A file can be at most 1,000,000 bytes.");
    const bad = () => new HttpError(400, "The upload could not be read.");
    if (Number(req.headers["content-length"] ?? 0) > maxBody) return reject(tooLarge());
    // Anything else was read already, and a request that was broken off never ends.
    if (!req.is("multipart/form-data") || req.destroyed) return reject(bad());
    let parser: busboy.Busboy;
    try {
      parser = busboy({
        headers: req.headers,
        defParamCharset: "utf8",
        limits: { fileSize: maxFile + 1, files: 1, fields: 5, fieldSize: 1000, parts: 6 },
      });
    } catch {
      return reject(bad());
    }
    const result: Upload = { fields: new Map() };
    let received = 0;
    const fail = (err: Error) => { req.unpipe(parser); req.resume(); reject(err); };
    req.on("data", (chunk: Buffer) => { received += chunk.length; if (received > maxBody) fail(tooLarge()); });
    req.on("close", () => { if (!req.complete) reject(bad()); });
    parser.on("field", (name, value) => result.fields.set(name, value));
    parser.on("file", (name, stream, info) => {
      const chunks: Buffer[] = [];
      stream.on("data", (chunk: Buffer) => chunks.push(chunk));
      stream.on("error", () => fail(bad()));
      stream.on("end", () => {
        const filename = fileName(info.filename ?? "");
        if (name === "file" && filename) result.file = { name: filename, data: Buffer.concat(chunks) };
      });
    });
    parser.on("error", () => fail(bad()));
    parser.on("close", () => {
      if (result.file && result.file.data.length > maxFile) reject(tooLarge());
      else resolve(result);
    });
    req.pipe(parser);
  });
}
