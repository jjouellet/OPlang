// One that needs an address of its own, to keep something in the browser.
op.start(() => { localStorage.setItem("n", "1"); let page = "refused"; try { page = parent.document.title; } catch {} op.give(localStorage.getItem("n") + " " + page + " " + document.cookie); });
