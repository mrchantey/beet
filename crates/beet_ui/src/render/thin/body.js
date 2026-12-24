// The thin web runtime's body half, a module of its own after what the head
// half left: reads the user's records from the store, shows them where the
// replica had them wrong, and follows what other tabs write. Rust names what
// it reads before it, as `ThinWebRuntime` says.

// none where a full runtime took the page first
const page = globalThis[GLOBAL]?.page;
const { isFloat, isMap, fieldOf, byPoint, steps, lay } = page?.value ?? {};

/** The user's rows by table, `undefined` where the store holds none. */
const readTables = async ({ database, path }) => {
	let db;
	try {
		db = await openIndexedDb(
			database,
			// one nobody wrote stays uncreated, so its writer creates it
			(open) => open.transaction.abort(),
		);
	} catch (err) {
		if (err?.name === "AbortError") return;
		throw err;
	}
	try {
		const get = db.transaction(BLOBS).objectStore(BLOBS)
			.get(path ? `${path}/${FILE}` : FILE);
		const body = await new Promise((resolve, reject) => {
			get.onsuccess = () => resolve(get.result);
			get.onerror = () => reject(get.error);
		});
		return body && JSON.parse(new TextDecoder().decode(body));
	} finally {
		db.close();
	}
};

/** Serve the page the head half left as `page`. */
const serve = ({ boot }) => {
	const { table: { contract, subjects, store }, show } = page;
	// a page of another release, whose table this file does not know
	if (contract !== CONTRACT) return boot?.();

	/** Copy a row to the replica, or remove a copy of one that is gone. */
	const correct = ({ key }, row) => {
		const item = `${REPLICA}${store.database}/${PATCHES}/${key}`;
		const text = row ? JSON.stringify(row) : null;
		try {
			if (localStorage.getItem(item) === text) return;
			localStorage.removeItem(item);
			if (text?.length <= REPLICA_BYTES) localStorage.setItem(item, text);
		} catch {
			// full or refused: the store is read again on the next page
		}
	};

	/** Show what the store holds, and correct the replica by it. */
	const refresh = async () => {
		const rows = (await readTables(store))?.[PATCHES];
		const held = subjects.map((subject) => {
			const row = rows?.[subject.key];
			try {
				const value = valueOf(row, subject);
				correct(subject, row);
				return value;
			} catch {
				// a row that did not read shows nothing of itself
				return subject.default;
			}
		});
		// a node that is not as it was served is a full runtime's
		if (!show(held)) boot?.();
	};

	const follow = () =>
		refresh().catch((err) => console.warn("beet: the user's records:", err));

	const channel = new BroadcastChannel(RECORDS);
	channel.onmessage = follow;
	// a page kept by the browser heard nothing while it was away
	const revive = (event) => event.persisted && follow();
	addEventListener("pageshow", revive);
	page.stop = () => {
		channel.close();
		removeEventListener("pageshow", revive);
	};
	return follow();
};

if (page) await serve(globalThis[GLOBAL]);
