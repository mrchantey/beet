// The sandbox's frame, after `READY` and `WORKER`, its first message and its
// worker's source: it makes the worker a script runs in, and carries lines
// between that worker and the page. No script runs in this realm, which could
// navigate, or open a connection no policy covers.
(() => {
	// opened by its own address there is no page to serve
	if (parent === self) return;
	const post = (line) => parent.postMessage(line, "*");
	const worker = new Worker(
		URL.createObjectURL(new Blob([WORKER], { type: "text/javascript" })),
	);
	worker.onmessage = (event) => post(event.data);
	// a script's own errors are caught, so this is a worker that never ran
	worker.onerror = (event) =>
		post(JSON.stringify({ event: "error", message: event.message }));
	addEventListener("message", (event) => {
		// a script holds no window, so only the page is heard here
		if (event.source === parent) worker.postMessage(event.data);
	});
	post(READY);
})();
