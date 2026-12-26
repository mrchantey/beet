// The thin web runtime's body half, a module of its own after what the head
// half left: reads the user's records from the store, shows them where the
// replica had them wrong, follows what other tabs write, and answers a click
// with the page's own scripts. Rust names what it reads before it, as
// `ThinWebRuntime` says.

// none where a full runtime took the page first
const page = globalThis[GLOBAL]?.page;
const { isFloat, isMap, fieldOf, byPoint, steps, read, merge, partitionOf, itemOf } = page?.value ?? {};

const report = (err) => console.error("beet:", String(err));

/**
 * What `use` makes of the text of the file the user's rows are in, `undefined`
 * where there is none. In a write that is the file's new text, kept or removed
 * in the one transaction it was read in, so no other tab's write is lost.
 */
const useFile = async ({ database, path }, isWrite, use) => {
	const file = fileOf(partitionOf(database));
	const key = path ? `${path}/${file}` : file;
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
			const transaction = db.transaction(BLOBS, isWrite ? "readwrite" : "readonly");
			const blobs = transaction.objectStore(BLOBS);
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
					transaction.abort();
				}
			};
			transaction.oncomplete = () => resolve(used);
			transaction.onabort = () => reject(transaction.error);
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
	const { contract, subjects, scripts, store, upstream, sandbox } = table;
	// a page of another release, whose table this file does not know
	if (contract !== CONTRACT) return boot?.();

	/** Copy a row to the replica, or remove a copy of one that is gone. */
	const correct = (item, row) => {
		const text = row && JSON.stringify(row);
		try {
			localStorage.removeItem(item);
			if (row && new TextEncoder().encode(text).length <= REPLICA_BYTES) {
				localStorage.setItem(item, text);
			}
		} catch {
			// full or refused: the store is read again on the next page
		}
	};

	// the page is a full runtime's, which changes it from here
	let isLeft = false;

	/** Show what the store holds, and correct the replica by it. */
	const refresh = async () => {
		const rows = (await readTables(store))?.[PATCHES];
		const homes = subjects.some(({ home }) => home) &&
			await readTables({ database: HOME });
		if (isLeft) return;
		const held = {};
		for (const [i, subject] of subjects.entries()) {
			const { key, home, default: base } = subject;
			const row = rows?.[key];
			const everywhere = homes?.[home]?.[SELF];
			if (home) correct(itemOf(HOME, home, SELF), everywhere);
			try {
				held[i] = merge(merge(base, everywhere ?? {}), valueOf(row, subject));
				correct(itemOf(store.database, PATCHES, key), row);
			} catch {
				// not the same as none, so what it was bound to stays as it is
				report(`${key} did not read`);
			}
		}
		// a node that is not as it was served is a full runtime's
		if (!show(held)) boot?.();
	};

	/** Show the user's records again, ie once another tab wrote one. */
	const follow = () =>
		refresh().catch(report);

	const channel = new BroadcastChannel(RECORDS);
	channel.onmessage = follow;
	// a page kept by the browser heard nothing while it was away
	addEventListener("pageshow", ({ persisted }) => persisted && follow());

	/** Keep what a run wrote, show it, and tell every runtime of the origin. */
	const keep = async ({ writes }) => {
		const changes = [...Map.groupBy(writes, ([index]) => index)]
			.map(([index, writes]) => [subjects[index], writes.map(([, ...write]) => write)]);
		if (!changes.length) return;
		const written = new Date().toISOString();
		await useFile(store, true, (file) => commit(file, upstream, written, changes));
		channel.postMessage(WRITTEN);
		// it is kept however this goes, so the event is answered
		await follow();
		// something here shows it that no script can
		if (changes.some(([{ full = [] }, writes]) =>
			full.some((field) => writes.some(([path]) => overlaps(field, path)))
		)) boot?.();
	};

	// one event at a time, a click made meanwhile waiting its turn
	let turn = Promise.resolve();
	let isStopped = false;
	// what a run is keeping, for a handoff to wait on
	let kept;
	// the script's frame, and the next one's, made as one is done and none
	// before the first
	let frame;
	let spare;

	/** Answer `event` with `scripts`, all of their writes stored or none. */
	const answer = async (event, scripts) => {
		if (isStopped) return;
		const run = openRun(subjects, () => readTables(store), !boot);
		try {
			for (const script of scripts) {
				const count = run.writes.length;
				frame = spare ?? openSandbox(sandbox);
				spare = undefined;
				await runScript(frame, script, (call) => run.answer(script, call))
					.catch((err) => {
						if (isStopped || err === ESCALATE) throw err;
						// what it wrote goes with it, the others' kept
						run.writes.length = count;
						report(err);
					});
				if (isStopped) return;
			}
			await (kept = keep(run));
			// held until now, so an event no script finished is the full runtime's
			queue.splice(queue.indexOf(event), 1);
			if (!isStopped) spare = openSandbox(sandbox);
		} catch (err) {
			if (isStopped) return;
			if (err !== ESCALATE || !boot) return report(err);
			// the event is on the queue still, and so is each after it
			page.stop();
			boot();
		}
	};

	/** Have the scripts whose elements `event` reached answer it, if any. */
	const hear = (event) => {
		const reached = scripts
			.filter(({ node }) => nodeAt(node)?.contains(event.target))
			// outwards from the element, the path of each within the next's
			.sort((left, right) => right.node.length - left.node.length);
		if (reached.length) turn = turn.then(() => answer(event, reached));
	};

	// what is being kept is finished and any other run dropped, its event left
	// on the queue, and nothing in the page changes after
	page.stop = async () => {
		isStopped = true;
		document.removeEventListener("click", hear);
		frame?.close();
		spare?.close();
		await kept?.catch(() => {});
		isLeft = true;
		channel.close();
	};
	await follow();
	if (isStopped) return;
	document.addEventListener("click", hear);
	for (const event of [...queue]) hear(event);
};

if (page) await serve(globalThis[GLOBAL]);
