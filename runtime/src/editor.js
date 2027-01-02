// An editor for text with markup. What it gives back is the text that `.markup()` shows.
const css = document.createElement("style");
css.textContent = `body { display: flex; flex-direction: column; font: 16px/1.5 system-ui; border: 1px solid #94a3b8; box-sizing: border-box } .tools { display: flex; flex-wrap: wrap; gap: 2px; padding: 4px; border-bottom: 1px solid #94a3b8 }
  .tools button { min-width: 32px; min-height: 32px; font: inherit } [contenteditable] { flex: 1; overflow: auto; padding: 8px; outline: none } [contenteditable]:focus { box-shadow: inset 0 0 0 2px #3b82f6 } td, th { border: 1px solid #94a3b8; padding: 2px 6px }`;
const text = document.createElement("div"); text.contentEditable = "true"; text.role = "textbox"; text.ariaMultiLine = "true"; text.ariaLabel = "Text";
const run = (name, value) => { text.focus(); document.execCommand(name, false, value); changed(); };
const TOOLS = [["B", "Bold", () => run("bold")], ["I", "Italic", () => run("italic")], ["H", "Heading", () => run("formatBlock", getSelection().anchorNode?.parentElement?.closest("h2") ? "p" : "h2")], ["•", "List", () => run("insertUnorderedList")], ["1.", "Numbered list", () => run("insertOrderedList")], ["❝", "Quote", () => run("formatBlock", "blockquote")]];
const bar = document.createElement("div"); bar.className = "tools"; bar.role = "toolbar";
for (const [sign, name, does] of TOOLS) { const b = document.createElement("button"); b.type = "button"; b.textContent = sign; b.title = b.ariaLabel = name; b.onmousedown = e => e.preventDefault(); b.onclick = does; bar.append(b); }
// Signs that would mean something get a `\` in front of them.
const plain = t => t.replace(/[\\*`[\]]/g, "\\$&").replace(/\s+/g, " ");
const around = (sign, inner) => { const [, a, t, b] = inner.match(/^(\s*)([\s\S]*?)(\s*)$/); return t ? a + sign + t + sign + b : inner; };
function line(node) {
  let out = "";
  for (const n of node.childNodes) {
    if (n.nodeType === 3) out += plain(n.data);
    else if (n.nodeName === "BR") out += "\n";
    else if (/^(B|STRONG)$/.test(n.nodeName)) out += around("**", line(n));
    else if (/^(I|EM)$/.test(n.nodeName)) out += around("*", line(n));
    else if (n.nodeName === "CODE") out += "`" + n.textContent.replace(/`/g, "") + "`";
    else if (n.nodeName === "A") out += `[${line(n)}](${n.getAttribute("href")})`;
    else out += line(n);
  }
  return out;
}
// A `|` in a cell would end it.
const cells = row => "| " + [...row.cells].map(c => line(c).replace(/\s+/g, " ").trim().replace(/\|/g, "\\|")).join(" | ") + " |";
// At the start of a line, these would begin something else. A `\` in front of a digit would stay, so a number gets it after.
const start = t => t.replace(/^(#{1,3} |- |> |\|)/gm, "\\$1").replace(/^(\d+)(\. )/gm, "$1\\$2");
function read(from) {
  const out = []; let loose = "";
  const end = () => { if (loose.trim()) out.push(start(loose.trim())); loose = ""; };
  for (const n of from.childNodes) {
    if (!/^(H[1-6]|UL|OL|BLOCKQUOTE|P|DIV|PRE|TABLE)$/.test(n.nodeName)) { const one = document.createElement("i"); one.append(n.cloneNode(true)); loose += line(one); continue; }
    end();
    if (/^H/.test(n.nodeName)) out.push("#".repeat(Math.min(Math.max(n.nodeName[1] - 1, 1), 3)) + " " + line(n).replace(/\n/g, " ").trim());
    else if (/^[UO]L$/.test(n.nodeName)) out.push([...n.children].map((l, i) => (n.nodeName === "OL" ? i + 1 + ". " : "- ") + line(l).replace(/\n/g, " ").trim()).join("\n"));
    else if (n.nodeName === "BLOCKQUOTE") out.push(line(n).trim().split("\n").map(l => "> " + l).join("\n"));
    else if (n.nodeName === "TABLE") { if (n.rows.length) out.push([cells(n.rows[0]), "|" + " --- |".repeat(n.rows[0].cells.length), ...[...n.rows].slice(1).map(cells)].join("\n")); }
    else if (n.nodeName === "PRE") out.push("```\n" + n.textContent.replace(/```/g, "") + "\n```");
    else if (n.querySelector("ul, ol, h2, h3, h4, blockquote, p, div")) out.push(read(n));
    else if (line(n).trim()) out.push(start(line(n).trim()));
  }
  end();
  return out.join("\n\n");
}
let had = "";
const changed = () => { had = read(text); op.give(had); };
text.addEventListener("input", changed);
// Only the words of what comes from elsewhere.
text.addEventListener("paste", e => { e.preventDefault(); run("insertText", e.clipboardData.getData("text/plain")); });
document.head.append(css); document.body.append(bar, text);
document.execCommand("defaultParagraphSeparator", false, "p");
// The server makes the page out of the text, so both always agree on what it means.
op.start((html, value) => { if (value !== had || !text.hasChildNodes()) { text.innerHTML = html || "<p><br></p>"; had = value; } });
