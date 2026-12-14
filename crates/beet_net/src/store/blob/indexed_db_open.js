// The JS form of `IndexedDbProtocol`'s open, for an opener with no runtime of
// its own, ie the origin's service worker. `IndexedDbProtocol::script`
// prepends the constants it reads: `INDEXED_DB_VERSION`, `INDEXED_DB_LOCK`
// (the lock name's prefix) and `INDEXED_DB_BLOCKED`.

/**
 * Open the database `name` under its lock, `upgrade(open)` run in its
 * `upgradeneeded`, so its creator creates the object store and a probe aborts
 * the creation. The connection closes on `versionchange`; a `blocked` rejects.
 */
const openIndexedDb = (name, upgrade) => {
	const run = () =>
		new Promise((resolve, reject) => {
			const open = indexedDB.open(name, INDEXED_DB_VERSION);
			open.onupgradeneeded = () => upgrade(open);
			open.onsuccess = () => {
				const db = open.result;
				db.onversionchange = () => db.close();
				resolve(db);
			};
			open.onerror = () => reject(open.error);
			open.onblocked = () =>
				reject(new Error(`idb: \`${name}\` ${INDEXED_DB_BLOCKED}`));
		});
	// an insecure origin has no lock manager, so opens there run unlocked
	return navigator.locks
		? navigator.locks.request(INDEXED_DB_LOCK + name, run)
		: run();
};
