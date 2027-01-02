//! What an [`IndexedDbStore`] does in a browser, every open of its database
//! following [`IndexedDbProtocol`].
use crate::prelude::*;
use beet_core::prelude::*;
use bytes::Bytes;
use core::ops::Range;
use js_sys::Uint8Array;
use send_wrapper::SendWrapper;
use std::cell::Cell;
use std::cell::RefCell;
use std::rc::Rc;
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;
use web_sys::IdbDatabase;
use web_sys::IdbObjectStore;
use web_sys::IdbRequest;
use web_sys::IdbTransactionMode;

const STORE_NAME: &str = IndexedDbProtocol::OBJECT_STORE;

impl IndexedDbStore {
	fn effective_key(&self, path: &FwdPath) -> String {
		match &self.subfolder {
			Some(sub) => format!("{}/{}", sub, path),
			None => path.to_string(),
		}
	}
}

/// What an open does where its database is uncreated.
#[derive(Clone, Copy)]
enum Upgrade {
	/// Create it with its object store.
	Create,
	/// Abort the creation, so the database stays uncreated.
	Probe,
}

/// One connection of this runtime's, closed on `versionchange` so another
/// opener's delete proceeds, and dropped at its next use once closed.
struct Connection {
	db: IdbDatabase,
	/// Set once the connection closed, by a `versionchange` or the browser.
	closed: Rc<Cell<bool>>,
	_versionchange: HtmlEventHandler,
	_close: HtmlEventHandler,
}

impl Connection {
	fn new(db: IdbDatabase) -> Self {
		let closed = Rc::new(Cell::new(false));
		// a handler never drops itself: it only marks the connection closed
		let versionchange =
			HtmlEventHandler::new("versionchange", db.clone(), {
				let db = db.clone();
				let closed = closed.clone();
				move |_: web_sys::Event| {
					db.close();
					closed.set(true);
				}
			});
		let close = HtmlEventHandler::new("close", db.clone(), {
			let closed = closed.clone();
			move |_: web_sys::Event| closed.set(true)
		});
		Self {
			db,
			closed,
			_versionchange: versionchange,
			_close: close,
		}
	}
}

impl Drop for Connection {
	fn drop(&mut self) { self.db.close(); }
}

std::thread_local! {
	/// This runtime's connections, one per database.
	static CONNECTIONS: RefCell<HashMap<SmolStr, Connection>> =
		RefCell::default();
}

/// The `indexedDB` factory of this global scope, a tab's window or a
/// worker's, so a service worker reads the databases its tabs write.
fn factory() -> Result<web_sys::IdbFactory> {
	js_sys::Reflect::get(&js_sys::global(), &JsValue::from_str("indexedDB"))
		.ok()
		.filter(|factory| !factory.is_undefined() && !factory.is_null())
		.ok_or_else(|| bevyhow!("idb: not supported"))?
		.dyn_into::<web_sys::IdbFactory>()
		.map_err(|_| bevyhow!("idb: `indexedDB` is not a factory"))
}

impl IndexedDbStore {
	/// This runtime's open connection to `db_name`, a closed one dropped.
	fn cached(db_name: &str) -> Option<IdbDatabase> {
		CONNECTIONS.with_borrow_mut(|connections| {
			match connections.get(db_name) {
				Some(connection) if !connection.closed.get() => {
					Some(connection.db.clone())
				}
				Some(_) => {
					connections.remove(db_name);
					None
				}
				None => None,
			}
		})
	}

	/// Keep `db` as this runtime's connection to `db_name`.
	fn keep(db_name: &str, db: IdbDatabase) -> IdbDatabase {
		CONNECTIONS.with_borrow_mut(|connections| {
			connections.insert(db_name.into(), Connection::new(db.clone()))
		});
		db
	}

	/// The protocol's lock on `db_name`, `None` where this scope has no
	/// lock manager (an insecure origin).
	async fn lock(db_name: &str) -> Result<Option<WebLock>> {
		match WebLock::is_supported() {
			true => WebLock::acquire(&IndexedDbProtocol::lock_name(db_name))
				.await?
				.xsome()
				.xok(),
			false => Ok(None),
		}
	}

