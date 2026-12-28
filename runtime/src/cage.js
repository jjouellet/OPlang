// Runs in a cage, before the script of someone else. That one says `op.start(show)`, and
// `show(data, value)` gets what the page gives it: at once, and whenever it changes.
// `op.give(value)` fills in the field that the cage has in a form.
const op = (() => {
  let show, last;
  const tell = said => parent.postMessage(said, "*");
  addEventListener("message", e => {
    if (e.source !== parent || !e.data || !("takes" in e.data)) return;
    last = [e.data.takes, e.data.value];
    show?.(...last);
  });
  return Object.freeze({
    // The sites that it may reach.
    reaches: REACHES,
    start(f) { show = f; last ? show(...last) : tell({ ready: true }); },
    give(value) { tell({ gives: value === null || value === undefined ? "" : String(value) }); },
    load(address) {
      return new Promise((done, wrong) => {
        const s = document.createElement("script");
        s.src = address; s.onload = () => done(); s.onerror = () => wrong(new Error("This did not load: " + address));
        document.head.append(s);
      });
    },
  });
})();
