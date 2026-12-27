import type { User } from "./auth.js";
import { html, Html } from "./html.js";

export const kinds = ["contract", "receipt", "guarantee", "other"] as const;

export interface PaperFields { title: string; kind: string; amount: string; ends: string; notes: string }
export interface Paper extends PaperFields { id: string; owner_id: string; version: number; link_token: string | null }
export interface FileEntry { id: string; name: string }
export interface ShareEntry { email: string; can_edit: boolean }
export type Role = "owner" | "edit" | "read";

export const stylesheet = `body{font-family:system-ui,sans-serif;max-width:40rem;margin:1rem auto;padding:0 1rem;line-height:1.5}
nav{display:flex;gap:1rem;flex-wrap:wrap;align-items:center}
label{display:block}
input,select,textarea{font:inherit;max-width:100%}
textarea{width:100%}
form{margin:.5rem 0}
.notes{white-space:pre-wrap;overflow-wrap:anywhere;font:inherit}
h1,li,dd,a{overflow-wrap:anywhere}
.error{color:#a00}
`;

const csrfField = (user: User) => html`<input type="hidden" name="csrf" value="${user.csrf}">`;

export function layout(title: string, user: User | undefined, body: Html, bare = false): string {
  const nav = bare ? null : user
    ? html`<nav><a href="/papers">My papers</a> <a href="/papers/new">New paper</a> <a href="/shared">Shared with me</a> <a href="/account">Account</a>
<form method="post" action="/logout">${csrfField(user)}<button>Sign out</button></form></nav>`
    : html`<nav><a href="/login">Sign in</a> <a href="/register">Register</a></nav>`;
  return html`<!doctype html>
<html lang="en">
<head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><title>${title} - Papers</title><link rel="stylesheet" href="/style.css"></head>
<body>
${nav}
<main>
<h1>${title}</h1>
${body}
</main>
</body>
</html>
`.text;
}

const errorLine = (error?: string) => error && html`<p class="error" role="alert">${error}</p>`;

export function accountForm(action: "/register" | "/login", email = "", error?: string): Html {
  const register = action === "/register";
  return html`${errorLine(error)}
<form method="post" action="${action}">
<p><label for="email">Email address</label><input id="email" name="email" type="email" value="${email}" autocomplete="username" maxlength="254" required></p>
<p><label for="password">Password${register ? " (at least 10 characters)" : ""}</label><input id="password" name="password" type="password" autocomplete="${register ? "new-password" : "current-password"}" required></p>
<p><button>${register ? "Register" : "Sign in"}</button></p>
</form>
<p>${register ? html`<a href="/login">I already have an account</a>` : html`<a href="/register">Make an account</a>`}</p>`;
}

export function accountPage(user: User, error?: string): Html {
  return html`${errorLine(error)}
<p>You are signed in as <strong>${user.email}</strong>.</p>
<h2>Change password</h2>
<form method="post" action="/account/password">${csrfField(user)}
<p><label for="current">Current password</label><input id="current" name="current" type="password" autocomplete="current-password" required></p>
<p><label for="new">New password (at least 10 characters)</label><input id="new" name="new" type="password" autocomplete="new-password" required></p>
<p><button>Change password</button></p>
</form>
<p>Changing it signs out all your other devices.</p>`;
}

export interface Listing {
  q: string; kind: string; count: string; total: string; page: number; more: boolean;
  papers: { id: string; title: string }[];
}

export function listPage(l: Listing): Html {
  const link = (page: number) => "/papers?" + new URLSearchParams({ q: l.q, kind: l.kind, page: String(page) }).toString();
  return html`<form method="get" action="/papers" role="search">
<p><label for="q">Search</label><input id="q" name="q" type="search" value="${l.q}" maxlength="500"></p>
<p><label for="kind">Kind</label><select id="kind" name="kind"><option value="">All kinds</option>${kinds.map((k) => html`<option value="${k}"${k === l.kind && html` selected`}>${k}</option>`)}</select></p>
<p><button>Search</button></p>
</form>
<p>Papers: <span id="count">${l.count}</span></p>
<p>Total amount: <span id="total">${l.total}</span></p>
<ul>${l.papers.map((p) => html`<li><a href="/papers/${p.id}">${p.title}</a></li>`)}</ul>
<p>${l.page > 1 && html`<a rel="prev" href="${link(l.page - 1)}">Previous page</a> `}${l.more && html`<a rel="next" href="${link(l.page + 1)}">Next page</a>`}</p>`;
}