	/// This runtime's connection to `db_name`, opened, creating the
	/// database, where it holds none.
	async fn connection(db_name: &str) -> Result<IdbDatabase> {
		if let Some(db) = Self::cached(db_name) {
			return Ok(db);
		}
		let _lock = Self::lock(db_name).await?;
		// another open of this runtime's may have settled while this waited
		if let Some(db) = Self::cached(db_name) {
			return Ok(db);
		}
		Self::open(db_name, Upgrade::Create)
			.await?
			.ok_or_else(|| bevyhow!("idb: `{db_name}` was not created"))?
			.xmap(|db| Self::keep(db_name, db))
			.xok()
	}

	/// Whether `db_name` exists, probed without creating it.
	async fn db_exists(db_name: &str) -> Result<bool> {
		if Self::cached(db_name).is_some() {
			return Ok(true);
		}
		let _lock = Self::lock(db_name).await?;
		if Self::cached(db_name).is_some() {
			return Ok(true);
		}
		Self::open(db_name, Upgrade::Probe)
			.await?
			.map(|db| Self::keep(db_name, db))
			.is_some()
			.xok()
	}

	/// Delete `db_name`, this runtime's own connection closed first, since
	/// it would block the delete.
	async fn remove_db(db_name: &str) -> Result {
		let _lock = Self::lock(db_name).await?;
		CONNECTIONS.with_borrow_mut(|connections| connections.remove(db_name));
		let req = factory()?.delete_database(db_name).map_jserr()?;
		Self::settle(db_name, &req).await?;
		Ok(())
	}

	/// Open `db_name` at the protocol's version, its lock held by the
	/// caller: `None` where `upgrade` probes and the database is uncreated.
	async fn open(
		db_name: &str,
		upgrade: Upgrade,
	) -> Result<Option<IdbDatabase>> {
		let req = factory()?
			.open_with_u32(db_name, IndexedDbProtocol::VERSION)
			.map_jserr()?;
		let fresh = Rc::new(Cell::new(false));
		// run inside the event, the one place the version change
		// transaction can be used
		let _upgrade = HtmlEventHandler::new("upgradeneeded", req.clone(), {
			let req = req.clone();
			let fresh = fresh.clone();
			move |_: web_sys::Event| {
				fresh.set(true);
				match upgrade {
					Upgrade::Create => {
						if let Ok(db) = req.result() {
							db.unchecked_into::<IdbDatabase>()
								.create_object_store(STORE_NAME)
								.ok();
						}
					}
					Upgrade::Probe => {
						if let Some(txn) = req.transaction() {
							txn.abort().ok();
						}
					}
				}
			}
		});
		match Self::settle(db_name, &req).await {
			Ok(db) => db
				.dyn_into::<IdbDatabase>()
				.map(Some)
				.map_err(|_| bevyhow!("idb: `{db_name}` opened no database")),
			// the aborted creation rejects: absence, not an error
			Err(_) if fresh.get() && matches!(upgrade, Upgrade::Probe) => {
				Ok(None)
			}
			Err(err) => Err(err),
		}
	}

	/// Hear `req`'s end from now on, for [`settled`](Self::settled).
	fn listen(req: &IdbRequest) -> HtmlEventListener<web_sys::Event> {
		HtmlEventListener::<web_sys::Event>::queue()
			.listen("success", req.clone())
			// handled here, so it never reaches the global handler
			.listen_filtered("error", req.clone(), |ev: &web_sys::Event| {
				ev.prevent_default();
				true
			})
			.listen("blocked", req.clone())
	}

	/// Await `req`'s `success`, as its result, its `error` or a `blocked`,
	/// both errors.
	async fn settle(db_name: &str, req: &IdbRequest) -> Result<JsValue> {
		Self::settled(db_name, req, Self::listen(req)).await
	}

	/// As [`settle`](Self::settle), the end heard by `events` already.
	async fn settled(
		db_name: &str,
		req: &IdbRequest,
		mut events: HtmlEventListener<web_sys::Event>,
	) -> Result<JsValue> {
		let ev = events.next_event().await.ok_or_else(|| {
			bevyhow!("idb: `{db_name}`'s request was cancelled")
		})?;
		match ev.type_().as_str() {
			"success" => req.result().map_jserr(),
			"blocked" => Err(IndexedDbProtocol::blocked(db_name)),
			_ => Err(Self::refused(db_name, req.error().ok().flatten())),
		}
	}

	/// Hear the end of the transaction `store` writes in from now on, for
	/// [`committed`](Self::committed).
	fn listen_commit(
		store: &IdbObjectStore,
	) -> HtmlEventListener<web_sys::Event> {
		let transaction = store.transaction();
		HtmlEventListener::<web_sys::Event>::queue()
			.listen("complete", transaction.clone())
			.listen("abort", transaction)
	}

