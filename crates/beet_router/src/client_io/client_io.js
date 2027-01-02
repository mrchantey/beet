// Joins the beet `ClientIo` channel of the server that served this page.
// Every message is redispatched on `window` as a DOM event named by its
// `$type`, its value the event's `detail`, so any page script can listen.
// A store change reloads the page once its url answers, unless a runtime in
// it watches the store itself (`RUNTIME_ATTRIBUTE` on the root element), and
// so does reconnecting after a disconnect, the server having restarted under
// us. What is typed in a field, and the field being typed in, outlive that
// reload, as `CarriedText` has them in a page a runtime builds: what is typed
// wins over what the new page gives the field. Reconnects with exponential
// backoff. `CLIENT_IO_PATH`, `STORE_CHANGE` and `RUNTIME_ATTRIBUTE` are injected
// by the `ClientIoScript` widget.
(function () {
	const INITIAL_RETRY_MILLIS = 500;
	const MAX_RETRY_MILLIS = 10000;
	let retryMillis = INITIAL_RETRY_MILLIS;
	let wasDisconnected = false;
	const holdsRuntime = () =>
		document.documentElement.hasAttribute(RUNTIME_ATTRIBUTE);

	// what is typed in this page's fields, for the reload of it in this tab. A
	// password is never stored, so one is typed again.
	const TYPED_KEY = `beet.typed:${location.pathname}${location.search}`;
	const WORKED_INPUTS =
		"button checkbox color file hidden image password radio range reset submit".split(
			" ",
		);
	// each text field of the page, by what its author calls it then its place
	// among those called the same
	function textFields() {
		const places = new Map();
		return [...document.querySelectorAll("input, textarea")]
			.filter((field) => !WORKED_INPUTS.includes(field.type))
			.map((field) => {
				const name = [field.localName, field.type, field.name, field.id];
				const named = JSON.stringify(name);
				const place = places.get(named) ?? 0;
				places.set(named, place + 1);
				return [`${named}${place}`, field];
			});
	}
	function keepTyped() {
		const typed = textFields()
			.map(([key, field]) => ({
				key,
				value: field.value === field.defaultValue ? null : field.value,
				isFocused: field === document.activeElement,
				selection: [field.selectionStart, field.selectionEnd],
			}))
			.filter((field) => field.value !== null || field.isFocused);
		try {
			if (typed.length) sessionStorage.setItem(TYPED_KEY, JSON.stringify(typed));
		} catch {}
	}
	function restoreTyped() {
		let typed;
		try {
			typed = JSON.parse(sessionStorage.getItem(TYPED_KEY));
			sessionStorage.removeItem(TYPED_KEY);
		} catch {}
		if (!typed) return;
		const fields = new Map(textFields());
		for (const { key, value, isFocused, selection } of typed) {
			const field = fields.get(key);
			if (!field) continue;
			if (value !== null) {
				field.value = value;
				field.dispatchEvent(new Event("input", { bubbles: true }));
			}
			if (!isFocused) continue;
			field.focus({ preventScroll: true });
			// one with no selection, ie a number's, takes none
			if (selection[0] !== null) field.setSelectionRange(...selection);
		}
	}
	if (document.readyState === "loading") {
		document.addEventListener("DOMContentLoaded", restoreTyped);
	} else {
		restoreTyped();
	}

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
		keepTyped();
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
