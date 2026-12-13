// The service worker `<ServeRuntimes>` serves for a `<ServiceWorker>`, after the lines it
// prepends: the import of the build's glue (`init`, `respond`), the launch
// (`globalThis.beetBootstrap`), the build's wasm url (`WASM`), and the replica's
// edited-state coordinates (`MARK`, `MARK_DB`, `MARK_STORE`, `MARK` null for a
// launch reading no replica). Only navigations are answered here, every other
// request reaching the network untouched, and every decision about a page is
// the world's: this script reads one bit and routes.

let booted;
/** Instantiate the build once per worker. */
const boot = () => (booted ??= init({ module_or_path: WASM }));

let edited;
/** Whether this browser's replica holds edits of its own, read once per worker. */
const isEdited = () =>
	(edited ??= new Promise((done) => {
		if (!MARK) return done(false);
		const open = indexedDB.open(MARK_DB);
		// a database nobody wrote stays uncreated, so its writer creates it
		open.onupgradeneeded = () => open.transaction.abort();
		open.onerror = () => done(false);
		open.onsuccess = () => {
			const db = open.result;
			try {
				const get = db.transaction(MARK_STORE).objectStore(MARK_STORE).get(MARK);
				get.onsuccess = () => {
					db.close();
					done(get.result != null);
				};
				get.onerror = () => {
					db.close();
					done(false);
				};
			} catch {
				db.close();
				done(false);
			}
		};
	}));

/**
 * A first visitor's navigations race the network through the preload; a
 * returning editor's never reach the origin, so the preload is off for them.
 */
const preload = async () => {
	const navigation = self.registration.navigationPreload;
	if (!navigation) return;
	await ((await isEdited()) ? navigation.disable() : navigation.enable());
};

// the tab is the one writer, and says so after each change: `written`, or
// `reset` once its last edit was pushed or discarded
if (MARK) {
	new BroadcastChannel(MARK).onmessage = (ev) => {
		edited = Promise.resolve(ev.data !== "reset");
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
 * it so a page visited serves offline; a returning editor's, or any the
 * network cannot answer, from the world, which passes what it does not serve
 * back to the network.
 */
async function answer(ev) {
	const request = ev.request;
	if (!(await isEdited())) {
		try {
			const response = (await ev.preloadResponse) ?? (await fetch(request));
			ev.waitUntil(
				boot()
					.then(() => respond(request, true))
					.catch((err) => console.warn("beet service worker:", err)),
			);
			return response;
		} catch {
			// unreachable: the world answers from what this browser holds
		}
	}
	await boot();
	return (await respond(request, false)) ?? (await ev.preloadResponse) ?? fetch(request);
}