	/// Await the end of the transaction `store` wrote in, heard by `events`:
	/// a browser with no room left accepts the write and refuses it only as
	/// it commits.
	async fn committed(
		db_name: &str,
		store: &IdbObjectStore,
		mut events: HtmlEventListener<web_sys::Event>,
	) -> Result {
		let ev = events.next_event().await.ok_or_else(|| {
			bevyhow!("idb: `{db_name}`'s transaction was cancelled")
		})?;
		if ev.type_() == "complete" {
			return OK;
		}
		Err(Self::refused(db_name, store.transaction().error()))
	}

	/// What `db_name` answered in place of what was asked of it, a
	/// [`BlobStoreFull`] where the browser has no room left.
	fn refused(db_name: &str, err: Option<web_sys::DomException>) -> BevyError {
		match err {
			Some(err) if err.name() == "QuotaExceededError" => BlobStoreFull {
				store: format!("idb:{db_name}").into(),
				reason: err.message().into(),
			}
			.into(),
			Some(err) => {
				bevyhow!("idb: `{db_name}`: {}: {}", err.name(), err.message())
			}
			None => bevyhow!("idb: `{db_name}` was aborted"),
		}
	}

	/// The object store of a fresh `mode` transaction on `db_name`, a
	/// connection the browser closed before its `close` arrived opened again.
	async fn object_store(
		db_name: &str,
		mode: IdbTransactionMode,
	) -> Result<IdbObjectStore> {
		let tx = match Self::connection(db_name)
			.await?
			.transaction_with_str_and_mode(STORE_NAME, mode)
		{
			Ok(tx) => tx,
			Err(_) => {
				CONNECTIONS
					.with_borrow_mut(|connections| connections.remove(db_name));
				Self::connection(db_name)
					.await?
					.transaction_with_str_and_mode(STORE_NAME, mode)
					.map_jserr()?
			}
		};
		tx.object_store(STORE_NAME).map_jserr()
	}

	/// The object at `key` in `db_name`, `None` where there is none.
	pub(crate) async fn read(
		db_name: &str,
		key: &str,
	) -> Result<Option<Bytes>> {
		Self::read_js(db_name, key)
			.await?
			.map(|value| Bytes::from(Uint8Array::new(&value).to_vec()))
			.xok()
	}

	/// The value at `key` in `db_name` as the database holds it, ie a key of
	/// the browser's own, `None` where there is none.
	pub(crate) async fn read_js(
		db_name: &str,
		key: &str,
	) -> Result<Option<JsValue>> {
		let req = Self::object_store(db_name, IdbTransactionMode::Readonly)
			.await?
			.get(&JsValue::from_str(key))
			.map_jserr()?;
		let value = Self::settle(db_name, &req).await?;
		(!value.is_undefined() && !value.is_null())
			.then_some(value)
			.xok()
	}

	/// Whether `db_name` holds an object at `key`, read without its bytes.
	async fn contains(db_name: &str, key: &str) -> Result<bool> {
		let req = Self::object_store(db_name, IdbTransactionMode::Readonly)
			.await?
			.count_with_key(&JsValue::from_str(key))
			.map_jserr()?;
		Self::settle(db_name, &req)
			.await?
			.as_f64()
			.is_some_and(|count| count > 0.)
			.xok()
	}

	/// Every key of `db_name`, in order.
	pub(crate) async fn keys(db_name: &str) -> Result<Vec<String>> {
		let req = Self::object_store(db_name, IdbTransactionMode::Readonly)
			.await?
			.get_all_keys()
			.map_jserr()?;
		Self::settle(db_name, &req)
			.await?
			.unchecked_into::<js_sys::Array>()
			.iter()
			.filter_map(|key| key.as_string())
			.collect::<Vec<_>>()
			.xok()
	}

	/// Write `body` at `key` in `db_name`, or delete it for `None`.
	pub(crate) async fn write(
		db_name: &str,
		key: &str,
		body: Option<&[u8]>,
	) -> Result {
		let body = body.map(|body| Uint8Array::from(body).into());
		Self::write_js(db_name, key, body.as_ref()).await
	}

	/// Write `value` at `key` in `db_name` as the database clones it, or
	/// delete it for `None`, answering once it is committed.
	pub(crate) async fn write_js(
		db_name: &str,
		key: &str,
		value: Option<&JsValue>,
	) -> Result {
		let store =
			Self::object_store(db_name, IdbTransactionMode::Readwrite).await?;
		let commit = Self::listen_commit(&store);
		let req = match value {
			Some(value) => store
				.put_with_key(value, &JsValue::from_str(key))
				.map_jserr()?,
			None => store.delete(&JsValue::from_str(key)).map_jserr()?,
		};
		Self::settle(db_name, &req).await?;
		Self::committed(db_name, &store, commit).await
	}

