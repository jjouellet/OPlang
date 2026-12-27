import { randomBytes, timingSafeEqual } from "node:crypto";
import { isIPv6 } from "node:net";
import express, { type NextFunction, type Request, type Response } from "express";
import type pg from "pg";
import {
  checkPassword, createSession, currentUser, dummyHash, endSession, hashPassword, setSessionCookie, type User,
} from "./auth.js";
import { migrate, pool, transaction, type Db } from "./db.js";
import { forbidden, HttpError, notFound } from "./errors.js";
import { html } from "./html.js";
import { attempt, undo } from "./limit.js";
import { readUpload } from "./upload.js";
import {
  accountForm, accountPage, details, kinds, layout, listPage, paperForm, paperPage, sharedPage, stylesheet,
  type FileEntry, type Paper, type PaperFields, type Role, type ShareEntry,
} from "./views.js";

const baseUrl = new URL(process.env.BASE_URL ?? "https://papers.test").origin;
const host = new URL(baseUrl).host;

const app = express();
app.disable("x-powered-by");
app.disable("etag");

app.use((req, res, next) => {
  res.set({
    "Content-Security-Policy": "default-src 'none'; style-src 'self'; form-action 'self'; frame-ancestors 'none'; base-uri 'none'",
    "X-Content-Type-Options": "nosniff",
    "X-Frame-Options": "DENY",
    "Referrer-Policy": "same-origin",
    "Cross-Origin-Opener-Policy": "same-origin",
    "Cross-Origin-Resource-Policy": "same-origin",
    "Strict-Transport-Security": "max-age=31536000",
    "Cache-Control": "no-store",
  });
  if (req.headers.host?.toLowerCase() !== host) return void res.status(421).type("text").send("Wrong host.");
  // Forms sent from another site are refused. Signed-in forms also carry a token.
  if (req.method !== "GET" && req.method !== "HEAD") {
    const origin = req.headers.origin;
    const site = req.headers["sec-fetch-site"];
    if ((origin !== undefined && origin !== baseUrl) || (site !== undefined && site !== "same-origin" && site !== "none")) {
      return next(forbidden());
    }
  }
  next();
});

app.get("/style.css", (_req, res) => {
  res.set("Cache-Control", "max-age=3600").type("css").send(stylesheet);
});

app.use(express.urlencoded({ extended: false, limit: "256kb", parameterLimit: 30, inflate: false }));

// Helpers

function send(res: Response, status: number, page: string): void {
  res.status(status).type("html").send(page);
}

/** One value of a form or of the query. A missing one is empty. */
function value(source: unknown, name: string): string {
  const v = (source as Record<string, unknown> | undefined)?.[name];
  if (v === undefined) return "";
  if (typeof v !== "string" || v.includes("\0")) throw new HttpError(400, `The field ${name} is not valid.`);
  return v.toWellFormed();
}

function idFrom(req: Request): string {
  const id = String(req.params.id);
  if (!/^[1-9][0-9]{0,17}$/.test(id)) throw notFound();
  return id;
}

/** The address of the visitor: the one that the proxy added last. IPv6 is counted per network. */
function visitor(req: Request): string {
  const forwarded = req.headers["x-forwarded-for"];
  const last = (typeof forwarded === "string" ? forwarded.split(",").pop()!.trim() : "") || (req.socket.remoteAddress ?? "");
  if (!isIPv6(last) || last.includes(".")) return last;
  const [head = "", tail] = last.split("::");
  const groups = head ? head.split(":") : [];
  if (tail !== undefined) {
    const end = tail ? tail.split(":") : [];
    while (groups.length + end.length < 8) groups.push("0");
    groups.push(...end);
  }
  return groups.slice(0, 4).map((g) => parseInt(g, 16).toString(16)).join(":");
}

function checkCsrf(user: User, token: string): void {
  const given = Buffer.from(token);
  const expected = Buffer.from(user.csrf);
  if (given.length !== expected.length || !timingSafeEqual(given, expected)) {
    throw new HttpError(403, "This form is out of date. Open the page again and retry.");
  }
}

type Handler = (req: Request, res: Response, user: User) => Promise<void> | void;

