// Only with `oplang run`: loads the page again once there is a new version of the program.
(() => {
let had;
const line = new EventSource("/_op/reload");
line.onmessage = e => { if (had && had !== e.data) location.reload(); had = e.data; };
line.onerror = () => { if (line.readyState === 2) setTimeout(() => location.reload(), 2000); };
addEventListener("pagehide", () => line.close());
})();
