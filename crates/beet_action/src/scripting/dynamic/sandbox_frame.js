// the sandbox's frame: it makes the worker a script runs in, and carries lines
// between that worker and the page. No script runs in this realm, which could
// navigate, or open a connection no policy covers.
//
// It announces itself, then takes `{ worker, source }`: the worker's own source
// and the program to run in it, both as data. Everything after is a line.
(() => {
	// opened by its own address there is no page to serve
	if (parent === self) return;
	const post = (line) => parent.postMessage(line, "*");
	let worker;
	addEventListener("message", (event) => {
		// a script holds no window, so only the page is heard here
		if (event.source !== parent) return;
		if (worker) {
			worker.postMessage(event.data);
			return;
		}
		const { worker: body, source } = event.data;
		const url = URL.createObjectURL(
			new Blob([body], { type: "text/javascript" }),
		);
		worker = new Worker(url);
		worker.onmessage = (event) => post(event.data);
		// the program catches its own errors, so this is a worker that never ran
		worker.onerror = (event) =>
			post(JSON.stringify({ event: "error", message: event.message }));
		worker.postMessage(source);
	});
	post("beet:ready");
})();