/** A route for people who are signed in. Every POST needs the token of the session. */
function signedIn(handler: Handler, multipart = false) {
  return async (req: Request, res: Response) => {
    const user = await currentUser(req);
    if (!user) return res.redirect(303, "/login");
    res.locals.user = user;
    if (req.method === "POST" && !multipart) checkCsrf(user, value(req.body, "csrf"));
    await handler(req, res, user);
  };
}

const columns = `p.id, p.owner_id, p.title, p.kind, coalesce(p.amount::text, '') AS amount,
  coalesce(to_char(p.ends, 'YYYY-MM-DD'), '') AS ends, p.notes, p.version, p.link_token`;

/**
 * The paper and what this person may do with it. With `lock`, the paper stays as it is until
 * the transaction ends: all changes to a paper, its files and its shares take this lock.
 */
async function access(db: Db, paperId: string, user: User, need: Role, lock = false): Promise<{ paper: Paper; role: Role }> {
  const paper = (await db.query<Paper>(`SELECT ${columns} FROM papers p WHERE p.id = $1${lock ? " FOR UPDATE" : ""}`, [paperId])).rows[0];
  if (!paper) throw notFound();
  let role: Role = "owner";
  if (paper.owner_id !== user.id) {
    const share = (await db.query<{ can_edit: boolean }>(
      "SELECT can_edit FROM shares WHERE paper_id = $1 AND user_id = $2", [paperId, user.id])).rows[0];
    if (!share) throw notFound();
    role = share.can_edit ? "edit" : "read";
  }
  if ((need === "owner" && role !== "owner") || (need === "edit" && role === "read")) throw forbidden();
  return { paper, role };
}

function withPaper<T>(paperId: string, user: User, need: Role, work: (client: pg.PoolClient, paper: Paper) => Promise<T>): Promise<T> {
  return transaction(async (client) => work(client, (await access(client, paperId, user, need, true)).paper));
}

async function showPaper(res: Response, user: User, paperId: string, status = 200, error?: string): Promise<void> {
  const { paper, role } = await access(pool, paperId, user, "read");
  const files = (await pool.query<FileEntry>("SELECT id, name FROM files WHERE paper_id = $1 ORDER BY id", [paperId])).rows;
  const shares = role === "owner"
    ? (await pool.query<ShareEntry>(
        "SELECT u.email, s.can_edit FROM shares s JOIN users u ON u.id = s.user_id WHERE s.paper_id = $1 ORDER BY u.email", [paperId])).rows
    : [];
  send(res, status, layout(paper.title, user, paperPage(user, { paper, role, files, shares, baseUrl, error })));
}

/** Does a change, and shows the page of the paper with the reason if it is refused as wrong input. */
async function orShowPaper(res: Response, user: User, paperId: string, change: () => Promise<void>): Promise<void> {
  try {
    await change();
  } catch (err) {
    if (err instanceof HttpError && [400, 409, 413, 429].includes(err.status)) {
      return showPaper(res, user, paperId, err.status, err.message);
    }
    throw err;
  }
  res.redirect(303, `/papers/${paperId}`);
}

function readPaperForm(body: unknown): { fields: PaperFields; problem?: string } {
  const fields: PaperFields = {
    title: value(body, "title").trim(),
    kind: value(body, "kind"),
    amount: value(body, "amount").trim(),
    ends: value(body, "ends").trim(),
    notes: value(body, "notes").replace(/\r\n?/g, "\n"),
  };
  const date = /^(\d{4})-(\d{2})-(\d{2})$/.exec(fields.ends);
  const realDate = date !== null && date[1] !== "0000" && !Number.isNaN(Date.parse(fields.ends))
    && new Date(fields.ends).toISOString().startsWith(fields.ends);
  let problem: string | undefined;
  if (!fields.title || [...fields.title].length > 120) problem = "The title needs 1 to 120 characters.";
  else if (/\p{Cc}/u.test(fields.title)) problem = "The title has to be on one line.";
  else if (!(kinds as readonly string[]).includes(fields.kind)) problem = "Choose a kind.";
  else if (fields.amount && !/^\d{1,7}(\.\d{1,2})?$/.test(fields.amount)) problem = "The amount has to be from 0 to 9999999.99, with at most two decimals.";
  else if (fields.ends && !realDate) problem = "The date has to be a real date, like 2027-03-31.";
  else if ([...fields.notes].length > 10_000) problem = "The notes can have at most 10,000 characters.";
  return { fields, problem };
}

