import { createHash, randomBytes, scrypt, timingSafeEqual } from "node:crypto";
import type { Request, Response } from "express";
import { pool, type Db } from "./db.js";
import { HttpError } from "./errors.js";

// Passwords

const cost = { N: 2 ** 15, r: 8, p: 3 };
let running = 0;
const waiting: (() => void)[] = [];

/** At most three hashes at once, so that they cannot use up the memory. */
async function derive(password: string, salt: Buffer, N: number, r: number, p: number): Promise<Buffer> {
  if (running >= 3) {
    if (waiting.length >= 100) throw new HttpError(503, "The site is busy. Try again in a moment.");
    await new Promise<void>((resolve) => waiting.push(resolve));
  } else running++;
  try {
    return await new Promise<Buffer>((resolve, reject) =>
      scrypt(password, salt, 32, { N, r, p, maxmem: 64 * 1024 * 1024 }, (err, key) => (err ? reject(err) : resolve(key))));
  } finally {
    const next = waiting.shift();
    if (next) next();
    else running--;
  }
}

export async function hashPassword(password: string): Promise<string> {
  const salt = randomBytes(16);
  const key = await derive(password, salt, cost.N, cost.r, cost.p);
  return ["scrypt", cost.N, cost.r, cost.p, salt.toString("base64"), key.toString("base64")].join("$");
}

export async function checkPassword(password: string, stored: string): Promise<boolean> {
  const [, N, r, p, salt, key] = stored.split("$");
  const expected = Buffer.from(key!, "base64");
  const actual = await derive(password, Buffer.from(salt!, "base64"), Number(N), Number(r), Number(p));
  return timingSafeEqual(actual, expected);
}

/** Compared against when there is no account, so that both cases take as long. */
export const dummyHash = await hashPassword(randomBytes(32).toString("hex"));

// Sessions

const cookieName = "__Host-session";
const days = 30;
const cookieOptions = { httpOnly: true, secure: true, sameSite: "lax", path: "/" } as const;

export interface User { id: string; email: string; tokenHash: Buffer; csrf: string }

const sha256 = (text: string) => createHash("sha256").update(text).digest();

function sessionToken(req: Request): string | undefined {
  for (const part of (req.headers.cookie ?? "").split(";")) {
    const [name, value] = part.trim().split("=", 2);
    if (name === cookieName && value && /^[A-Za-z0-9_-]{43}$/.test(value)) return value;
  }
  return undefined;
}

export async function currentUser(req: Request): Promise<User | undefined> {
  const token = sessionToken(req);
  if (!token) return undefined;
  const tokenHash = sha256(token);
  const { rows } = await pool.query<{ id: string; email: string }>(
    "SELECT u.id, u.email FROM sessions s JOIN users u ON u.id = s.user_id WHERE s.token_hash = $1 AND s.expires > now()",
    [tokenHash]);
  const row = rows[0];
  return row && { ...row, tokenHash, csrf: sha256("csrf:" + token).toString("base64url") };
}

/**
 * Makes a session, but only while the password is still the one that was checked:
 * a sign-in that runs while the password changes must not survive the change.
 */
export async function createSession(db: Db, userId: string, passwordHash: string): Promise<string | undefined> {
  const token = randomBytes(32).toString("base64url");
  const { rowCount } = await db.query(
    `INSERT INTO sessions (token_hash, user_id, expires)
     SELECT $1, id, now() + make_interval(days => $4) FROM users WHERE id = $2 AND password = $3 FOR SHARE`,
    [sha256(token), userId, passwordHash, days]);
  return rowCount ? token : undefined;
}

export function setSessionCookie(res: Response, token: string): void {
  res.cookie(cookieName, token, { ...cookieOptions, maxAge: days * 86_400_000 });
}

export async function endSession(req: Request, res: Response): Promise<void> {
  const token = sessionToken(req);
  if (token) await pool.query("DELETE FROM sessions WHERE token_hash = $1", [sha256(token)]);
  res.clearCookie(cookieName, cookieOptions);
}

setInterval(() => {
  pool.query("DELETE FROM sessions WHERE expires <= now()").catch((err: Error) => console.error(err.message));
}, 3_600_000).unref();