	/// Write `body` at `path`, held at `key` in `db_name`, or delete it for
	/// `None`, where what is there holds to `condition`: one transaction, so
	/// no other tab or worker writes between the check and the write.
	///
	/// ## Errors
	/// Errors with a [`BlobConflict`] where the condition does not hold.
	async fn write_if(
		db_name: &str,
		key: &str,
		path: &FwdPath,
		body: Option<&[u8]>,
		condition: BlobCondition,
	) -> Result {
		let store =
			Self::object_store(db_name, IdbTransactionMode::Readwrite).await?;
		let commit = Self::listen_commit(&store);
		let key = JsValue::from_str(key);
		let body = body.map(Uint8Array::from);
		let path = path.clone();
		let read = store.get(&key).map_jserr()?;
		let checked = read.clone();
		// `Ok(None)` for a delete of nothing
		let writing = store.clone();
		let write = move || -> Result<Option<IdbRequest>> {
			let found = checked.result().map_jserr()?;
			let found = (!found.is_undefined() && !found.is_null())
				.then(|| Uint8Array::new(&found).to_vec());
			BlobConflict::check(
				&condition,
				&path,
				found.as_deref().map(BlobVersion::of).as_ref(),
			)?;
			match (&body, found) {
				(Some(body), _) => {
					writing.put_with_key(body, &key).map_jserr()?.xsome()
				}
				(None, Some(_)) => writing.delete(&key).map_jserr()?.xsome(),
				(None, None) => None,
			}
			.xok()
		};
		// written in the event the read answers with, which the transaction
		// is open for and closes after
		let written = Rc::new(RefCell::new(None));
		let _handler =
			HtmlEventHandler::<web_sys::Event>::new("success", read.clone(), {
				let written = written.clone();
				move |_| {
					let write = write().map(|req| {
						req.map(|req| {
							let events = Self::listen(&req);
							(req, events)
						})
					});
					written.replace(Some(write));
				}
			});
		Self::settle(db_name, &read).await?;
		let written = written.take().ok_or_else(|| {
			bevyhow!("idb: `{db_name}` answered a read unheard")
		})??;
		if let Some((req, events)) = written {
			Self::settled(db_name, &req, events).await?;
		}
		Self::committed(db_name, &store, commit).await
	}
}

impl IndexedDbStore {
	/// A file is taken whole up to 128 MiB, what a tab on a phone can hold
	/// twice, once here and once as the browser copies it.
	const FILES: WholeFiles = WholeFiles::up_to(128 * 1024 * 1024);
}

impl StoreBackend for IndexedDbStore {
	fn id(&self) -> &'static str { "indexeddb" }

	fn describe(&self) -> String { self.root_key().to_string() }

	fn browser_database(&self) -> Option<SmolStr> { Some(self.db_name.clone()) }

	fn region(&self) -> Option<String> { None }

	fn store_exists(&self) -> SendBoxedFuture<Result<bool>> {
		let db_name = self.db_name.clone();
		Box::pin(SendWrapper::new(
			async move { Self::db_exists(&db_name).await },
		))
	}

	fn store_create(&self) -> SendBoxedFuture<Result> {
		let db_name = self.db_name.clone();
		Box::pin(SendWrapper::new(async move {
			Self::connection(&db_name).await?;
			Ok(())
		}))
	}

	fn store_remove(&self) -> SendBoxedFuture<Result> {
		let db_name = self.db_name.clone();
		Box::pin(SendWrapper::new(
			async move { Self::remove_db(&db_name).await },
		))
	}
}

impl BlobProvider for IndexedDbStore {
	fn box_clone(&self) -> Box<dyn BlobProvider> { Box::new(self.clone()) }

	fn with_subfolder(&self, path: FwdPath) -> Box<dyn BlobProvider> {
		Box::new(IndexedDbStore {
			db_name: self.db_name.clone(),
			subfolder: Some(match &self.subfolder {
				Some(existing) => existing.join(&path),
				None => path,
			}),
		})
	}

	fn base(&self) -> Box<dyn BlobProvider> {
		Box::new(IndexedDbStore {
			subfolder: None,
			..self.clone()
		})
	}

