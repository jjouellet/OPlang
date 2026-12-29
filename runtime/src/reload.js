// Only with `oplang run`: loads the page again once there is a new version of the program.
(() => {
let had;
let line;
const hush = () => { line?.close(); line = undefined; };
// Browsers only open six connections to one site, for all tabs together. So one that
// nobody looks at has none, and hears of it as soon as somebody does.
const listen = () => {
  if (line || document.hidden) return;
  const mine = line = new EventSource("/_op/reload");
  line.onmessage = e => { if (had && had !== e.data) location.reload(); had = e.data; };
  line.onerror = () => { if (mine === line && mine.readyState === 2) setTimeout(() => location.reload(), 2000); };
};
document.addEventListener("visibilitychange", () => document.hidden ? hush() : listen());
addEventListener("pagehide", hush);
addEventListener("pageshow", listen);
listen();
})();
