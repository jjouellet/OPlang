// Shows one page of the site when there is no connection, and does nothing else. PAGE and
// NAME come before this. That page is asked for without cookies, so nothing of anyone is in it.
self.addEventListener("install", e => e.waitUntil((async () => {
  const kept = await caches.open(NAME), page = await fetch(PAGE, { credentials: "omit", cache: "no-store" });
  if (!page.ok) throw new Error("There is no page for that");
  const parts = [...(await page.clone().text()).matchAll(/(?:href|src)="(\/[^"]+\?v=[0-9a-f]+)"/g)].map(m => m[1]);
  await kept.put(PAGE, page);
  await Promise.all(parts.map(p => fetch(p, { credentials: "omit" }).then(r => r.ok && kept.put(p, r))));
  await self.skipWaiting();
})()));
self.addEventListener("activate", e => e.waitUntil((async () => {
  for (const n of await caches.keys()) if (n.startsWith("op-") && n !== NAME) await caches.delete(n);
  await clients.claim();
})()));
self.addEventListener("fetch", e => {
  const own = new URL(e.request.url).origin === location.origin;
  if (e.request.method !== "GET" || !own) return;
  // What is in a frame takes care of itself. Asked for from here, it would not say that it is one.
  if (e.request.mode === "navigate" && e.request.destination !== "document") return;
  if (e.request.mode === "navigate") e.respondWith(fetch(e.request).catch(async () => await caches.match(PAGE) ?? Response.error()));
  else if (/\?v=[0-9a-f]+$/.test(e.request.url)) e.respondWith(fetch(e.request).catch(async () => await caches.match(e.request) ?? Response.error()));
});