export function paperForm(user: User, action: string, f: PaperFields, version?: number | string, error?: string): Html {
  // The line break right after <textarea> is left out by browsers, so one of the notes' own is kept.
  return html`${errorLine(error)}
<form method="post" action="${action}">${csrfField(user)}${version !== undefined && html`<input type="hidden" name="version" value="${version}">`}
<p><label for="title">Title</label><input id="title" name="title" value="${f.title}" maxlength="240" required></p>
<p><label for="kind">Kind</label><select id="kind" name="kind">${kinds.map((k) => html`<option value="${k}"${k === f.kind && html` selected`}>${k}</option>`)}</select></p>
<p><label for="amount">Amount (can be empty)</label><input id="amount" name="amount" value="${f.amount}" inputmode="decimal"></p>
<p><label for="ends">Ends, as YYYY-MM-DD (can be empty)</label><input id="ends" name="ends" value="${f.ends}" placeholder="2027-03-31"></p>
<p><label for="notes">Notes</label><textarea id="notes" name="notes" rows="10">
${f.notes}</textarea></p>
<p><button>Save</button></p>
</form>`;
}

export function details(p: PaperFields): Html {
  return html`<dl>
<dt>Kind</dt><dd>${p.kind}</dd>
<dt>Amount</dt><dd>${p.amount}</dd>
<dt>Ends</dt><dd>${p.ends}</dd>
</dl>
<h2>Notes</h2>
<pre class="notes">
${p.notes}</pre>`;
}

export interface PaperView {
  paper: Paper; role: Role; files: FileEntry[]; shares: ShareEntry[]; baseUrl: string; error?: string;
}

export function paperPage(user: User, v: PaperView): Html {
  const { paper, role } = v;
  const base = `/papers/${paper.id}`;
  const canEdit = role !== "read";
  const url = paper.link_token && `${v.baseUrl}/p/${paper.link_token}`;
  return html`${errorLine(v.error)}
${details(paper)}
${canEdit && html`<p><a href="${base}/edit">Edit this paper</a></p>`}
<h2>Files</h2>
<ul>${v.files.map((f) => html`<li><a href="/files/${f.id}">${f.name}</a>
${canEdit && html`<form method="post" action="/files/${f.id}/delete">${csrfField(user)}<button>Delete file</button></form>`}</li>`)}</ul>
${canEdit && html`<form method="post" action="${base}/files" enctype="multipart/form-data">${csrfField(user)}
<p><label for="file">Add a file (at most 1,000,000 bytes, 5 files)</label><input id="file" name="file" type="file" required></p>
<p><button>Upload</button></p>
</form>`}
${role === "owner" && html`<h2>Sharing</h2>
<ul>${v.shares.map((s) => html`<li>${s.email} (${s.can_edit ? "can edit" : "can read"})
<form method="post" action="${base}/unshare">${csrfField(user)}<input type="hidden" name="email" value="${s.email}"><button>Stop sharing</button></form></li>`)}</ul>
<form method="post" action="${base}/share">${csrfField(user)}
<p><label for="email">Email address of the other person</label><input id="email" name="email" type="email" maxlength="254" required></p>
<p><label for="can_edit"><input id="can_edit" name="can_edit" type="checkbox"> Can edit</label></p>
<p><button>Share</button></p>
</form>
<h2>Link for someone without an account</h2>
${url && html`<p><a id="public-link" href="${url}">${url}</a></p>`}
<form method="post" action="${base}/link">${csrfField(user)}<button>Make a link</button></form>
${url && html`<form method="post" action="${base}/unlink">${csrfField(user)}<button>Withdraw the link</button></form>`}
<h2>Delete</h2>
<form method="post" action="${base}/delete">${csrfField(user)}<button>Delete this paper and its files</button></form>`}`;
}

export function sharedPage(papers: { id: string; title: string; email: string }[]): Html {
  return html`<ul>${papers.map((p) => html`<li><a href="/papers/${p.id}">${p.title}</a> from ${p.email}</li>`)}</ul>
${papers.length === 0 && html`<p>Nothing is shared with you.</p>`}`;
}
