// Tells the browser about the script that shows a page of this site when there is no connection.
navigator.serviceWorker?.register("/_op/worker.js", { scope: "/" }).catch(() => {});