	fn root_key(&self) -> SmolStr {
		format!("indexeddb:{}", self.db_name).into()
	}

	fn subfolder(&self) -> FwdPath {
		self.subfolder.clone().unwrap_or_default()
	}

	fn insert(&self, path: &FwdPath, body: Bytes) -> SendBoxedFuture<Result> {
		let db_name = self.db_name.clone();
		let key = self.effective_key(path);
		Box::pin(SendWrapper::new(async move {
			Self::write(&db_name, &key, Some(&body)).await
		}))
	}

	/// One value, which IndexedDB writes and reads whole.
	fn insert_from(
		&self,
		path: &FwdPath,
		source: BlobSource,
	) -> SendBoxedFuture<Result> {
		Self::FILES.insert_from(self, path, source)
	}

	fn get_range(
		&self,
		path: &FwdPath,
		range: Range<u64>,
	) -> SendBoxedFuture<Result<Bytes>> {
		Self::FILES.get_range(self, path, range)
	}

	fn exists(&self, path: &FwdPath) -> SendBoxedFuture<Result<bool>> {
		let db_name = self.db_name.clone();
		let key = self.effective_key(path);
		Box::pin(SendWrapper::new(async move {
			Self::contains(&db_name, &key).await
		}))
	}

	fn list(&self) -> SendBoxedFuture<Result<Vec<FwdPath>>> {
		let db_name = self.db_name.clone();
		let subfolder_prefix =
			self.subfolder.as_ref().map(|s| format!("{}/", s));
		Box::pin(SendWrapper::new(async move {
			Self::keys(&db_name)
				.await?
				.into_iter()
				.filter_map(|key| match &subfolder_prefix {
					Some(p) => key
						.strip_prefix(p.as_str())
						.map(|rest| FwdPath::new(rest)),
					None => Some(FwdPath::new(&key)),
				})
				.collect()
		}))
	}

	fn get(&self, path: &FwdPath) -> SendBoxedFuture<Result<Bytes>> {
		let db_name = self.db_name.clone();
		let key = self.effective_key(path);
		Box::pin(SendWrapper::new(async move {
			Self::read(&db_name, &key)
				.await?
				.ok_or_else(|| BlobStore::not_found(&key))
		}))
	}

	fn remove(&self, path: &FwdPath) -> SendBoxedFuture<Result> {
		let db_name = self.db_name.clone();
		let key = self.effective_key(path);
		let path = path.clone();
		Box::pin(SendWrapper::new(async move {
			if !Self::contains(&db_name, &key).await? {
				return Err(BlobStore::not_found(&path));
			}
			Self::write(&db_name, &key, None).await
		}))
	}

	fn conditional_writes(&self) -> bool { true }

	fn get_versioned(
		&self,
		path: &FwdPath,
	) -> SendBoxedFuture<Result<Option<(Bytes, BlobVersion)>>> {
		let db_name = self.db_name.clone();
		let key = self.effective_key(path);
		Box::pin(SendWrapper::new(async move {
			Self::read(&db_name, &key)
				.await?
				.map(|bytes| {
					let version = BlobVersion::of(&bytes);
					(bytes, version)
				})
				.xok()
		}))
	}

	/// Checked and written in one transaction, the version the content's
	/// digest.
	fn insert_if(
		&self,
		path: &FwdPath,
		body: Bytes,
		condition: BlobCondition,
	) -> SendBoxedFuture<Result<BlobVersion>> {
		let db_name = self.db_name.clone();
		let key = self.effective_key(path);
		let path = path.clone();
		Box::pin(SendWrapper::new(async move {
			Self::write_if(&db_name, &key, &path, Some(&body), condition)
				.await?;
			BlobVersion::of(&body).xok()
		}))
	}

	fn remove_if(
		&self,
		path: &FwdPath,
		condition: BlobCondition,
	) -> SendBoxedFuture<Result> {
		let db_name = self.db_name.clone();
		let key = self.effective_key(path);
		let path = path.clone();
		Box::pin(SendWrapper::new(async move {
			Self::write_if(&db_name, &key, &path, None, condition).await
		}))
	}

	fn public_url(
		&self,
		_path: &FwdPath,
	) -> SendBoxedFuture<Result<Option<String>>> {
		Box::pin(SendWrapper::new(async move { None.xok() }))
	}
}

#[cfg(test)]
mod test {
	use super::*;

