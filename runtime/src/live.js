// The only script that runs in a page. It asks for the same page again when the server
// says that something changed, and puts the new `live` parts in the place of the old.
(() => {
const page = document, LIVE = "data-op-live";
const parts = from => [...from.querySelectorAll(`[${LIVE}][id]`)];
const later = (least, more) => new Promise(done => setTimeout(done, least + Math.random() * more));

// Makes `old` the same as `now`, and leaves alone what is the same already. So what
// someone types, has selected or has opened stays.
const alike = (a, b) => a.nodeType === b.nodeType && a.nodeName === b.nodeName && (a.id || "") === (b.id || "");
function change(old, now) {
  if (old.nodeType !== 1) {
    if (old.nodeValue !== now.nodeValue) old.nodeValue = now.nodeValue;
    return;
  }
  const opens = n => n === "open" && /^(DETAILS|DIALOG)$/.test(old.nodeName);
  for (const { name } of [...old.attributes]) if (!now.hasAttribute(name) && !opens(name)) old.removeAttribute(name);
  for (const { name, value } of now.attributes) if (old.getAttribute(name) !== value && !opens(name)) old.setAttribute(name, value);
  let at = old.firstChild;
  for (const next of [...now.childNodes]) {
    let found = at;
    // One with an id can have moved. Others are only compared with what is in their place.
    if (next.id) for (found = at; found && !alike(found, next);) found = found.nextSibling;
    if (found && alike(found, next)) {
      if (found !== at) old.insertBefore(found, at); else at = at.nextSibling;
      change(found, next);
    } else old.insertBefore(page.importNode(next, true), at);
  }
  while (at) { const gone = at; at = at.nextSibling; gone.remove(); }
}
function show(text) {
  const now = new DOMParser().parseFromString(text, "text/html");
  shown = print(now);
  for (const old of parts(page)) {
    // Inside of another one, it went along with that.
    if (old.parentElement.closest(`[${LIVE}][id]`)) continue;
    const next = now.getElementById(old.id);
    if (next) change(old, next);
  }
  arm();
}

const ask = (to, more = {}) => fetch(to, { cache: "no-store", ...more, headers: { "Op-Live": "1", ...more.headers } });
const print = from => from.querySelector("meta[name=op-live]")?.content;
let shown = print(page);
const here = () => location.pathname + location.search;
let turn = 0;
// The last one that was asked for wins, in whatever order the answers come.
async function get(to) {
  const mine = ++turn, r = await ask(to, { headers: { Accept: "text/html" } });
  if (mine !== turn) return;
  const leads = r.headers.get("Op-To");
  if (leads) return location.assign(leads);
  // Whoever may not see this any more gets to see that.
  if (r.status < 500 && !r.ok) return location.reload();
  if (r.ok) show(await r.text());
  return r.ok;
}

// ---- what others change ----
let line, tries = 0, busy = false, again = false;
async function refresh() {
  if (busy || held) return void (again = true);
  busy = true;
  do { again = false; await get(here()).catch(() => {}); await later(100, 200); } while (again);
  busy = false;
}
function listen() {
  if (line || page.hidden || !parts(page).length) return;
  line = new EventSource(here());
  // The first one comes at once, and says what is in the page by now.
  line.onmessage = e => { tries = 0; if (!e.data || e.data !== shown) refresh(); };
  line.onerror = async () => {
    hush();
    await later(500, 1000 * 2 ** Math.min(tries++, 6));
    listen();
  };
}
function hush() { line?.close(); line = undefined; }
// Nobody looks at a page in the background, so it needs no connection.
page.addEventListener("visibilitychange", () => page.hidden ? hush() : listen());
addEventListener("pagehide", hush);
addEventListener("pageshow", listen);

// ---- forms ----
const live = form => form instanceof HTMLFormElement && form.hasAttribute(LIVE);
function say(form, text) {
  let out = form.querySelector(":scope > [data-op-said]");
  if (!out) {
    out = page.createElement("p");
    out.setAttribute("data-op-said", "");
    out.setAttribute("role", "alert");
    form.append(out);
  }
  out.textContent = text;
}
const filled = form => JSON.stringify([...new FormData(form)].map(([n, v]) => [n, typeof v === "string" ? v : v.name + v.size + v.lastModified]));
async function search(form) {
  const to = new URL(form.action);
  to.search = new URLSearchParams(new FormData(form));
  if (to.pathname !== location.pathname) return location.assign(to);
  history.replaceState(null, "", to);
  hush();
  await get(here()).catch(() => {});
  listen();
}
async function send(form, button) {
  if (form.dataset.opBusy) return void (lists(form).length && (form.dataset.opBusy = "2"));
  const files = form.enctype === "multipart/form-data", all = new FormData(form, button);
  const sent = filled(form);
  form.dataset.opBusy = "1";
  try {
    const r = await ask(button?.hasAttribute("formaction") ? button.formAction : form.action, {
      method: "POST", body: files ? all : new URLSearchParams(all), headers: { Accept: "application/json" },
    });
    const to = r.headers.get("Op-To");
    if (!r.ok) return say(form, (await r.json()).error);
    form.querySelector(":scope > [data-op-said]")?.remove();
    if (to && new URL(to, location).href.split("#")[0] !== location.href.split("#")[0]) return location.assign(to);
    // Someone can have begun with the next one by now.
    if (filled(form) === sent) form.reset();
    refresh();
  } catch {
    // Nobody knows whether it got there. Sending it again could do it twice.
    location.reload();
  } finally {
    const more = form.dataset.opBusy === "2";
    delete form.dataset.opBusy;
    if (more) send(form);
  }
}
page.addEventListener("submit", e => {
  const form = e.target;
  if (!live(form) || e.defaultPrevented) return;
  e.preventDefault();
  form.method === "post" ? send(form, e.submitter) : search(form);
});
let typing;
page.addEventListener("input", e => {
  const form = e.target.form;
  if (!live(form) || form.method === "post") return;
  clearTimeout(typing);
  typing = setTimeout(() => search(form), 200);
});

// ---- lists that people put in order ----
const SORT = "data-op-sort";
let held, before;
const lists = form => [...form.querySelectorAll(`[${SORT}]`)];
const item = at => { while (at?.parentElement && !at.parentElement.hasAttribute(SORT)) at = at.parentElement; return at?.parentElement ? at : undefined; };
const order = form => lists(form).map(l => [...l.children].map(i => i.querySelector("input[type=hidden]")?.value).join()).join(";");
function arm() {
  for (const list of page.querySelectorAll(`form[${LIVE}] [${SORT}]`)) for (const i of list.children) { i.draggable = true; i.tabIndex = 0; }
}
// The inputs in an item go by the name of the list that it is in now.
function dropped(form) {
  if (order(form) === before) return;
  for (const list of lists(form)) for (const i of list.querySelectorAll(":scope > * > input[type=hidden]")) i.name = list.getAttribute(SORT);
  form.requestSubmit();
}
page.addEventListener("dragstart", e => {
  const i = item(e.target);
  if (!i || i !== e.target) return;
  held = i; before = order(i.closest("form"));
  e.dataTransfer.effectAllowed = "move";
  e.dataTransfer.setData("text/plain", i.textContent.trim());
});
page.addEventListener("dragover", e => {
  const list = held && e.target.closest?.(`[${SORT}]`);
  if (!list || list.closest("form") !== held.closest("form")) return;
  e.preventDefault();
  const on = item(e.target);
  if (on === held) return;
  if (!on || on.parentElement !== list) { if (!list.contains(held)) list.append(held); return; }
  const box = on.getBoundingClientRect(), flat = Math.abs(box.top - held.getBoundingClientRect().top) < box.height / 2 && on.parentElement === held.parentElement;
  on[(flat ? e.clientX > box.left + box.width / 2 : e.clientY > box.top + box.height / 2) ? "after" : "before"](held);
});
page.addEventListener("drop", e => held && e.preventDefault());
page.addEventListener("dragend", () => {
  const form = held?.closest("form");
  held = undefined;
  if (form) dropped(form);
  if (again) refresh();
});
page.addEventListener("keydown", e => {
  const i = item(e.target), way = { ArrowUp: -1, ArrowLeft: -1, ArrowDown: 1, ArrowRight: 1 }[e.key];
  if (!e.altKey || !way || !i || i !== e.target || !i.draggable) return;
  e.preventDefault();
  const form = i.closest("form"), all = lists(form), list = i.parentElement;
  before = order(form);
  const next = way < 0 ? i.previousElementSibling : i.nextElementSibling;
  if (next) next[way < 0 ? "before" : "after"](i);
  else all[all.indexOf(list) + way]?.[way < 0 ? "append" : "prepend"](i);
  i.focus();
  dropped(form);
});
arm();
listen();
})();
