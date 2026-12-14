//! [`IndexedDbProtocol`]: how every opener of one of beet's IndexedDB
//! databases opens it, so no page frozen mid-open stalls the next.
use beet_core::prelude::*;

/// The protocol every opener of one of beet's IndexedDB databases follows:
/// [`IndexedDbStore`](crate::prelude::IndexedDbStore) in a runtime,
/// [`script`](Self::script)'s `openIndexedDb` where there is none (the
/// origin's service worker). An opener is one runtime, so a tab holding two
/// runtimes holds two openers, each with its own connections.
///
/// ## The database
///
/// Every database is opened at [`VERSION`](Self::VERSION), and holds the one
/// object store [`OBJECT_STORE`](Self::OBJECT_STORE), created by its first
/// open's `upgradeneeded`. A read of a database that may not exist probes:
/// it opens and, where `upgradeneeded` fires, aborts the version change
/// transaction, so the creation is undone and the open's `error` (an
/// `AbortError`) reads as absent.
///
/// ## The lock
///
/// Each open, and each `deleteDatabase`, runs under the exclusive
/// [Web Lock](https://developer.mozilla.org/en-US/docs/Web/API/Web_Locks_API)
/// [`lock_name`](Self::lock_name) names for its database, released once the
/// request settles. The lock spans the request alone: a connection's
/// transactions take none, so a write's own serialization (a conditional
/// write's check then write) takes another.
///
/// The lock is what the back/forward cache needs. A page navigated away from
/// while its open runs is frozen into the cache mid-open, and the next
/// page's open of a database the frozen page is creating waits behind that
/// creation forever, firing nothing. Chrome evicts a cached page whose idle
/// connection a version change reaches, or whose transaction blocks
/// another's, but not one frozen mid-creation, whether its `upgradeneeded`
/// was delivered or not. It does evict a cached page holding a lock another
/// page requests (`weblocks-contention`), which ends its creation, so the
/// next page's open proceeds. No opener tracks the page's visibility: the
/// lock covers an open issued as the page is hidden too. An insecure origin
/// has no lock manager, so its opens run unlocked, the race left open.
///
/// ## Connections
///
/// An opener keeps one connection per database, closing it on
/// `versionchange`, so another opener's delete proceeds, and dropping it on
/// the browser's `close`; its next use opens again. A `blocked` request, one
/// a connection that ignores `versionchange` holds up, is an error reading
/// ``idb: `<database>` `` then [`BLOCKED`](Self::BLOCKED), never awaited.
pub struct IndexedDbProtocol;

impl IndexedDbProtocol {
	/// The version every database is opened at.
	pub const VERSION: u32 = 1;
	/// The one object store each database holds, its keys the stored paths.
	pub const OBJECT_STORE: &'static str = "blobs";
	/// The prefix of a database's lock name, its name following.
	pub const LOCK_PREFIX: &'static str = "beet:indexed-db:";
	/// What a blocked request's error says after the database's name.
	pub const BLOCKED: &'static str =
		"is blocked by a connection that ignores `versionchange`";

	/// The name of the lock each open and delete of `db_name` runs under.
	pub fn lock_name(db_name: &str) -> String {
		format!("{}{db_name}", Self::LOCK_PREFIX)
	}

	/// The error of a request on `db_name` that was blocked.
	pub fn blocked(db_name: &str) -> BevyError {
		bevyhow!("idb: `{db_name}` {}", Self::BLOCKED)
	}

	/// The protocol's open in JS, `openIndexedDb(name, upgrade)` with the
	/// constants it reads, for an opener with no runtime of its own.
	pub fn script() -> String {
		format!(
			"const INDEXED_DB_VERSION = {version};\n\
			 const INDEXED_DB_LOCK = {lock:?};\n\
			 const INDEXED_DB_BLOCKED = {blocked:?};\n\
			 {body}",
			version = Self::VERSION,
			lock = Self::LOCK_PREFIX,
			blocked = Self::BLOCKED,
			body = include_str!("./indexed_db_open.js"),
		)
	}
}

/// The back/forward cache race the lock answers, in a real browser: a page
/// frozen mid-open of a database it is creating, then a second page's open of
/// the same database. The openers are JS, the protocol's [`script`] form the
/// service worker runs, beside an unprotected open witnessing the race;
/// `IndexedDbStore`'s own tests prove it takes the same lock.
///
/// [`script`]: IndexedDbProtocol::script
#[cfg(all(test, feature = "webdriver", not(target_arch = "wasm32")))]
mod webdriver {
	use crate::prelude::webdriver::*;
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// How long the second page's open may take: one that settles does at
	/// once, one stalled never does.
	const DEADLINE_MS: u32 = 4_000;
	const DB_NAME: &str = "beet-test-bfcache";

	/// How the pages open the database.
	enum Opener {
		/// [`IndexedDbProtocol::script`]'s `openIndexedDb`.
		Protocol,
		/// A bare `indexedDB.open`, what every opener did before the lock.
		Unprotected,
	}

