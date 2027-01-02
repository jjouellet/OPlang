// The only script that runs in a page. It asks for the same page again when the server
// says that something changed, and puts the new `live` parts in the place of the old.
(() => {
const page = document, LIVE = "data-op-live", TIME = "data-op-time";
// What the server put into a field that a cage has filled in since, and what each cage has.
const given = new WeakMap(), fed = new WeakMap(), ready = new WeakSet();
const parts = from => [...from.querySelectorAll(`[${LIVE}][id]`)];
// A field can be called `method`, `id` or `action`, and `form.method` is then that field.
// This gives what every form has, whatever is in it.
const own = e => e instanceof HTMLFormElement ? new Proxy({}, { get: (_, name) => {
  const is = Reflect.get(HTMLFormElement.prototype, name, e);
  return typeof is === "function" ? is.bind(e) : is;
} }) : e;
const later = (least, more) => new Promise(done => setTimeout(done, least + Math.random() * more));

// Makes `old` the same as `now`, and leaves alone what is the same already. So what
// someone types, has selected or has opened stays.
const same = (a, b) => a.nodeType === b.nodeType && a.nodeName === b.nodeName && (a.id || "") === (b.id || "");
const alike = (a, b) => same(own(a), own(b));
function change(it, that) {
  const old = own(it), now = own(that);
  if (old.nodeType !== 1) {
    if (old.nodeValue !== now.nodeValue) old.nodeValue = now.nodeValue;
    return;
  }
  // `arm` has set these. Without them for a moment, an item would lose the focus.
  const ours = n => /^(draggable|tabindex)$/.test(n) && old.parentElement?.hasAttribute(SORT);
  const opens = n => n === "open" && /^(DETAILS|DIALOG)$/.test(old.nodeName) || ours(n);
  for (const { name } of [...old.attributes]) if (!now.hasAttribute(name) && !opens(name)) old.removeAttribute(name);
  // `tell` has written what is in such a time.
  const told = old.hasAttribute(TIME) && [TIME, "datetime"].every(n => old.getAttribute(n) === now.getAttribute(n));
  // What a cage has filled in stays, until the server says something else.
  const filledIn = given.has(it) && given.get(it) === now.getAttribute("value");
  if (!filledIn) given.delete(it);
  for (const { name, value } of now.attributes) if (!(filledIn && name === "value") && old.getAttribute(name) !== value && !opens(name)) old.setAttribute(name, value);
  if (told) return;
  let at = old.firstChild;
  for (const next of [...now.childNodes]) {
    let found = at;
    // One with an id can have moved. Others are only compared with what is in their place.
    if (own(next).id) for (found = at; found && !alike(found, next);) found = own(found).nextSibling;
    if (found && alike(found, next)) {
      if (found !== at) old.insertBefore(found, at); else at = own(at).nextSibling;
      change(found, next);
    } else old.insertBefore(page.importNode(next, true), at);
  }
  while (at) { const gone = own(at); at = gone.nextSibling; gone.remove(); }
}
function show(text) {
  const now = new DOMParser().parseFromString(text, "text/html");
  shown = print(now);
  for (const old of parts(page)) {
    // Inside of another one, it went along with that.
    if (own(own(old).parentElement).closest(`[${LIVE}][id]`)) continue;
    const next = now.getElementById(own(old).id);
    if (next) change(old, next);
  }
  arm();
  feed();
  tell();
}

// Which server told us of a change, so that it can give us what others get too. Behind several
// ones, another can have what this browser has just sent, so then none of them may.
let from = "", sent = -1e9;
const heard = () => from && performance.now() - sent > 5000 ? from : "1";
const ask = (to, more = {}) => fetch(to, { cache: "no-store", ...more, headers: { "Op-Live": heard(), ...more.headers } });
const print = from => from.querySelector("meta[name=op-live]")?.content;
let shown = print(page);
const here = () => location.pathname + location.search;
let turn = 0;
// The last one that was asked for wins, in whatever order the answers come.
async function get(to, wanted = () => true, stays = false) {
  const mine = ++turn, r = await ask(to, { headers: { Accept: "text/html" } });
  if (mine !== turn) return;
  const leads = r.headers.get("Op-To");
  if (leads) return location.assign(leads);
  // Whoever may not see this any more gets to see that. What someone is still typing
  // can be refused too, and that is no reason to take the page away under their hands.
  if (r.status < 500 && !r.ok && !stays) return location.reload();
  const text = await r.text();
  if (mine !== turn) return;
  if (r.ok && wanted()) show(text);
  return r.ok;
}

// ---- what others change ----
let line, tries = 0, busy = false, again = false, sends = 0;
const sending = () => page.querySelector("form[data-op-busy]");
async function refresh() {
  // Whoever lets go of an item, or has sent a form, does this then.
  if (busy || held || sending()) return void (again = true);
  busy = true;
  let failed = 0;
  do {
    again = false;
    // What was asked before someone changed more here does not have that yet, and would undo it.
    const was = sends, fits = () => was === sends && !held && !sending() || !(again = true);
    // Without an answer, what is here stays old until something else changes. So it asks
    // again, less often each time, and not for a page that nobody looks at: that one
    // hears what it has missed when someone does.
    if (await get(here(), fits).catch(() => false) !== false) failed = 0;
    else if (!page.hidden) { again = true; await later(1000 * 2 ** Math.min(failed++, 5), 1000); }
    await later(100, 200);
  } while (again && !held && !sending());
  busy = false;
}
function listen() {
  if (line || page.hidden || !parts(page).length) return;
  line = new EventSource(here());
  // The first one comes at once, and says what is in the page by now.
  line.onmessage = e => { tries = 0; from = e.lastEventId; if (!e.data || e.data !== shown) refresh(); };
  line.onerror = async e => {
    // An answer that is no connection, like the one for whoever has signed out elsewhere. The
    // page itself then gets the same answer, and shows it.
    const refused = e.target.readyState === 2;
    hush();
    if (refused) refresh();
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
const live = form => form instanceof HTMLFormElement && own(form).hasAttribute(LIVE);
const posts = form => own(form).method === "post";
function say(it, text) {
  const form = own(it);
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
// The address of the page that is shown.
let good = location.href;
async function search(form, half = false) {
  const to = new URL(own(form).action);
  to.search = new URLSearchParams(new FormData(form));
  if (to.pathname !== location.pathname) return location.assign(to);
  history.replaceState(null, "", to);
  hush();
  const ok = await get(here(), undefined, half).catch(() => false);
  // Half a word can be something that the route refuses. Then the page stays, and so does its
  // address: whoever asks for it again must not get an error for what was never shown.
  if (ok) good = location.href; else if (ok === false && half) history.replaceState(null, "", good);
  listen();
}
// Some forms want a moment of work from this computer, which is a lot for a program that
// sends thousands of them. How far this clock is from the one of the server: that says so
// when it is too much.
let off = 0;
async function work(path) {
  const text = new TextEncoder();
  // Each one counts once. If all began at 0, two people in the same second would find the same.
  for (let n = Math.floor(Math.random() * 1e12); ; n += 64) {
    // It has to be new, also when this computer needs long.
    const at = Math.floor(Date.now() / 1000 + off), all = await Promise.all(Array.from({ length: 64 }, (_, i) => crypto.subtle.digest("SHA-256", text.encode(`${at}.${n + i} ${path}`))));
    const found = all.findIndex(h => new DataView(h).getUint16(0) === 0);
    if (found >= 0) return `${at}.${n + found}`;
  }
}
async function send(it, button) {
  const form = own(it), works = form.hasAttribute("data-op-work");
  if (works && !globalThis.crypto?.subtle) return say(it, "This only works over HTTPS.");
  if (form.dataset.opBusy) return void (lists(it).length && (form.dataset.opBusy = "2"));
  const files = form.enctype === "multipart/form-data", all = new FormData(it, button);
  const had = filled(it);
  form.dataset.opBusy = "1";
  sends++;
  sent = performance.now();
  try {
    const at = button?.hasAttribute("formaction") ? button.formAction : form.action;
    const post = async () => ask(at, { method: "POST", body: files ? all : new URLSearchParams(all), headers: { Accept: "application/json", ...works && { "Op-Work": await work(new URL(at).pathname) } } });
    let r = await post();
    const now = works && r.headers.get("Op-Now");
    // It was refused before anything was done with it.
    if (now) { off = now - Date.now() / 1000; r = await post(); }
    // Whatever was asked for until now can still be from before this was saved.
    sends++;
    sent = performance.now();
    const to = r.headers.get("Op-To");
    if (!r.ok) return say(it, (await r.json()).error);
    form.querySelector(":scope > [data-op-said]")?.remove();
    if (to && new URL(to, location).href.split("#")[0] !== location.href.split("#")[0]) return location.assign(to);
    // Someone can have begun with the next one by now.
    if (filled(it) === had) {
      form.reset();
      for (const input of form.querySelectorAll("input[data-op-given]")) if (given.has(input)) {
        input.value = given.get(input);
        given.delete(input);
        fed.delete(input.previousElementSibling);
      }
      feed();
    }
    refresh();
  } catch {
    // Nobody knows whether it got there. Sending it again could do it twice.
    location.reload();
  } finally {
    const more = form.dataset.opBusy === "2";
    delete form.dataset.opBusy;
    if (more) send(it);
    else if (again) refresh();
  }
}
page.addEventListener("submit", e => {
  const form = e.target;
  if (!live(form) || e.defaultPrevented) return;
  e.preventDefault();
  posts(form) ? send(form, e.submitter) : search(form);
});
let typing;
page.addEventListener("input", e => {
  const form = e.target.form;
  if (!live(form) || posts(form)) return;
  clearTimeout(typing);
  // Half a number is often not one that the field takes, like the 1 of a 15 where 10 is the
  // least. That is not sent, and the browser says itself what the field wants.
  typing = setTimeout(() => own(form).noValidate || own(form).checkValidity() ? search(form, true) : e.target.reportValidity?.(), 200);
});

// ---- where someone is ----
// The browser asks them first. Only once they say yes, it fills in `lat` and `lng`.
page.addEventListener("click", e => {
  const button = e.target.closest?.("button[data-op-locate]"), form = button?.form;
  if (!form) return;
  e.preventDefault();
  if (!navigator.geolocation) return say(form, button.dataset.opLocate);
  button.disabled = true;
  navigator.geolocation.getCurrentPosition(({ coords }) => {
    button.disabled = false;
    own(form).querySelector(":scope > [data-op-said]")?.remove();
    for (const [name, value] of [["lat", coords.latitude], ["lng", coords.longitude]]) {
      const input = own(form).elements[name];
      if (!input) continue;
      input.value = value.toFixed(5);
      input.dispatchEvent(new Event("input", { bubbles: true }));
    }
  }, () => { button.disabled = false; say(form, button.dataset.opLocate); }, { timeout: 20000, maximumAge: 60000 });
});

// ---- times ----
// The server knows neither where someone is, nor how long they look at the page. What it has
// written there stays for browsers without scripts.
let ticks;
function tell() {
  clearTimeout(ticks);
  let counts = false;
  for (const time of page.querySelectorAll(`time[${TIME}]`)) {
    const at = new Date(time.dateTime), two = n => String(n).padStart(2, "0");
    let text;
    if (time.getAttribute(TIME) === "since") {
      counts = true;
      // The clock of this computer can be behind the one of the server.
      const s = Math.max(0, Math.floor((Date.now() - at) / 1000)), m = Math.floor(s / 60);
      text = `${m < 60 ? m : `${Math.floor(m / 60)}:${two(m % 60)}`}:${two(s % 60)}`;
    } else text = at.toLocaleString(page.documentElement.lang, { dateStyle: "medium", timeStyle: "short" });
    if (time.textContent !== text) time.textContent = text;
  }
  if (counts) ticks = setTimeout(tell, 1000);
}

// ---- copying ----
page.addEventListener("click", async e => {
  const button = e.target.closest?.("button[data-op-copy]"), from = button && page.getElementById(button.dataset.opCopy);
  if (!from) return;
  e.preventDefault();
  const field = /^(INPUT|TEXTAREA|SELECT)$/.test(from.nodeName), said = button.dataset.opCopied;
  try { await navigator.clipboard.writeText(field ? from.value : from.textContent); }
  // Without HTTPS, or when someone does not allow it. Then it only takes the keys for it.
  catch { return field ? from.select?.() : getSelection().selectAllChildren(from); }
  if (button.textContent === said) return;
  const had = [...button.childNodes];
  button.ariaLive = "polite";
  button.textContent = said;
  setTimeout(() => button.textContent === said && button.replaceChildren(...had), 2000);
});

// ---- lists that people put in order ----
const SORT = "data-op-sort";
let held, before;
const lists = form => [...own(form).querySelectorAll(`[${SORT}]`)];
const item = at => { while (at?.parentElement && !at.parentElement.hasAttribute(SORT)) at = at.parentElement; return at?.parentElement ? at : undefined; };
const order = form => lists(form).map(l => [...l.children].map(i => i.querySelector("input[type=hidden]")?.value).join()).join(";");
function arm() {
  for (const list of page.querySelectorAll(`form[${LIVE}] [${SORT}]`)) for (const i of list.children) { i.draggable = true; i.tabIndex = 0; }
}
// The inputs in an item go by the name of the list that it is in now.
function dropped(form) {
  if (order(form) === before) return;
  for (const list of lists(form)) for (const i of list.querySelectorAll(":scope > * > input[type=hidden]")) i.name = list.getAttribute(SORT);
  own(form).requestSubmit();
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

// ---- scripts of others, in their cages ----
// Such a frame gets its data, and can fill in the one field next to it. It has no other
// way to do something here.
const cages = () => page.querySelectorAll("iframe[data-op-takes]");
const field = cage => { const next = cage.nextElementSibling; return next?.hasAttribute("data-op-given") ? next : undefined; };
function feed(only) {
  for (const cage of cages()) {
    if (only && cage !== only) continue;
    const takes = cage.dataset.opTakes, had = fed.get(cage);
    if (!ready.has(cage) || had === takes) continue;
    fed.set(cage, takes);
    // One that has an address of its own gets it there, and nowhere else.
    const at = cage.sandbox.contains("allow-same-origin") ? new URL(cage.src).origin : "*";
    cage.contentWindow.postMessage({ takes: JSON.parse(takes), value: field(cage)?.value ?? "" }, at);
  }
}
addEventListener("message", e => {
  const cage = [...cages()].find(c => c.contentWindow === e.source);
  if (!cage || !e.data) return;
  if (e.data.ready === true) {
    ready.add(cage);
    fed.delete(cage);
    return feed(cage);
  }
  const input = field(cage);
  if (!input || typeof e.data.gives !== "string" || input.value === e.data.gives) return;
  if (!given.has(input)) given.set(input, input.value);
  input.value = e.data.gives;
  input.dispatchEvent(new Event("input", { bubbles: true }));
});
arm();
tell();
listen();
})();