const paperValues = (f: PaperFields) => [f.title, f.kind, f.amount || null, f.ends || null, f.notes];

// Accounts

app.get("/", async (req, res) => {
  res.redirect(303, (await currentUser(req)) ? "/papers" : "/login");
});

app.get("/register", async (req, res) => {
  const user = await currentUser(req);
  send(res, 200, layout("Register", user, accountForm("/register")));
});

app.get("/login", async (req, res) => {
  const user = await currentUser(req);
  send(res, 200, layout("Sign in", user, accountForm("/login")));
});

const normalEmail = (email: string) => email.trim().toLowerCase();

function passwordProblem(password: string): string | undefined {
  const length = [...password].length;
  if (length < 10) return "The password needs at least 10 characters.";
  if (length > 1000) return "The password can have at most 1000 characters.";
  return undefined;
}

async function signIn(req: Request, res: Response, userId: string, passwordHash: string): Promise<void> {
  await endSession(req, res);
  const token = await createSession(pool, userId, passwordHash);
  if (!token) throw new HttpError(401, "Wrong email address or password.");
  setSessionCookie(res, token);
  res.redirect(303, "/papers");
}

app.post("/register", async (req, res) => {
  const email = normalEmail(value(req.body, "email"));
  const password = value(req.body, "password");
  try {
    if (email.length > 254 || !/^[^\s@\p{Cc}]+@[^\s@\p{Cc}]+$/u.test(email)) throw new HttpError(400, "Give a valid email address.");
    const problem = passwordProblem(password);
    if (problem) throw new HttpError(400, problem);
    attempt(`register:${visitor(req)}`, 30, 60);
    const hash = await hashPassword(password);
    const { rows } = await pool.query<{ id: string }>(
      "INSERT INTO users (email, password) VALUES ($1, $2) ON CONFLICT (email) DO NOTHING RETURNING id", [email, hash]);
    if (!rows[0]) throw new HttpError(400, "There is already an account with this address.");
    await signIn(req, res, rows[0].id, hash);
  } catch (err) {
    if (!(err instanceof HttpError)) throw err;
    send(res, err.status, layout("Register", undefined, accountForm("/register", email, err.message)));
  }
});

app.post("/login", async (req, res) => {
  const email = normalEmail(value(req.body, "email"));
  const password = value(req.body, "password");
  try {
    const wrong = new HttpError(401, "Wrong email address or password.");
    if (email.length > 254 || password.length > 2000) throw wrong;
    const address = visitor(req);
    const keys: [string, number][] = [
      [`login:${address} ${email}`, 10], [`login-from:${address}`, 50], [`login-to:${email}`, 100],
    ];
    // Counted before the password is checked, so that many at once do not get through.
    for (const [key, max] of keys) attempt(key, max, 15);
    const account = (await pool.query<{ id: string; password: string }>("SELECT id, password FROM users WHERE email = $1", [email])).rows[0];
    const right = await checkPassword(password, account?.password ?? dummyHash);
    if (!account || !right) throw wrong;
    for (const [key] of keys) undo(key);
    await signIn(req, res, account.id, account.password);
  } catch (err) {
    if (!(err instanceof HttpError)) throw err;
    send(res, err.status, layout("Sign in", undefined, accountForm("/login", email, err.message)));
  }
});

app.post("/logout", async (req, res) => {
  const user = await currentUser(req);
  if (user) {
    checkCsrf(user, value(req.body, "csrf"));
    await endSession(req, res);
  }
  res.redirect(303, "/login");
});

app.get("/account", signedIn((_req, res, user) => {
  send(res, 200, layout("Account", user, accountPage(user)));
}));

