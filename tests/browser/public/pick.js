// An honest one: shows names, and gives back the one that somebody clicks on.
op.start((names, chosen) => {
  document.body.replaceChildren(...names.map(n => { const b = document.createElement("button"); b.textContent = n; b.ariaPressed = n === chosen; b.onclick = () => op.give(n); return b; }));
});
