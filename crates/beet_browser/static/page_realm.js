async (token, args, site) => {
	if (`${location.protocol}//${location.hostname}/*` !== site) return "elsewhere";
	const plain = BEET_PLAIN;
	try {
		let self;
		if (token) {
			// the isolated world answers this event with one on the node itself
			const found = (ev) => { self = ev.composedPath()[0]; };
			addEventListener(`${token}-node`, found, true);
			document.dispatchEvent(new Event(token));
			removeEventListener(`${token}-node`, found, true);
			if (!self) return JSON.stringify({ err: "the node is in no document", stale: true });
		}
		return `{"ok":${plain(await (BEET_FUNCTION).apply(self, args))}}`;
	} catch (err) {
		return JSON.stringify({ err: String(err) });
	}
}
