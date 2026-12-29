// A chart. Gets a list of { label, value }, or of { label, value, line } for several
// lines. With `line` it draws lines, and without it bars. The numbers are in a table for
// people who cannot see it. Gives back the label that somebody clicks on.
// Each color on a light page and on a dark one. Two that are next to each other also differ
// for people who are color-blind.
const NS = "http://www.w3.org/2000/svg", COLORS = [["#2563eb", "#3b82f6"], ["#d97706", "#d97706"], ["#059669", "#059669"], ["#7c3aed", "#8b5cf6"], ["#0891b2", "#06a3c4"], ["#db2777", "#ec4899"]];
const el = (name, attrs = {}, text) => { const e = document.createElementNS(NS, name); for (const [k, v] of Object.entries(attrs)) e.setAttribute(k, v); if (text !== undefined) e.textContent = text; return e; };
const css = document.createElement("style");
const color = (light, dark) => `color: ${light}; color: light-dark(${light}, ${dark})`;
css.textContent = COLORS.map((c, i) => `.c${i} { ${color(...c)} }`).join(" ") + ` body { overflow: hidden; font: 12px system-ui; ${color("#334155", "#cbd5e1")} } svg { width: 100%; height: 100%; display: block } text { fill: currentColor } .hit { cursor: pointer } table { position: absolute; clip-path: inset(50%); width: 1px; height: 1px; overflow: hidden }`;
document.head.append(css);
let data = [];
// Round steps for the axis: 1, 2 or 5 times a power of ten.
function steps(low, high) { const rough = (high - low) / 5 || 1, p = 10 ** Math.floor(Math.log10(rough)), by = [1, 2, 5, 10].map(n => n * p).find(n => n >= rough), out = []; for (let v = Math.floor(low / by) * by; v < high + by; v += by) out.push(+v.toPrecision(12)); return out; }
function draw() {
  const w = innerWidth, h = innerHeight, labels = [...new Set(data.map(d => d.label))], lines = [...new Set(data.map(d => d.line ?? ""))], many = data.some(d => d.line);
  const values = data.map(d => +d.value), axis = steps(Math.min(0, ...values), Math.max(0, ...values)), low = axis[0], high = axis.at(-1);
  const left = 8 + 7 * Math.max(...axis.map(v => v.toLocaleString().length)), row = Math.max(1, Math.floor((w - left) / 110)), top = many ? 8 + 16 * Math.ceil(lines.length / row) : 10, wide = (w - left - 10) / Math.max(labels.length, 1), y = v => top + (h - top - 24) * (1 - (v - low) / (high - low || 1)), x = n => left + wide * (n + 0.5);
  const svg = el("svg", { viewBox: `0 0 ${w} ${h}`, "aria-hidden": "true" });
  for (const v of axis) svg.append(el("line", { x1: left, x2: w - 10, y1: y(v), y2: y(v), stroke: "currentColor", "stroke-opacity": v ? 0.15 : 0.6 }), el("text", { x: left - 6, y: y(v) + 4, "text-anchor": "end" }, v.toLocaleString()));
  const each = Math.ceil(60 / wide);
  labels.forEach((l, n) => { if (n % each === 0) svg.append(el("text", { x: x(n), y: h - 8, "text-anchor": "middle" }, l)); });
  lines.forEach((name, i) => {
    const kind = "c" + i % COLORS.length, mine = data.filter(d => (d.line ?? "") === name);
    if (many) {
      svg.append(el("polyline", { fill: "none", stroke: "currentColor", class: kind, "stroke-width": 2, points: mine.map(d => `${x(labels.indexOf(d.label))},${y(+d.value)}`).join(" ") }));
      const at = left + i % row * 110, down = 14 + 16 * Math.floor(i / row);
      svg.append(el("circle", { cx: at + 4, cy: down - 4, r: 4, fill: "currentColor", class: kind }), el("text", { x: at + 12, y: down }, name));
    }
    for (const d of mine) {
      const n = labels.indexOf(d.label), v = +d.value, m = many ? el("circle", { cx: x(n), cy: y(v), r: 4, fill: "currentColor" }) : el("rect", { x: x(n) - wide * 0.35, width: wide * 0.7, y: Math.min(y(v), y(0)), height: Math.abs(y(v) - y(0)), fill: "currentColor" });
      m.setAttribute("class", "hit " + kind); m.append(el("title", {}, `${d.label}${name ? ", " + name : ""}: ${v.toLocaleString()}`)); m.onclick = () => op.give(d.label); svg.append(m);
    }
  });
  const table = document.createElement("table");
  for (const d of data) { const r = table.insertRow(); for (const t of [d.label, d.line ?? "", d.value]) r.insertCell().textContent = t; }
  document.body.replaceChildren(svg, table);
}
addEventListener("resize", draw);
op.start(all => { data = all; draw(); });
