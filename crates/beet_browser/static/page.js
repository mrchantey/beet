// A page's half of the extension, in the isolated world the page cannot see: the
// nodes the extension has named and what it has pressed. The build writes in the
// three functions it shares with every other provider.
globalThis.beet ??= (() => {
	const plain = BEET_PLAIN;
	const findText = BEET_FIND_TEXT;
	const synthetic = BEET_SYNTHETIC_INPUT;
	// names this document alone, so a node of the last is never taken for one here
	const key = [...crypto.getRandomValues(new Uint32Array(2))].map((part) => part.toString(36)).join("");
	const nodes = new Map();
	const ids = new WeakMap();
	const pressed = {};
	const nodeRef = (node) => {
		let id = ids.get(node);
		if (!id) {
			id = `${key}-${nodes.size + 1}`;
			ids.set(node, id);
			nodes.set(id, new WeakRef(node));
		}
		return id;
	};
	const node = (id) => {
		const held = nodes.get(id)?.deref();
		if (!held) throw Object.assign(new Error("the node's document has gone"), { stale: true });
		return held;
	};
	const locate = ({ css, text }, within, limit) => {
		const root = within == null ? null : node(within);
		const found = css == null
			? findText(text, root, limit ?? Infinity)
			: [...(root ?? document).querySelectorAll(css)];
		return found.slice(0, limit ?? Infinity);
	};
	const call = async (func, self, args, site) => {
		// asked for another site, which this tab has left
		if (`${location.protocol}//${location.hostname}/*` !== site) return "elsewhere";
		try {
			const bound = self == null ? undefined : node(self);
			return `{"ok":${plain(await func.apply(bound, args))}}`;
		} catch (err) {
			return JSON.stringify({ err: String(err), stale: !!err?.stale });
		}
	};
	const { runtime } = globalThis.browser ?? chrome;
	// the browser starts a stopped background to be told so, which then looks. One
	// installed anew has left this script behind, and has its own
	const wake = async () => { try { await runtime.sendMessage("wake"); } catch {} };
	// a watch listens for as long as its port is open, closed as the page is left:
	// a browser keeping the page to come back to would otherwise keep it open
	runtime.onConnect.addListener((port) => {
		let ended = false;
		let cut = false;
		const observer = new MutationObserver(() => {
			if (!cut) return port.postMessage(null);
			observer.disconnect();
			wake();
		});
		observer.observe(document, { subtree: true, childList: true, characterData: true, attributes: true });
		const leave = () => { observer.disconnect(); port.disconnect(); };
		addEventListener("pagehide", leave, { once: true });
		// a watch says as it ends. One that did not was cut off with the background,
		// and is owed the next change
		port.onMessage.addListener(() => { ended = true; });
		port.onDisconnect.addListener(() => {
			removeEventListener("pagehide", leave);
			if (ended) observer.disconnect();
			else cut = true;
		});
	});
	wake();
	return {
		key,
		call,
		name: nodeRef,
		// the nodes the debugger tells of, by the name each telling goes under
		awaited: new Map(),
		locate: (...args) => locate(...args).map(nodeRef),
		look: (locator) => locate(locator).map((found) => [nodeRef(found), found.textContent]),
		input: (action, value) => synthetic(pressed, action, value),
	};
})();