	// IndexedDB requires a browser environment; the beet wasm test runner
	// uses Deno which has no `window.indexedDB`.
	#[beet_core::test(browser)]
	async fn works() {
		let provider = IndexedDbStore::new("test-store");
		store_test::run(provider).await;
	}

	#[cfg(feature = "json")]
	#[beet_core::test(browser, timeout_ms = 60_000)]
	async fn table() {
		table_test::run(
			JsonTableStore::over(BlobStore::new(IndexedDbStore::new(
				"test-table",
			)))
			.unwrap(),
		)
		.await;
	}

	/// Of writes racing for one object only one finds it absent, as many tabs
	/// as they come from: nothing but the database orders them.
	#[beet_core::test(browser)]
	async fn one_conditional_write_wins() {
		let store = IndexedDbStore::new("test-conditional");
		let path = FwdPath::new("a").unwrap();
		store.store_create().await.unwrap();
		async_ext::join_all((0..8).map(|_| {
			store.insert_if(
				&path,
				Bytes::from_static(b"1"),
				BlobCondition::Absent,
			)
		}))
		.await
		.into_iter()
		.filter(|written| written.is_ok())
		.count()
		.xpect_eq(1);
	}

	/// A write the browser accepts and then refuses as it commits, which is how
	/// one out of room answers, is an error and keeps nothing.
	///
	/// REGRESSION: a write was called landed once its request succeeded, so
	/// what a full browser dropped was reported kept.
	#[beet_core::test(browser)]
	async fn a_write_refused_as_it_commits_errors() {
		let store = IndexedDbStore::new("test-refused");
		let path = FwdPath::new("a").unwrap();
		store.store_create().await.unwrap();
		// a tab's tests share its prototypes, so only this database's writes
		// are refused
		js_sys::eval(
			"(() => { const store = IDBObjectStore.prototype; \
			 const put = store.put; \
			 store.put = function (...args) { \
			 const request = put.apply(this, args); \
			 if (this.transaction.db.name === 'test-refused') \
			 request.addEventListener('success', \
			 () => this.transaction.abort()); \
			 return request; }; })()",
		)
		.unwrap();
		let body = Bytes::from_static(b"1");
		store.insert(&path, body.clone()).await.unwrap_err();
		store
			.insert_if(&path, body, BlobCondition::Absent)
			.await
			.unwrap_err();
		store.exists(&path).await.unwrap().xpect_false();
	}

	/// A bare delete of `db_name`, as another opener's: `blocked` an error.
	async fn delete(db_name: &str) -> Result {
		let req = factory()?.delete_database(db_name).map_jserr()?;
		IndexedDbStore::settle(db_name, &req).await?;
		Ok(())
	}

	/// The store opens under the protocol's lock, so the frozen page holding
	/// it is the one the browser evicts.
	#[beet_core::test(browser)]
	async fn opens_under_the_lock() {
		let db_name = "test-locked";
		let lock = WebLock::acquire(&IndexedDbProtocol::lock_name(db_name))
			.await
			.unwrap();
		let opened = Store::new(false);
		let open = async_ext::spawn_local({
			let opened = opened.clone();
			async move {
				IndexedDbStore::new(db_name).store_create().await.unwrap();
				opened.set(true);
			}
		});
		time_ext::sleep(Duration::from_millis(100)).await;
		opened.get().xpect_false();
		drop(lock);
		open.await;
		opened.get().xpect_true();
	}

	/// The store's kept connection closes for another opener's delete, and
	/// the store opens again after it.
	#[beet_core::test(browser)]
	async fn yields_to_a_delete() {
		let db_name = "test-yields";
		let store = IndexedDbStore::new(db_name);
		let path = FwdPath::new("a").unwrap();
		store.insert(&path, Bytes::from_static(b"1")).await.unwrap();
		delete(db_name).await.unwrap();
		store.exists(&path).await.unwrap().xpect_false();
		store.insert(&path, Bytes::from_static(b"2")).await.unwrap();
		store.exists(&path).await.unwrap().xpect_true();
	}

	/// A connection ignoring `versionchange` blocks a delete, which errors
	/// rather than waiting on it.
	#[beet_core::test(browser)]
	async fn a_blocked_delete_errors() {
		let db_name = "test-blocked";
		let req = factory().unwrap().open(db_name).unwrap();
		let held: IdbDatabase = IndexedDbStore::settle(db_name, &req)
			.await
			.unwrap()
			.unchecked_into();
		IndexedDbStore::new(db_name)
			.store_remove()
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains(IndexedDbProtocol::BLOCKED);
		held.close();
	}
}
