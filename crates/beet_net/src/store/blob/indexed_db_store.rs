use crate::prelude::*;
use beet_core::prelude::*;
use bytes::Bytes;
use js_sys::Uint8Array;
use send_wrapper::SendWrapper;
use wasm_bindgen::JsCast;
use wasm_bindgen::prelude::*;
use web_sys::IdbDatabase;
use web_sys::IdbTransactionMode;

/// A store provider backed by browser IndexedDB.
///
/// Suited to large binary payloads (ie ML model weights) that exceed the
/// per-origin `localStorage` quota. Each store uses a dedicated database
/// with a single object store keyed by [`FwdPath`] strings.
#[derive(Debug, Clone, Component, Reflect)]
#[reflect(Component)]
#[component(on_insert = BlobStore::on_insert::<Self>)]
pub struct IndexedDbStore {
	/// The IndexedDB database name.
	db_name: SmolStr,
	/// Optional subfolder prefix for all keys.
	#[reflect(default)]
	subfolder: Option<FwdPath>,
}

const STORE_NAME: &str = IndexedDbStore::OBJECT_STORE;

impl IndexedDbStore {
	/// The one object store each database holds, its keys the stored paths.
	pub const OBJECT_STORE: &'static str = "blobs";

	/// Creates a new IndexedDB-backed store provider.
	pub fn new(db_name: impl Into<SmolStr>) -> Self {
		Self {
			db_name: db_name.into(),
			subfolder: None,
		}
	}

	/// Set the subfolder prefix for all keys.
	pub fn with_subfolder(mut self, subfolder: impl Into<FwdPath>) -> Self {
		self.subfolder = Some(subfolder.into());
		self
	}

	fn effective_key(&self, path: &FwdPath) -> String {
		match &self.subfolder {
			Some(sub) => format!("{}/{}", sub, path),
			None => path.to_string(),
		}
	}
}

/// An open connection that closes on [`Drop`], so no code path can leak a
/// handle (an open handle blocks a later `deleteDatabase` indefinitely).
struct Db(IdbDatabase);

impl Drop for Db {
	fn drop(&mut self) { self.0.close(); }
}

