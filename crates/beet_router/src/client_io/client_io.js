// Joins the beet `ClientIo` channel of the server that served this page.
// Every message is redispatched on `window` as a DOM event named by its
// `$type`, its value the event's `detail`, so any page script can listen.
// A store change reloads the page once its url answers, unless a runtime in
// it watches the store itself (`RUNTIME_ATTRIBUTE` on the root element), and
// so does reconnecting after a disconnect, the server having restarted under
// us. Reconnects with exponential backoff. `CLIENT_IO_PATH`, `STORE_CHANGE` and
// `RUNTIME_ATTRIBUTE` are injected by the `ClientIoScript` widget.
(function () {
	const INITIAL_RETRY_MILLIS = 500;
	const MAX_RETRY_MILLIS = 10000;
	let retryMillis = INITIAL_RETRY_MILLIS;
	let wasDisconnected = false;
	const holdsRuntime = () =>
		document.documentElement.hasAttribute(RUNTIME_ATTRIBUTE);
	let reloading = false;
	// reload once the page's url answers, so a server rebinding under a
	// reloaded entry is up before the page asks it again
	async function reloadWhenServed() {
		if (reloading) return;
		reloading = true;
		for (let delay = 100; ; delay = Math.min(delay * 2, 2000)) {
			try {
				const res = await fetch(location.href, { cache: "no-store" });
				if (res.ok) break;
			} catch {}
			await new Promise((resolve) => setTimeout(resolve, delay));
		}
		location.reload();
	}

	function connect() {
		const scheme = location.protocol === "https:" ? "wss" : "ws";
		const socket = new WebSocket(
			`${scheme}://${location.host}/${CLIENT_IO_PATH}`,
		);
		socket.addEventListener("open", () => {
			retryMillis = INITIAL_RETRY_MILLIS;
			if (wasDisconnected && !holdsRuntime()) reloadWhenServed();
		});
		socket.addEventListener("message", (ev) => {
			let message;
			try {
				message = JSON.parse(ev.data);
			} catch {
				return;
			}
			if (typeof message?.$type !== "string") return;
			window.dispatchEvent(
				new CustomEvent(message.$type, { detail: message }),
			);
			if (message.$type === STORE_CHANGE && !holdsRuntime()) {
				reloadWhenServed();
			}
		});
		socket.addEventListener("close", () => {
			wasDisconnected = true;
			setTimeout(connect, retryMillis);
			retryMillis = Math.min(retryMillis * 2, MAX_RETRY_MILLIS);
		});
	}
	connect();
})();
