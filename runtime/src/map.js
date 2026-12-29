// A map with places on it. Gets a list of { name, lat, lng }, and gives back the name of
// the one that somebody clicks on. The pictures come from the first site that it may reach.
const SIZE = 256, box = document.body, marks = document.createElement("div"), tiles = document.createElement("div");
const style = document.createElement("style");
style.textContent = `body { overflow: hidden; touch-action: none; background: #ddd; font: 14px system-ui; position: relative; cursor: grab }
  img { position: absolute; width: 256px; height: 256px; user-select: none; -webkit-user-drag: none }
  .mark { position: absolute; translate: -50% -100%; padding: 2px 6px; border: 1px solid #333; border-radius: 6px; background: #fff; color: #111; font: inherit; cursor: pointer; white-space: nowrap }
  .mark[aria-pressed=true] { background: #111; color: #fff } .tools { position: absolute; top: 8px; left: 8px; display: grid; gap: 4px } .tools button { width: 32px; height: 32px; font-size: 18px }
  small { position: absolute; right: 0; bottom: 0; background: #fffc; padding: 1px 4px }`;
let places = [], chosen = "", zoom = 13, mid = { x: 0, y: 0 }, fitted = "";
// Where something is on a map of the whole world that is 1 wide.
const spot = p => { const s = Math.min(Math.max(Math.sin(p.lat * Math.PI / 180), -0.9999), 0.9999); return { x: (Math.abs(p.lng) <= 360 ? p.lng : p.lng % 360) / 360 + 0.5, y: 0.5 - Math.log((1 + s) / (1 - s)) / (4 * Math.PI) }; };
function draw() {
  const n = 2 ** zoom, w = box.clientWidth, h = box.clientHeight, left = mid.x * n * SIZE - w / 2, top = mid.y * n * SIZE - h / 2, all = [];
  for (let y = Math.max(0, Math.floor(top / SIZE)); y <= Math.min(n - 1, Math.floor((top + h) / SIZE)); y++)
    for (let x = Math.floor(left / SIZE); x <= Math.floor((left + w) / SIZE); x++) {
      const key = `${zoom}/${((x % n) + n) % n}/${y}`, at = `${x}:${key}`;
      const i = [...tiles.children].find(t => t.dataset.at === at) ?? Object.assign(document.createElement("img"), { alt: "", src: `${op.reaches[0]}/${key}.png` });
      i.dataset.at = at; i.style.left = x * SIZE - left + "px"; i.style.top = y * SIZE - top + "px"; all.push(i);
    }
  tiles.replaceChildren(...all);
  marks.replaceChildren(...places.map(p => {
    const b = document.createElement("button"), at = spot(p);
    b.type = "button"; b.className = "mark"; b.textContent = p.name; b.ariaPressed = p.name === chosen;
    b.style.left = at.x * n * SIZE - left + "px"; b.style.top = at.y * n * SIZE - top + "px";
    b.onclick = () => { chosen = p.name; op.give(p.name); draw(); };
    return b;
  }));
}
function fit() {
  if (!places.length) return;
  const all = places.map(spot), xs = all.map(p => p.x), ys = all.map(p => p.y), [l, r, t, b] = [Math.min(...xs), Math.max(...xs), Math.min(...ys), Math.max(...ys)];
  mid = { x: (l + r) / 2, y: (t + b) / 2 };
  for (zoom = 15; zoom > 1 && ((r - l) * 2 ** zoom * SIZE > box.clientWidth * 0.8 || (b - t) * 2 ** zoom * SIZE > box.clientHeight * 0.8);) zoom--;
}
function closer(by, x = box.clientWidth / 2, y = box.clientHeight / 2) {
  const to = Math.min(Math.max(zoom + by, 1), 19); if (to === zoom) return;
  const dx = x - box.clientWidth / 2, dy = y - box.clientHeight / 2, was = 2 ** zoom * SIZE, now = 2 ** to * SIZE;
  mid = { x: mid.x + dx / was - dx / now, y: mid.y + dy / was - dy / now }; zoom = to; draw();
}
const move = (dx, dy) => { const n = 2 ** zoom * SIZE; mid = { x: mid.x - dx / n, y: Math.min(Math.max(mid.y - dy / n, 0), 1) }; draw(); };
const tools = document.createElement("div"); tools.className = "tools";
for (const [sign, by] of [["+", 1], ["−", -1]]) { const b = document.createElement("button"); b.type = "button"; b.textContent = sign; b.ariaLabel = by > 0 ? "Closer" : "Further away"; b.onclick = () => closer(by); tools.append(b); }
let from;
box.addEventListener("pointerdown", e => { if (!e.target.closest("button")) from = [e.clientX, e.clientY]; });
addEventListener("pointermove", e => { if (from) { move(e.clientX - from[0], e.clientY - from[1]); from = [e.clientX, e.clientY]; } });
addEventListener("pointerup", () => from = undefined);
box.addEventListener("wheel", e => { e.preventDefault(); closer(e.deltaY < 0 ? 1 : -1, e.clientX, e.clientY); }, { passive: false });
box.tabIndex = 0;
box.addEventListener("keydown", e => { const by = { ArrowLeft: [60, 0], ArrowRight: [-60, 0], ArrowUp: [0, 60], ArrowDown: [0, -60] }[e.key]; if (by) { e.preventDefault(); move(...by); } else if (e.key === "+") closer(1); else if (e.key === "-") closer(-1); });
addEventListener("resize", draw);
const thanks = document.createElement("small"); if (op.reaches[0]?.includes("openstreetmap.org")) thanks.textContent = "© OpenStreetMap contributors";
document.head.append(style); box.append(tiles, marks, tools, thanks);
op.start((all, value) => { places = all; chosen = value; const now = JSON.stringify(all); if (now !== fitted) { fitted = now; fit(); } draw(); });
