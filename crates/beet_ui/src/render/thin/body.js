// The thin web runtime's body half, a module of its own after what the head
// half left: reads the user's records from the store, shows them where the
// replica had them wrong, follows what other tabs write, and answers a click
// with the page's own scripts. Rust names what it reads before it, as
// `ThinWebRuntime` says.

// none where a full runtime took the page first
const page = globalThis[GLOBAL]?.page;
const { isFloat, isMap, fieldOf, byPoint, steps, lay } = page?.value ?? {};

/**
 * What `use` makes of the text of the file the user's rows are in, `undefined`
 * where there is none. In a write that is the file's new text, kept or removed
 * in the one transaction it was read in, so no other tab's write is lost.
 */
const useFile = async ({ database, path }, isWrite, use) => {
	const key = path ? `${path}/${FILE}` : FILE;
	const db = await openIndexedDb(
		database,
		// one nobody wrote stays uncreated by a read, so its writer creates it
		(open) =>
			isWrite
				? open.result.createObjectStore(BLOBS)
				: open.transaction.abort(),
	).catch((err) => {
		if (err?.name !== "AbortError") throw err;
	});
	if (!db) return;
	try {
		return await new Promise((resolve, reject) => {
			const change = db.transaction(BLOBS, isWrite ? "readwrite" : "readonly");
			const blobs = change.objectStore(BLOBS);
			const get = blobs.get(key);
			let used;
			get.onsuccess = () => {
				try {
					const text = get.result && new TextDecoder().decode(get.result);
					used = use(text);
					if (!isWrite || used === text) return;
					if (used === undefined) blobs.delete(key);
					else blobs.put(new TextEncoder().encode(used), key);
				} catch (err) {
					reject(err);
					change.abort();
				}
			};
			change.oncomplete = () => resolve(used);
			change.onabort = () => reject(change.error);
		});
	} finally {
		db.close();
	}
};

/** The user's rows by table, `undefined` where the store holds none. */
const readTables = (store) =>
	useFile(store, false, (text) => text && JSON.parse(text));

/** Serve the page the head half left as `page`. */
const serve = async ({ boot, queue }) => {
	const { table, show, nodeAt } = page;
	const { contract, subjects, scripts, store: place, upstream, sandbox } = table;
	// a page of another release, whose table this file does not know
	if (contract !== CONTRACT) return boot?.();

	/** Copy a row to the replica, or remove a copy of one that is gone. */
	const correct = ({ key }, row) => {
		const item = `${REPLICA}${place.database}/${PATCHES}/${key}`;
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
		const rows = (await readTables(place))?.[PATCHES];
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

	/** Show the user's records again, ie once another tab wrote one. */
	const follow = () =>
		refresh().catch((err) => console.warn("beet: the user's records:", err));

	const channel = new BroadcastChannel(RECORDS);
	channel.onmessage = follow;
	// a page kept by the browser heard nothing while it was away
	const revive = (event) => event.persisted && follow();
	addEventListener("pageshow", revive);

	/** Store what a run wrote, show it, and tell every runtime of the origin. */
	const store = async ({ writes }) => {
		const changes = subjects.flatMap((subject, index) => {
			const own = writes.filter((write) => write.index === index);
			return own.length
				? [[subject, own.map(({ path, value }) => [path, value])]]
				: [];
		});
		if (!changes.length) return;
		const now = new Date().toISOString();
		await useFile(place, true, (file) => commit(file, upstream, now, changes));
		await refresh();
		channel.postMessage(WRITTEN);
	};

	// one event at a time, a click made meanwhile waiting its turn
	let turn = Promise.resolve();
	let isStopped = false;
	// the next script's frame, made as one is done and none before the first
	let ahead;

	/** Answer `event` with `scripts`, all of their writes stored or none. */
	const answer = async (event, scripts) => {
		if (isStopped) return;
		const run = openRun(subjects, () => readTables(place), !boot);
		try {
			for (const script of scripts) {
				const kept = run.writes.length;
				const frame = ahead ?? openSandbox(sandbox);
				ahead = undefined;
				await runScript(frame, script, (call) => run.answer(script, call))
					.catch((err) => {
						if (err === ESCALATE) throw err;
						// what it wrote goes with it, the others' kept
						run.writes.length = kept;
						console.error("beet:", err);
					});
				if (isStopped) return;
			}
			await store(run);
			// held until now, so an event no script finished is the full runtime's
			queue.splice(queue.indexOf(event), 1);
			ahead ??= openSandbox(sandbox);
		} catch (err) {
			if (err !== ESCALATE) return console.error("beet:", err);
			// the event is on the queue still, and so is each after it
			page.stop();
			boot?.();
		}
	};

	/** Have the scripts whose elements `event` reached answer it, if any. */
	const hear = (event) => {
		const reached = scripts
			.filter(({ node }) => nodeAt(node)?.contains(event.target))
			// outwards from the element, a deeper one's path being the longer
			.sort((left, right) => depthOf(right.node) - depthOf(left.node));
		if (reached.length) turn = turn.then(() => answer(event, reached));
	};
	const depthOf = (node) => node.split("/").length;

	page.stop = () => {
		isStopped = true;
		ahead?.close();
		channel.close();
		removeEventListener("pageshow", revive);
		document.removeEventListener("click", hear);
	};
	await follow();
	document.addEventListener("click", hear);
	for (const event of [...queue]) hear(event);
};

if (page) await serve(globalThis[GLOBAL]);
