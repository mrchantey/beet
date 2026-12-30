// The service worker `<ServeRuntimes>` serves for a `<ServiceWorker>`, after
// the lines it prepends: the import of the build's glue (`init`, `respond`),
// the launch (`globalThis.beetBootstrap`), the build's wasm url (`WASM`),
// whether a page visited is to serve offline (`OFFLINE`), the keys this
// rows only a world shows are marked under (`MARKS`, `MARK_DB`, `MARK_STORE`): the
// replica's, where the launch reads one, and the user's records', the word a tab
// says once none is left (`RESET`), and `IndexedDbProtocol`'s `openIndexedDb`, the one way it opens a database. Only
// navigations are answered here, every other request reaching the network
// untouched, and every decision about a page is the world's: this script reads
// one bit and routes.

let booted;
/** Instantiate the build once per worker, one that failed tried again. */
const boot = () =>
	(booted ??= init({ module_or_path: WASM }).catch((err) => {
		booted = undefined;
		throw err;
	}));

let marked;
/**
 * Whether this browser holds a row no page shows without a world, read once per
 * worker: an edit of the package, or a record of its user's a page's own script
 * does not show.
 */
const isMarked = () =>
	(marked ??= openIndexedDb(
		MARK_DB,
		// a database nobody wrote stays uncreated, so its writer creates it
		(open) => open.transaction.abort(),
	).then(
		(db) =>
			new Promise((done) => {
				let found = false;
				const settle = () => {
					db.close();
					done(found);
				};
				try {
					const store = db.transaction(MARK_STORE).objectStore(MARK_STORE);
					for (const mark of MARKS) {
						const get = store.get(mark);
						get.onsuccess = () => (found ||= get.result != null);
						get.onerror = () => {};
					}
					// one transaction reads every mark, settling after the last
					const txn = store.transaction;
					txn.oncomplete = txn.onerror = txn.onabort = settle;
				} catch {
					settle();
				}
			}),
		// uncreated, blocked or refused its lock: nothing is marked
		() => false,
	));

/**
 * A first visitor's navigations race the network through the preload; a
 * returning editor's never reach the origin, so the preload is off for them.
 */
const preload = async () => {
	const navigation = self.registration.navigationPreload;
	if (!navigation) return;
	await ((await isMarked()) ? navigation.disable() : navigation.enable());
};

// a tab says so after each change under a mark, `RESET` once nothing is left
// under it, so every mark is read again
for (const mark of MARKS) {
	new BroadcastChannel(mark).onmessage = (ev) => {
		marked = ev.data === RESET ? undefined : Promise.resolve(true);
		preload();
	};
}

self.addEventListener("install", () => self.skipWaiting());
self.addEventListener("activate", (ev) =>
	ev.waitUntil(preload().then(() => self.clients.claim())),
);

self.addEventListener("fetch", (ev) => {
	const request = ev.request;
	if (
		request.mode !== "navigate" ||
		request.method !== "GET" ||
		new URL(request.url).origin !== location.origin
	) {
		return;
	}
	ev.respondWith(answer(ev));
});

/**
 * A navigation: a first visitor's from the network, the world warming behind
 * it where a page visited is to serve offline; a returning editor's, or any the
 * network cannot answer, from the world, which passes what it does not serve
 * back to the network, as a world that cannot boot or answer does: a page
 * without this browser's rows over none at all.
 */
async function answer(ev) {
	const request = ev.request;
	if (!(await isMarked())) {
		try {
			const preloaded = await ev.preloadResponse;
			// turned off for writes since discarded: on again for the next
			if (!preloaded) ev.waitUntil(preload());
			const response = preloaded ?? (await fetch(request));
			if (OFFLINE) {
				ev.waitUntil(
					boot()
						.then(() => respond(request, true))
						.catch((err) => console.warn("beet service worker:", err)),
				);
			}
			return response;
		} catch {
			// unreachable: the world answers from what this browser holds
		}
	}
	try {
		await boot();
		const response = await respond(request, false);
		if (response) return response;
	} catch (err) {
		console.warn("beet service worker:", err);
	}
	return (await ev.preloadResponse) ?? fetch(request);
}