app.post("/account/password", signedIn(async (req, res, user) => {
  const current = value(req.body, "current");
  const next = value(req.body, "new");
  try {
    const problem = passwordProblem(next);
    if (problem) throw new HttpError(400, problem);
    const wrong = new HttpError(400, "The current password is wrong.");
    if (current.length > 2000) throw wrong;
    attempt(`password:${user.id}`, 10, 15);
    const old = (await pool.query<{ password: string }>("SELECT password FROM users WHERE id = $1", [user.id])).rows[0]!.password;
    if (!(await checkPassword(current, old))) throw wrong;
    undo(`password:${user.id}`);
    const hash = await hashPassword(next);
    const token = await transaction(async (client) => {
      const changed = await client.query("UPDATE users SET password = $1 WHERE id = $2 AND password = $3", [hash, user.id, old]);
      if (!changed.rowCount) throw new HttpError(409, "The password was changed in the meantime.");
      const ours = await client.query("SELECT 1 FROM sessions WHERE token_hash = $1", [user.tokenHash]);
      if (!ours.rowCount) throw new HttpError(403, "You were signed out in the meantime.");
      await client.query("DELETE FROM sessions WHERE user_id = $1", [user.id]);
      return createSession(client, user.id, hash);
    });
    setSessionCookie(res, token!);
    res.redirect(303, "/account");
  } catch (err) {
    if (!(err instanceof HttpError)) throw err;
    send(res, err.status, layout("Account", user, accountPage(user, err.message)));
  }
}));

// Papers

const perPage = 20;

app.get("/papers", signedIn(async (req, res, user) => {
  const q = value(req.query, "q");
  const kind = value(req.query, "kind");
  const pageText = value(req.query, "page") || "1";
  if (q.length > 500) throw new HttpError(400, "The search is too long.");
  if (kind && !(kinds as readonly string[]).includes(kind)) throw new HttpError(400, "There is no such kind.");
  if (!/^[1-9][0-9]{0,8}$/.test(pageText)) throw new HttpError(400, "There is no such page.");
  const page = Number(pageText);
  const words = q.split(/\s+/).filter(Boolean);
  const where = `owner_id = $1 AND ($2 = '' OR kind = $2)
    AND NOT EXISTS (SELECT 1 FROM unnest($3::text[]) AS word
      WHERE strpos(lower(title), lower(word)) = 0 AND strpos(lower(notes), lower(word)) = 0)`;
  const params = [user.id, kind, words];
  const sums = (await pool.query<{ count: string; total: string }>(
    `SELECT count(*) AS count, coalesce(sum(amount), 0)::numeric(30,2)::text AS total FROM papers WHERE ${where}`, params)).rows[0]!;
  const papers = (await pool.query<{ id: string; title: string }>(
    `SELECT id, title FROM papers WHERE ${where} ORDER BY id DESC LIMIT $4 OFFSET $5`,
    [...params, perPage, (page - 1) * perPage])).rows;
  const listing = { q, kind, page, papers, ...sums, more: page * perPage < Number(sums.count) };
  send(res, 200, layout("My papers", user, listPage(listing)));
}));

const empty: PaperFields = { title: "", kind: "contract", amount: "", ends: "", notes: "" };

app.get("/papers/new", signedIn((_req, res, user) => {
  send(res, 200, layout("New paper", user, paperForm(user, "/papers", empty)));
}));

app.post("/papers", signedIn(async (req, res, user) => {
  const { fields, problem } = readPaperForm(req.body);
  if (problem) return send(res, 400, layout("New paper", user, paperForm(user, "/papers", fields, undefined, problem)));
  const { rows } = await pool.query<{ id: string }>(
    "INSERT INTO papers (owner_id, title, kind, amount, ends, notes) VALUES ($1, $2, $3, $4, $5, $6) RETURNING id",
    [user.id, ...paperValues(fields)]);
  res.redirect(303, `/papers/${rows[0]!.id}`);
}));

app.get("/papers/:id", signedIn(async (req, res, user) => {
  await showPaper(res, user, idFrom(req));
}));

app.get("/papers/:id/edit", signedIn(async (req, res, user) => {
  const { paper } = await access(pool, idFrom(req), user, "edit");
  send(res, 200, layout("Edit paper", user, html`<p><a href="/papers/${paper.id}">Back to the paper</a></p>
${paperForm(user, `/papers/${paper.id}`, paper, paper.version)}`));
}));

