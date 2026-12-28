// What tests/browser.sh starts, in a real browser. Usage: browser.mjs chrome folder
import { spawn } from "node:child_process";
import { readFileSync, writeFileSync } from "node:fs";
const [chromeAt, S] = process.argv.slice(2), [A, B, EDIT] = [19444, 19445, 19446].map(p => `http://127.0.0.1:${p}`);
const sleep = ms => new Promise(r => setTimeout(r, ms));
const chrome = spawn(chromeAt, ["--headless=new", "--remote-debugging-port=19447", `--user-data-dir=${S}/chrome`, "--no-first-run", "--disable-gpu", "about:blank"], { stdio: "ignore" });
let bad = 0, all = 0; const check = (name, ok, ...more) => { all++; if (!ok) { bad++; console.log("FAIL", name, ...more); } };
const post = (at, path, body = "") => fetch(at + path, { method: "POST", body, redirect: "manual", headers: { "content-type": "application/x-www-form-urlencoded" } });
async function open(url) {
  const t = await (await fetch(`http://127.0.0.1:19447/json/new?${encodeURIComponent(url)}`, { method: "PUT" })).json();
  const ws = new WebSocket(t.webSocketDebuggerUrl); await new Promise(r => ws.onopen = r);
  let n = 0; const waits = new Map(), logs = [], asked = [];
  ws.onmessage = m => { const d = JSON.parse(m.data); if (d.id) waits.get(d.id)?.(d.result ?? d.error);
    else if (d.method === "Runtime.exceptionThrown") logs.push(d.params.exceptionDetails.exception?.description ?? "?");
    else if (d.method === "Log.entryAdded") logs.push(`${d.params.entry.text} ${d.params.entry.url ?? ""}`);
    else if (d.method === "Network.requestWillBeSent") asked.push(d.params.request.method + " " + d.params.request.url); };
  const send = (method, params = {}) => new Promise(r => { waits.set(++n, r); ws.send(JSON.stringify({ id: n, method, params })); });
  for (const d of ["Runtime", "Log", "Network", "Page"]) await send(d + ".enable");
  const run = async e => (await send("Runtime.evaluate", { expression: e, awaitPromise: true, returnByValue: true })).result?.value;
  const until = async (e, ms = 3000) => { const from = performance.now(); while (performance.now() - from < ms) { if (await run(e)) return Math.round(performance.now() - from); await sleep(10); } return false; };
  return { send, run, until, logs, asked };
}
async function talk() {
  await post(A, "/say", "text=first");
  // Someone who is there already. When nobody is, the server begins to listen to others, and then asks once more.
  await fetch(A + "/", { headers: { accept: "text/event-stream" } }); await sleep(600);
  const p = await open(A + "/"); await p.until("document.readyState === 'complete'"); await sleep(600);
  check("nothing is asked twice when the page is new", p.asked.filter(a => a === `GET ${A}/`).length <= 2, p.asked);
  await p.run("document.querySelector('[name=text]').focus(); window.kept = document.querySelector('li')");
  await p.send("Input.insertText", { text: "half a sen" });
  await post(A, "/say", "text=second"); let ms = await p.until("document.querySelectorAll('li').length === 2");
  check("a message of someone else", ms !== false);
  check("what someone types stays, and has the cursor", await p.run("document.activeElement.name === 'text' && document.activeElement.value === 'half a sen'"));
  check("the old message is the same element", await p.run("window.kept.isConnected && window.kept.textContent === 'first'"));
  await post(B, "/say", "text=from+the+other"); ms = await p.until("document.body.textContent.includes('from the other')");
  check("a message through another server", ms !== false);
  let before = p.asked.length; await post(A, "/other"); await sleep(500);
  check("a change that this page does not show", p.asked.length === before, p.asked.slice(before));
  await p.run("window.stays = 1; document.querySelector('[action=\"/say\"] button').click()");
  check("sending without a new page", await p.until("document.body.textContent.includes('half a sen') && document.querySelector('[name=text]').value === ''") !== false && await p.run("window.stays") === 1);
  await p.run("document.querySelector('[name=text]').value = 'bad'; document.querySelector('[action=\"/say\"] button').click()");
  check("an error is shown, and what was typed stays", await p.until("document.querySelector('[data-op-said]')?.textContent === 'Not that word.'") !== false && await p.run("document.querySelector('[name=text]').value") === "bad");
  await p.run("document.querySelector('[name=text]').value = 'one'; document.querySelector('[action=\"/say\"] button').click(); document.querySelector('[name=text]').value = 'next'"); await sleep(400);
  check("what is typed while sending stays", await p.run("document.querySelector('[name=text]').value") === "next");
  check("and the error is gone", await p.run("!document.querySelector('[data-op-said]')"));
  await p.run("document.querySelector('[action=\"/say\"] button').click(); document.querySelector('[action=\"/say\"] button').click()"); await sleep(500);
  check("clicking twice sends once", await p.run("[...document.querySelectorAll('li')].filter(l => l.textContent === 'next').length") === 1);
  await post(A, "/say", "text=%3Cimg+src%3Dx+onerror%3Dwindow.hacked%3D1%3E"); await p.until("document.body.textContent.includes('<img')");
  check("markup in a message stays text", await p.run("!window.hacked && !document.querySelector('li img')"));
  await p.run("document.querySelector('[name=q]').focus()"); await p.send("Input.insertText", { text: "first" });
  check("a search while typing", await p.until("document.querySelectorAll('li').length === 1 && location.search === '?q=first'") !== false, await p.run("location.href"));
  check("no script but ours", await p.run("(() => { const s = document.createElement('script'); s.textContent = 'window.other = 1'; document.body.append(s); return window.other === undefined })()"));
  await post(A, "/clear"); check("rows that go along with others", await p.until("document.querySelectorAll('li').length === 0") !== false);
  await p.run("document.querySelector('[popovertarget]').click()"); check("a menu without a script", await p.run("document.querySelector('#more').matches(':popover-open')"));
  await p.run("document.querySelector('#away').click()"); check("a redirect to another site", await p.until("location.host === 'example.com' || location.protocol === 'chrome-error:'") !== false, await p.run("location.href"));
  return p;
}
async function sort() {

  for (const t of ["one", "two", "three"]) await post(A, "/add", "title=" + t);
  const p = await open(A + "/board"); await p.until("document.readyState === 'complete' && document.querySelectorAll('li').length === 3"); await sleep(300);
  const is = want => p.until(`[...document.querySelectorAll('ol')].map(l => [...l.children].map(i => i.firstChild.nodeValue).join()).join(';') === '${want}'`);
  const saved = async want => { for (let i = 0; i < 40; i++) { const h = await (await fetch(A + "/board")).text(); const now = h.split("<ol").slice(1).map(l => [...l.matchAll(/<li>(\w+)/g)].map(m => m[1]).join()).join(";"); if (now === want) return true; await sleep(25); } return false; };
  await p.run(`window.drag = async (from, to, low) => { const f = [...document.querySelectorAll('li')].find(l => l.textContent === from), g = [...document.querySelectorAll('li')].find(l => l.textContent === to) ?? document.querySelector(to), data = new DataTransfer(), b = g.getBoundingClientRect();
    const fire = (at, type) => at.dispatchEvent(new DragEvent(type, { bubbles: true, cancelable: true, dataTransfer: data, clientX: b.left + 5, clientY: low ? b.bottom - 1 : b.top + 1 }));
    fire(f, 'dragstart'); fire(g, 'dragover'); fire(g, 'drop'); fire(f, 'dragend'); }`);
  await p.run("drag('three', 'one')"); check("to the top", await is("three,one,two;") !== false && await saved("three,one,two;"));
  await p.run("drag('one', '#done')"); check("into an empty list", await is("three,two;one") !== false && await saved("three,two;one"), await p.run("document.body.innerHTML"));
  await p.run("drag('three', 'one', true)"); check("to the end of another list", await saved("two;one,three"));
  await p.run("[...document.querySelectorAll('li')].find(l => l.textContent === 'three').focus()");
  await p.send("Input.dispatchKeyEvent", { type: "keyDown", key: "ArrowUp", modifiers: 1 }); check("with the keys", await saved("two;three,one"));
  check("and it keeps the focus", await p.run("document.activeElement.textContent") === "three");
  await p.send("Input.dispatchKeyEvent", { type: "keyDown", key: "ArrowUp", modifiers: 1 }); check("with the keys to the other list", await saved("two,three;one"));
  for (let i = 0; i < 4; i++) await p.send("Input.dispatchKeyEvent", { type: "keyDown", key: i % 2 ? "ArrowDown" : "ArrowUp", modifiers: 1 });
  await p.send("Input.dispatchKeyEvent", { type: "keyDown", key: "ArrowUp", modifiers: 1 }); check("quickly after each other, the last one counts", await saved("three,two;one") && await is("three,two;one") !== false);
  return p;
}
async function edit_and_look() {

  const file = S + "/edit/a.opl", edit = (a, b) => writeFileSync(file, readFileSync(file, "utf8").replace(a, b));
  const p = await open(EDIT + "/"); check("the page", await p.until("document.body?.textContent.includes('Version one')") !== false, await p.run("document.body.innerHTML"));
  await sleep(500); edit("Version one", "Version two"); let ms = await p.until("document.body?.textContent.includes('Version two')", 30000);
  check("a change shows up by itself", ms !== false);
  edit("Version two", "Version {oops}"); await sleep(1500); check("with a mistake, the old one stays", (await (await fetch(EDIT + "/")).text()).includes("Version two"));
  edit("Version {oops}", "Version three"); check("and goes on once it is repaired", await p.until("document.body?.textContent.includes('Version three')", 30000) !== false);
  return p;
}
try {
  for (let i = 0; i < 200; i++) try { await fetch("http://127.0.0.1:19447/json/version"); break; } catch { await sleep(50); }
  for (const part of [talk, sort, edit_and_look]) {
    const { logs } = await part();
    // Only what was tried on purpose, like a script that is not ours, and the icon that Chrome asks for by itself.
    const odd = logs.filter(l => !/Content Security Policy|400 \(|ERR_|example\.com|\/favicon\.ico$/.test(l));
    check(`${part.name}: the browser has nothing to complain about`, !odd.length, odd);
  }
} catch (e) { check("the test itself", false, e); } finally { chrome.kill(); await sleep(300); }
console.log(`${all - bad} of ${all} checks in a browser passed`); process.exit(bad ? 1 : 0);