impl core::ops::Deref for Db {
	type Target = IdbDatabase;
	fn deref(&self) -> &Self::Target { &self.0 }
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

/// Await an idb request through its `success`/`error` events. The handler
/// closures are held across the await (never forgotten) and detached before
/// they drop.
async fn await_idb_request(req: web_sys::IdbRequest) -> Result<JsValue> {
	// a oneshot: a bounded channel of one, sent at most once
	let (sender, receiver) = async_channel::bounded(1);
	let sender = std::rc::Rc::new(std::cell::RefCell::new(Some(sender)));
	let onsuccess = Closure::from_func({
		let req = req.clone();
		let sender = sender.clone();
		move |_: web_sys::Event| {
			if let Some(tx) = sender.borrow_mut().take() {
				let _ = tx.try_send(req.result());
			}
		}
	});
	let onerror = Closure::from_func({
		let sender = sender.clone();
		move |ev: web_sys::Event| {
			// swallow the event so it does not reach the global handler
			ev.prevent_default();
			if let Some(tx) = sender.borrow_mut().take() {
				let _ = tx.try_send(Err("idb request failed".into()));
			}
		}
	});
	req.set_onsuccess(Some(onsuccess.as_ref().unchecked_ref()));
	req.set_onerror(Some(onerror.as_ref().unchecked_ref()));
	let result = receiver
		.recv()
		.await
		.map_err(|e| bevyhow!("idb request cancelled: {e}"));
	req.set_onsuccess(None);
	req.set_onerror(None);
	result?.map_jserr()
}

/// Open (creating on first use) the named database, with the single
/// `blobs` object store.
async fn open_db(db_name: &str) -> Result<Db> {
	let req = factory()?.open(db_name).map_jserr()?;
	let onupgrade = Closure::from_func({
		let req = req.clone();
		move |_: web_sys::Event| {
			if let Ok(db) = req.result() {
				let db: IdbDatabase = db.unchecked_into();
				// `create_object_store` errors if it already exists, which we
				// can ignore: this hook only fires on schema upgrade.
				let _ = db.create_object_store(STORE_NAME);
			}
		}
	});
	req.set_onupgradeneeded(Some(onupgrade.as_ref().unchecked_ref()));
	let db = await_idb_request(req.clone().unchecked_into()).await;
	req.set_onupgradeneeded(None);
	db?.dyn_into::<IdbDatabase>()
		.map(Db)
		.map_err(|e| bevyhow!("idb db cast: {e:?}"))
}

/// Probe whether `db_name` exists without creating it: `open` implicitly
/// creates a missing database, but aborting the `versionchange` transaction
/// inside `onupgradeneeded` cancels that creation, so a fresh-created probe
/// resolves through `onerror` (AbortError) and reports absence.
async fn db_exists(db_name: &str) -> Result<bool> {
	let req = factory()?.open(db_name).map_jserr()?;
	let fresh = std::rc::Rc::new(std::cell::Cell::new(false));
	let onupgrade = Closure::from_func({
		let req = req.clone();
		let fresh = fresh.clone();
		move |_: web_sys::Event| {
			fresh.set(true);
			if let Some(txn) = req.transaction() {
				let _ = txn.abort();
			}
		}
	});
	req.set_onupgradeneeded(Some(onupgrade.as_ref().unchecked_ref()));
	let result = await_idb_request(req.clone().unchecked_into()).await;
	req.set_onupgradeneeded(None);
	match result {
		// opened an existing db: close the probe connection via the guard
		Ok(db) => {
			let _ = db.dyn_into::<IdbDatabase>().map(Db);
			Ok(!fresh.get())
		}
		// the aborted fresh creation rejects: absence, not an error
		Err(_) if fresh.get() => Ok(false),
		Err(err) => Err(err),
	}
}

/// The lock a conditional write holds while it checks then writes, one for
/// every database in this tab: a check and a write span two idb transactions,
/// which another write could land between. Per tab, so two tabs writing one
/// object conditionally are not serialized.
static CONDITIONAL_LOCK: async_lock::Mutex<()> = async_lock::Mutex::new(());

impl IndexedDbStore {
	/// The object at `key` in `db_name`, `None` where there is none.
	pub(crate) async fn read(
		db_name: &str,
		key: &str,
	) -> Result<Option<Bytes>> {
		let db = open_db(db_name).await?;
		let tx = db
			.transaction_with_str_and_mode(
				STORE_NAME,
				IdbTransactionMode::Readonly,
			)
			.map_jserr()?;
		let store = tx.object_store(STORE_NAME).map_jserr()?;
		let req = store.get(&JsValue::from_str(key)).map_jserr()?;
		let value = await_idb_request(req).await?;
		match value.is_undefined() || value.is_null() {
			true => None,
			false => Some(Bytes::from(Uint8Array::new(&value).to_vec())),
		}
		.xok()
	}

	/// Write `body` at `key` in `db_name`, or delete it for `None`.
	pub(crate) async fn write(
		db_name: &str,
		key: &str,
		body: Option<&[u8]>,
	) -> Result {
		let db = open_db(db_name).await?;
		let tx = db
			.transaction_with_str_and_mode(
				STORE_NAME,
				IdbTransactionMode::Readwrite,
			)
			.map_jserr()?;
		let store = tx.object_store(STORE_NAME).map_jserr()?;
		let req = match body {
			Some(body) => {
				let arr = Uint8Array::new_with_length(body.len() as u32);
				arr.copy_from(body);
				store
					.put_with_key(&arr, &JsValue::from_str(key))
					.map_jserr()?
			}
			None => store.delete(&JsValue::from_str(key)).map_jserr()?,
		};
		await_idb_request(req).await?;
		Ok(())
	}
}

impl StoreBackend for IndexedDbStore {
	fn id(&self) -> &'static str { "indexeddb" }

	fn describe(&self) -> String { self.root_key().to_string() }

	fn region(&self) -> Option<String> { None }

	fn store_exists(&self) -> SendBoxedFuture<Result<bool>> {
		let db_name = self.db_name.clone();
		Box::pin(SendWrapper::new(async move { db_exists(&db_name).await }))
	}

	fn store_create(&self) -> SendBoxedFuture<Result> {
		let db_name = self.db_name.clone();
		Box::pin(SendWrapper::new(async move {
			open_db(&db_name).await?;
			Ok(())
		}))
	}