app.post("/papers/:id", signedIn(async (req, res, user) => {
  const id = idFrom(req);
  await access(pool, id, user, "edit");
  const { fields, problem } = readPaperForm(req.body);
  const version = value(req.body, "version");
  const refuse = (status: number, message: string) => send(res, status, layout("Edit paper", user,
    html`<p><a href="/papers/${id}">Back to the paper</a></p>
${paperForm(user, `/papers/${id}`, fields, version, message)}`));
  if (problem) return refuse(400, problem);
  const saved = await withPaper(id, user, "edit", async (client, paper) => {
    if (version !== String(paper.version)) return false;
    await client.query(
      "UPDATE papers SET title = $2, kind = $3, amount = $4, ends = $5, notes = $6, version = version + 1 WHERE id = $1",
      [id, ...paperValues(fields)]);
    return true;
  });
  if (!saved) return refuse(409, "This paper was changed since you opened the form, so nothing is saved. Open the paper again to see how it is now.");
  res.redirect(303, `/papers/${id}`);
}));

app.post("/papers/:id/delete", signedIn(async (req, res, user) => {
  const id = idFrom(req);
  await withPaper(id, user, "owner", async (client) => {
    await client.query("DELETE FROM papers WHERE id = $1", [id]);
  });
  res.redirect(303, "/papers");
}));

// Files

const uploading = new Map<string, number>();
let uploads = 0;

app.post("/papers/:id/files", signedIn(async (req, res, user) => {
  const id = idFrom(req);
  await access(pool, id, user, "edit");
  const mine = uploading.get(user.id) ?? 0;
  if (mine >= 5 || uploads >= 50) throw new HttpError(429, "Too many uploads at once. Try again in a moment.");
  uploading.set(user.id, mine + 1);
  uploads++;
  try {
    await orShowPaper(res, user, id, async () => {
      const { fields, file } = await readUpload(req);
      checkCsrf(user, fields.get("csrf") ?? "");
      if (!file) throw new HttpError(400, "Choose a file.");
      await withPaper(id, user, "edit", async (client) => {
        const { rows } = await client.query<{ n: number }>("SELECT count(*)::int AS n FROM files WHERE paper_id = $1", [id]);
        if (rows[0]!.n >= 5) throw new HttpError(400, "A paper can have at most 5 files.");
        await client.query("INSERT INTO files (paper_id, name, data) VALUES ($1, $2, $3)", [id, file.name, file.data]);
      });
    });
  } finally {
    uploads--;
    const left = uploading.get(user.id)! - 1;
    if (left) uploading.set(user.id, left);
    else uploading.delete(user.id);
  }
}, true));

async function paperOfFile(fileId: string): Promise<string> {
  const row = (await pool.query<{ paper_id: string }>("SELECT paper_id FROM files WHERE id = $1", [fileId])).rows[0];
  if (!row) throw notFound();
  return row.paper_id;
}