	/// Where in its open the first page is frozen into the cache.
	enum FrozenAt {
		/// Its `upgradeneeded` delivered, the transaction kept running.
		Upgrade,
		/// Its open issued as the page is hidden, the upgrade undelivered.
		Request,
	}

	/// What the second page's open does where the database is uncreated.
	enum Upgrade {
		/// Create it, as a store's first write does.
		Create,
		/// Abort the creation, as the service worker's read does.
		Probe,
	}

	/// The second page's open, `opened`, `absent` or `stalled`.
	async fn second_open(
		opener: Opener,
		frozen_at: FrozenAt,
		upgrade: Upgrade,
	) -> Value {
		let open = match opener {
			Opener::Protocol => "const open = openIndexedDb;",
			Opener::Unprotected => {
				"const open = (name, upgrade) => new Promise((resolve, reject) => {
					const req = indexedDB.open(name, INDEXED_DB_VERSION);
					req.onupgradeneeded = () => upgrade(req);
					req.onsuccess = () => resolve(req.result);
					req.onerror = () => reject(req.error);
				});"
			}
		};
		let head = format!(
			"{}\nconst OBJECT_STORE = {:?};\nconst DB_NAME = {DB_NAME:?};\n{open}",
			IndexedDbProtocol::script(),
			IndexedDbProtocol::OBJECT_STORE,
		);
		// the creation is held open by a read chained on its transaction
		let start = match frozen_at {
			FrozenAt::Upgrade => "start();",
			FrozenAt::Request => {
				"addEventListener('pagehide', start); markHeld(true);"
			}
		};
		let first = format!(
			"<html><body><script>{head}
			window.held = new Promise((done) => (window.markHeld = done));
			const start = () => open(DB_NAME, (req) => {{
				const store = req.result.createObjectStore(OBJECT_STORE);
				const spin = () => (store.get('').onsuccess = spin);
				spin();
				markHeld(true);
			}});
			{start}
			</script></body></html>"
		);
		let upgrade = match upgrade {
			Upgrade::Create => {
				"(req) => req.result.createObjectStore(OBJECT_STORE)"
			}
			Upgrade::Probe => "(req) => req.transaction.abort()",
		};
		let second = format!(
			"<html><body><script>{head}
			window.settled = open(DB_NAME, {upgrade}).then(
				(db) => {{ db.close(); return 'opened'; }},
				(err) => (err.name === 'AbortError' ? 'absent' : String(err)),
			);
			</script></body></html>"
		);
		let mut page = PageHarness::serve(
			(),
			exchange_ext::handler(move |cx| {
				let body = match cx.path_string().as_str() {
					"/second" => second,
					_ => first,
				};
				Response::ok_body(body, MediaType::Html)
			}),
		)
		.await
		.unwrap();
		page.goto("/first").await.unwrap();
		page.evaluate_value("window.held").await.unwrap();
		page.goto("/second").await.unwrap();
		let settled = page
			.evaluate_value(&format!(
				"Promise.race([window.settled, new Promise((done) => \
				 setTimeout(() => done('stalled'), {DEADLINE_MS}))])"
			))
			.await
			.unwrap();
		page.kill().await.unwrap();
		settled
	}

	/// The race itself: with no lock the second page's open never settles.
	#[beet_core::test(timeout_ms = 60_000)]
	#[ignore = "smoketest"]
	async fn an_unprotected_open_stalls() {
		second_open(Opener::Unprotected, FrozenAt::Upgrade, Upgrade::Create)
			.await
			.xpect_eq(value!("stalled"));
	}

	#[beet_core::test(timeout_ms = 60_000)]
	#[ignore = "smoketest"]
	async fn creates_past_a_frozen_upgrade() {
		second_open(Opener::Protocol, FrozenAt::Upgrade, Upgrade::Create)
			.await
			.xpect_eq(value!("opened"));
	}

	#[beet_core::test(timeout_ms = 60_000)]
	#[ignore = "smoketest"]
	async fn creates_past_a_frozen_request() {
		second_open(Opener::Protocol, FrozenAt::Request, Upgrade::Create)
			.await
			.xpect_eq(value!("opened"));
	}

	/// The service worker's read: the frozen creation evicted with its page,
	/// the database reads as never created.
	#[beet_core::test(timeout_ms = 60_000)]
	#[ignore = "smoketest"]
	async fn probes_past_a_frozen_upgrade() {
		second_open(Opener::Protocol, FrozenAt::Upgrade, Upgrade::Probe)
			.await
			.xpect_eq(value!("absent"));
	}

	#[beet_core::test(timeout_ms = 60_000)]
	#[ignore = "smoketest"]
	async fn probes_past_a_frozen_request() {
		second_open(Opener::Protocol, FrozenAt::Request, Upgrade::Probe)
			.await
			.xpect_eq(value!("absent"));
	}
}