	fn store_remove(&self) -> SendBoxedFuture<Result> {
		let db_name = self.db_name.clone();
		Box::pin(SendWrapper::new(async move {
			let req = factory()?.delete_database(&db_name).map_jserr()?;
			await_idb_request(req.unchecked_into()).await?;
			Ok(())
		}))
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
			let db = open_db(&db_name).await?;
			let tx = db
				.transaction_with_str_and_mode(
					STORE_NAME,
					IdbTransactionMode::Readwrite,
				)
				.map_jserr()?;
			let store = tx.object_store(STORE_NAME).map_jserr()?;
			let arr = Uint8Array::new_with_length(body.len() as u32);
			arr.copy_from(&body);
			let req = store
				.put_with_key(&arr, &JsValue::from_str(&key))
				.map_jserr()?;
			await_idb_request(req).await?;
			Ok(())
		}))
	}

	fn exists(&self, path: &FwdPath) -> SendBoxedFuture<Result<bool>> {
		let db_name = self.db_name.clone();
		let key = self.effective_key(path);
		Box::pin(SendWrapper::new(async move {
			let db = open_db(&db_name).await?;
			let tx = db
				.transaction_with_str_and_mode(
					STORE_NAME,
					IdbTransactionMode::Readonly,
				)
				.map_jserr()?;
			let store = tx.object_store(STORE_NAME).map_jserr()?;
			let req = store.get(&JsValue::from_str(&key)).map_jserr()?;
			let value = await_idb_request(req).await?;
			(!value.is_undefined() && !value.is_null()).xok()
		}))
	}

	fn list(&self) -> SendBoxedFuture<Result<Vec<FwdPath>>> {
		let db_name = self.db_name.clone();
		let subfolder_prefix =
			self.subfolder.as_ref().map(|s| format!("{}/", s));
		Box::pin(SendWrapper::new(async move {
			let db = open_db(&db_name).await?;
			let tx = db
				.transaction_with_str_and_mode(
					STORE_NAME,
					IdbTransactionMode::Readonly,
				)
				.map_jserr()?;
			let store = tx.object_store(STORE_NAME).map_jserr()?;
			let req = store.get_all_keys().map_jserr()?;
			let keys_val = await_idb_request(req).await?;
			let keys: js_sys::Array = keys_val.unchecked_into();
			(0..keys.length())
				.filter_map(|i| keys.get(i).as_string())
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
			let db = open_db(&db_name).await?;
			let tx = db
				.transaction_with_str_and_mode(
					STORE_NAME,
					IdbTransactionMode::Readonly,
				)
				.map_jserr()?;
			let store = tx.object_store(STORE_NAME).map_jserr()?;
			let req = store.get(&JsValue::from_str(&key)).map_jserr()?;
			let value = await_idb_request(req).await?;
			if value.is_undefined() || value.is_null() {
				return Err(BlobStore::not_found(&key));
			}
			Bytes::from(Uint8Array::new(&value).to_vec()).xok()
		}))
	}

	fn remove(&self, path: &FwdPath) -> SendBoxedFuture<Result> {
		let db_name = self.db_name.clone();
		let key = self.effective_key(path);
		let path = path.clone();
		Box::pin(SendWrapper::new(async move {
			let db = open_db(&db_name).await?;
			let tx = db
				.transaction_with_str_and_mode(
					STORE_NAME,
					IdbTransactionMode::Readonly,
				)
				.map_jserr()?;
			let store = tx.object_store(STORE_NAME).map_jserr()?;
			let req = store.get(&JsValue::from_str(&key)).map_jserr()?;
			let value = await_idb_request(req).await?;
			if value.is_undefined() || value.is_null() {
				return Err(BlobStore::not_found(&path));
			}
			let tx = db
				.transaction_with_str_and_mode(
					STORE_NAME,
					IdbTransactionMode::Readwrite,
				)
				.map_jserr()?;
			let store = tx.object_store(STORE_NAME).map_jserr()?;
			let req = store.delete(&JsValue::from_str(&key)).map_jserr()?;
			await_idb_request(req).await?;
			Ok(())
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

	/// Checked and written under the tab's conditional lock, the version the
	/// content's digest.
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
			let _guard = CONDITIONAL_LOCK.lock().await;
			let found = Self::read(&db_name, &key).await?;
			BlobConflict::check(
				&condition,
				&path,
				found.as_deref().map(BlobVersion::of).as_ref(),
			)?;
			Self::write(&db_name, &key, Some(&body)).await?;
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
			let _guard = CONDITIONAL_LOCK.lock().await;
			let found = Self::read(&db_name, &key).await?;
			BlobConflict::check(
				&condition,
				&path,
				found.as_deref().map(BlobVersion::of).as_ref(),
			)?;
			if found.is_some() {
				Self::write(&db_name, &key, None).await?;
			}
			Ok(())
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
	use crate::prelude::*;

	// IndexedDB requires a browser environment; the beet wasm test runner
	// uses Deno which has no `window.indexedDB`.
	#[beet_core::test(browser)]
	async fn works() {
		let provider = IndexedDbStore::new("test-store");
		store_test::run(provider).await;
	}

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
}