app.get("/files/:id", signedIn(async (req, res, user) => {
  const fileId = idFrom(req);
  await access(pool, await paperOfFile(fileId), user, "read");
  const file = (await pool.query<{ name: string; data: Buffer }>("SELECT name, data FROM files WHERE id = $1", [fileId])).rows[0];
  if (!file) throw notFound();
  // Always a download of unknown type, so that nothing in a file runs as part of this site.
  const encoded = encodeURIComponent(file.name).replace(/['()*]/g, (c) => "%" + c.charCodeAt(0).toString(16).toUpperCase());
  res.set({
    "Content-Type": "application/octet-stream",
    "Content-Disposition": `attachment; filename="${file.name.replace(/[^\x20-\x7e]|["\\]/g, "_")}"; filename*=UTF-8''${encoded}`,
    "Content-Security-Policy": "default-src 'none'; sandbox",
  });
  res.end(file.data);
}));

app.post("/files/:id/delete", signedIn(async (req, res, user) => {
  const fileId = idFrom(req);
  const paperId = await paperOfFile(fileId);
  await withPaper(paperId, user, "edit", async (client) => {
    await client.query("DELETE FROM files WHERE id = $1 AND paper_id = $2", [fileId, paperId]);
  });
  res.redirect(303, `/papers/${paperId}`);
}));

// Sharing

app.get("/shared", signedIn(async (_req, res, user) => {
  const { rows } = await pool.query<{ id: string; title: string; email: string }>(
    `SELECT p.id, p.title, u.email FROM shares s JOIN papers p ON p.id = s.paper_id JOIN users u ON u.id = p.owner_id
     WHERE s.user_id = $1 ORDER BY p.id DESC`, [user.id]);
  send(res, 200, layout("Shared with me", user, sharedPage(rows)));
}));

app.post("/papers/:id/share", signedIn(async (req, res, user) => {
  const id = idFrom(req);
  await access(pool, id, user, "owner");
  const email = normalEmail(value(req.body, "email"));
  const canEdit = value(req.body, "can_edit") !== "";
  await orShowPaper(res, user, id, () => withPaper(id, user, "owner", async (client) => {
    // Limits how fast somebody can find out which addresses have an account.
    attempt(`share:${user.id}`, 30, 60);
    const other = (await client.query<{ id: string }>("SELECT id FROM users WHERE email = $1", [email])).rows[0];
    if (!other) throw new HttpError(400, "There is no account with this address.");
    if (other.id === user.id) throw new HttpError(400, "This paper is already yours.");
    await client.query(
      `INSERT INTO shares (paper_id, user_id, can_edit) VALUES ($1, $2, $3)
       ON CONFLICT (paper_id, user_id) DO UPDATE SET can_edit = excluded.can_edit`, [id, other.id, canEdit]);
    undo(`share:${user.id}`);
  }));
}));

app.post("/papers/:id/unshare", signedIn(async (req, res, user) => {
  const id = idFrom(req);
  const email = normalEmail(value(req.body, "email"));
  await withPaper(id, user, "owner", async (client) => {
    await client.query("DELETE FROM shares WHERE paper_id = $1 AND user_id = (SELECT id FROM users WHERE email = $2)", [id, email]);
  });
  res.redirect(303, `/papers/${id}`);
}));

// The link for someone without an account

app.post("/papers/:id/link", signedIn(async (req, res, user) => {
  const id = idFrom(req);
  await withPaper(id, user, "owner", async (client) => {
    await client.query("UPDATE papers SET link_token = coalesce(link_token, $2) WHERE id = $1", [id, randomBytes(32).toString("base64url")]);
  });
  res.redirect(303, `/papers/${id}`);
}));

app.post("/papers/:id/unlink", signedIn(async (req, res, user) => {
  const id = idFrom(req);
  await withPaper(id, user, "owner", async (client) => {
    await client.query("UPDATE papers SET link_token = NULL WHERE id = $1", [id]);
  });
  res.redirect(303, `/papers/${id}`);
}));

app.get("/p/:token", async (req, res) => {
  const token = String(req.params.token);
  if (!/^[A-Za-z0-9_-]{43}$/.test(token)) throw notFound();
  const paper = (await pool.query<Paper>(`SELECT ${columns} FROM papers p WHERE p.link_token = $1`, [token])).rows[0];
  if (!paper) throw notFound();
  res.set({ "Referrer-Policy": "no-referrer", "X-Robots-Tag": "noindex, nofollow" });
  send(res, 200, layout(paper.title, undefined, details(paper), true));
});

// Errors

app.use(() => {
  throw notFound();
});

app.use(async (err: unknown, req: Request, res: Response, next: NextFunction) => {
  const given = (err as { status?: unknown }).status;
  const status = typeof given === "number" && given >= 400 && given < 500 ? given : err instanceof HttpError ? err.status : 500;
  if (status === 500) {
    // Without the details of database errors, which can quote what people have saved.
    const e = err as { code?: string; stack?: string };
    console.error("request failed:", e.code ?? "", e.stack ?? String(err));
  }
  if (res.headersSent) return next(err);
  const message = err instanceof HttpError ? err.message : status === 500 ? "Something went wrong." : "The request was not accepted.";
  // A page for somebody who is signed in has the way to sign out, also when it says no.
  const user = (res.locals.user as User | undefined) ?? (await currentUser(req).catch(() => undefined));
  send(res, status, layout(status === 404 ? "Not found" : "Not possible", user, html`<p>${message}</p><p><a href="/">Go to the start</a></p>`));
});

await migrate();
const server = app.listen(Number(process.env.PORT ?? 8080), process.env.HOST ?? "0.0.0.0", (err) => {
  if (err) throw err;
  console.log("Papers is listening.");
});
server.headersTimeout = 15_000;
server.requestTimeout = 60_000;

for (const signal of ["SIGTERM", "SIGINT"] as const) {
  process.on(signal, () => {
    server.close(() => void pool.end().then(() => process.exit(0)));
    server.closeIdleConnections();
    setTimeout(() => process.exit(0), 5_000).unref();
  });
}
