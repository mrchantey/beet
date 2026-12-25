use crate::prelude::*;
use base64::prelude::*;
use beet_core::prelude::*;
use bytes::Bytes;
use core::ops::Range;
use js_sys::wasm_bindgen::JsCast;

/// A store provider backed by browser localStorage.
///
/// Uses `store:<store_name>:<path>` as the localStorage key prefix.
///
/// ## Large files
/// A file is one string under its key, so it is held whole to write or read any
/// of it: one is taken up to 3 MiB, and a longer one refused by name.
#[derive(Debug, Clone, Component, Reflect)]
#[reflect(Component)]
#[component(on_insert = BlobStore::on_insert::<Self>)]
pub struct LocalStorageStore {
	/// The store name used as part of the localStorage key prefix.
	store_name: SmolStr,
	/// Optional subfolder prefix for all keys.
	#[reflect(default)]
	subfolder: Option<FwdPath>,
}

impl LocalStorageStore {
	/// Creates a new localStorage-backed store provider for the given store.
	pub fn new(store_name: impl Into<SmolStr>) -> Self {
		Self {
			store_name: store_name.into(),
			subfolder: None,
		}
	}

	/// Set the subfolder prefix for all keys.
	pub fn with_subfolder(mut self, subfolder: impl Into<FwdPath>) -> Self {
		self.subfolder = Some(subfolder.into());
		self
	}

	fn store_prefix(&self) -> String { format!("store:{}:", self.store_name) }

	/// Compose the localStorage key for the store and path.
	fn storage_key(&self, path: &FwdPath) -> String {
		let effective = match &self.subfolder {
			Some(sub) => format!("{}/{}", sub, path),
			None => path.to_string(),
		};
		self.store_prefix().xtend(&effective)
	}

	fn local_storage() -> web_sys::Storage {
		// deno also has localstorage so perform unchecked cast
		js_sys::global()
			.unchecked_into::<web_sys::Window>()
			.local_storage()
			.expect("LocalStorage is not available")
			.expect("Failed to access localStorage")
	}
}

impl LocalStorageStore {
	/// A file is taken whole up to 3 MiB, what base64 leaves of the 5 MiB a
	/// browser grants an origin.
	const FILES: WholeFiles = WholeFiles::up_to(3 * 1024 * 1024);
}

impl StoreBackend for LocalStorageStore {
	fn id(&self) -> &'static str { "localstorage" }

	fn describe(&self) -> String { self.root_key().to_string() }

	fn region(&self) -> Option<String> { None }

	fn store_exists(&self) -> SendBoxedFuture<Result<bool>> {
		let prefix = self.store_prefix();
		Box::pin(async move {
			let storage = Self::local_storage();
			for i in 0..storage.length().unwrap_or(0) {
				if let Some(key) = storage.key(i).ok().flatten() {
					if key.starts_with(&prefix) {
						return true.xok();
					}
				}
			}
			false.xok()
		})
	}

	fn store_create(&self) -> SendBoxedFuture<Result> {
		// No-op for localStorage
		Box::pin(async { ().xok() })
	}

	fn store_remove(&self) -> SendBoxedFuture<Result> {
		let prefix = self.store_prefix();
		Box::pin(async move {
			let storage = Self::local_storage();
			let keys: Vec<String> = (0..storage.length().unwrap_or(0))
				.filter_map(|i| storage.key(i).ok().flatten())
				.filter(|key| key.starts_with(&prefix))
				.collect();
			for key in keys {
				storage.remove_item(&key).ok();
			}
			().xok()
		})
	}
}

impl BlobProvider for LocalStorageStore {
	fn box_clone(&self) -> Box<dyn BlobProvider> { Box::new(self.clone()) }

	fn with_subfolder(&self, path: FwdPath) -> Box<dyn BlobProvider> {
		Box::new(LocalStorageStore {
			store_name: self.store_name.clone(),
			subfolder: Some(match &self.subfolder {
				Some(existing) => existing.join(&path),
				None => path,
			}),
		})
	}

	fn base(&self) -> Box<dyn BlobProvider> {
		Box::new(LocalStorageStore {
			subfolder: None,
			..self.clone()
		})
	}

	fn root_key(&self) -> SmolStr {
		format!("localstorage:{}", self.store_name).into()
	}

	fn subfolder(&self) -> FwdPath {
		self.subfolder.clone().unwrap_or_default()
	}

	fn insert(&self, path: &FwdPath, body: Bytes) -> SendBoxedFuture<Result> {
		let key = self.storage_key(path);
		let value = BASE64_STANDARD.encode(body);
		Box::pin(async move {
			Self::local_storage().set_item(&key, &value).map_jserr()?;
			().xok()
		})
	}

	/// One base64 string.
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
		let key = self.storage_key(path);
		Box::pin(async move {
			let storage = Self::local_storage();
			let value = storage.get_item(&key).map_jserr()?;
			value.is_some().xok()
		})
	}

	fn list(&self) -> SendBoxedFuture<Result<Vec<FwdPath>>> {
		let prefix = self.store_prefix();
		let subfolder_prefix =
			self.subfolder.as_ref().map(|s| format!("{}/", s));
		Box::pin(async move {
			let storage = Self::local_storage();
			(0..storage.length().unwrap_or(0))
				.filter_map(|i| storage.key(i).ok().flatten())
				.filter_map(|key| {
					let raw = key.strip_prefix(&prefix)?;
					let rel = match &subfolder_prefix {
						Some(p) => raw.strip_prefix(p.as_str())?,
						None => raw,
					};
					Some(FwdPath::new(rel))
				})
				.collect()
		})
	}

	fn get(&self, path: &FwdPath) -> SendBoxedFuture<Result<Bytes>> {
		let key = self.storage_key(path);
		Box::pin(async move {
			let value = Self::local_storage().get_item(&key).map_jserr()?;
			match value {
				Some(val) => {
					// base64 is no_std here, so DecodeError lacks the `Error`
					// impl BevyError's blanket `From` needs; wrap via Display.
					let bytes = BASE64_STANDARD
						.decode(val)
						.map_err(|err| bevyhow!("{err}"))?;
					Bytes::from(bytes).xok()
				}
				None => Err(BlobStore::not_found(&key)),
			}
		})
	}

	fn remove(&self, path: &FwdPath) -> SendBoxedFuture<Result> {
		let key = self.storage_key(path);
		let this = self.clone();
		let path = path.clone();
		Box::pin(async move {
			match this.exists(&path).await? {
				true => {
					Self::local_storage().remove_item(&key).map_jserr()?;
					().xok()
				}
				false => Err(BlobStore::not_found(&key)),
			}
		})
	}

	fn conditional_writes(&self) -> bool { true }

	fn get_versioned(
		&self,
		path: &FwdPath,
	) -> SendBoxedFuture<Result<Option<(Bytes, BlobVersion)>>> {
		let key = self.storage_key(path);
		Box::pin(async move {
			Self::read(&key)?
				.map(|bytes| {
					let version = BlobVersion::of(&bytes);
					(bytes, version)
				})
				.xok()
		})
	}

	/// Checked and written in one synchronous step, which nothing in the tab
	/// can interleave, the version the content's digest.
	fn insert_if(
		&self,
		path: &FwdPath,
		body: Bytes,
		condition: BlobCondition,
	) -> SendBoxedFuture<Result<BlobVersion>> {
		let key = self.storage_key(path);
		let path = path.clone();
		Box::pin(async move {
			let found = Self::read(&key)?;
			BlobConflict::check(
				&condition,
				&path,
				found.as_deref().map(BlobVersion::of).as_ref(),
			)?;
			Self::local_storage()
				.set_item(&key, &BASE64_STANDARD.encode(&body))
				.map_jserr()?;
			BlobVersion::of(&body).xok()
		})
	}

	fn remove_if(
		&self,
		path: &FwdPath,
		condition: BlobCondition,
	) -> SendBoxedFuture<Result> {
		let key = self.storage_key(path);
		let path = path.clone();
		Box::pin(async move {
			let found = Self::read(&key)?;
			BlobConflict::check(
				&condition,
				&path,
				found.as_deref().map(BlobVersion::of).as_ref(),
			)?;
			Self::local_storage().remove_item(&key).map_jserr()?;
			Ok(())
		})
	}

	fn public_url(
		&self,
		_path: &FwdPath,
	) -> SendBoxedFuture<Result<Option<String>>> {
		Box::pin(async move { None.xok() })
	}
}

impl LocalStorageStore {
	/// The object at `key`, `None` where there is none.
	fn read(key: &str) -> Result<Option<Bytes>> {
		Self::local_storage()
			.get_item(key)
			.map_jserr()?
			.map(|value| {
				// base64 is no_std here, so DecodeError lacks the `Error`
				// impl BevyError's blanket `From` needs; wrap via Display.
				BASE64_STANDARD
					.decode(value)
					.map(Bytes::from)
					.map_err(|err| bevyhow!("{err}"))
			})
			.transpose()
	}
}

/// A single global `storage` event listener forwarding cross-tab localStorage
/// mutations into the [`BlobEventBus`], refcounted across all
/// [`LocalStorageStore`]s.
///
/// `storage` only fires for *other* tabs, so same-tab writes are covered by the
/// write-path [`BlobEvent`] trigger instead. Installed by
/// [`add_local_storage_store_watcher`] on the first store, torn down on the last.
///
/// `!Send` (it owns the JS closure), so it lives in a [`NonSend`](bevy::ecs::system::NonSend)
/// resource.
#[derive(Default)]
pub(crate) struct LocalStorageBlobWatcher {
	/// The forwarding task, cancelled (dropping its JS listener) on the last
	/// unsubscribe.
	task: Option<AsyncTask>,
	/// Number of active [`LocalStorageStore`]s.
	subscribers: usize,
}

/// Install the global `storage` listener on the first [`LocalStorageStore`].
pub(crate) fn add_local_storage_store_watcher(
	_ev: On<Add<LocalStorageStore>>,
	bus: Res<BlobEventBus>,
	spawner: Res<AsyncSpawner>,
	mut watcher: NonSendMut<LocalStorageBlobWatcher>,
) {
	watcher.subscribers += 1;
	if watcher.subscribers > 1 {
		return;
	}
	let sender = bus.sender.clone();
	watcher.task = Some(spawner.spawn_local(async move {
		let mut listener =
			HtmlEventListener::<web_sys::StorageEvent>::new("storage");
		while let Some(ev) = listener.next_event().await {
			if let Some(event) = storage_event_to_blob(&ev) {
				sender.try_send(event).ok();
			}
		}
	}));
}

/// Drop the refcount, tearing down the listener on the last
/// [`LocalStorageStore`].
pub(crate) fn remove_local_storage_store_watcher(
	_ev: On<Remove<LocalStorageStore>>,
	mut watcher: NonSendMut<LocalStorageBlobWatcher>,
) {
	watcher.subscribers = watcher.subscribers.saturating_sub(1);
	if watcher.subscribers == 0 {
		watcher.task = None;
	}
}

/// Map a `storage` event to a [`BlobEvent`], or `None` if its key is not a beet
/// store key. Derives the kind from `oldValue` / `newValue` null-ness.
fn storage_event_to_blob(ev: &web_sys::StorageEvent) -> Option<BlobEvent> {
	let key = ev.key()?;
	// key format: `store:{store_name}:{path}`
	let rest = key.strip_prefix("store:")?;
	let (store_name, path) = rest.split_once(':')?;
	let kind = match (ev.old_value().is_some(), ev.new_value().is_some()) {
		(false, true) => BlobEventKind::Created,
		(true, false) => BlobEventKind::Removed,
		_ => BlobEventKind::Changed,
	};
	let store = BlobStore::new(LocalStorageStore::new(store_name));
	// a key no path names is no blob of this store
	Some(BlobEvent::new(store, FwdPath::new(path).ok()?, kind))
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	// localStorage requires a browser environment; the beet wasm test runner
	// uses Deno which has no `window.localStorage`.
	#[beet_core::test(browser)]
	async fn works() {
		let provider = LocalStorageStore::new("test-store");
		store_test::run(provider).await;
	}

	#[beet_core::test(browser)]
	async fn table() {
		table_test::run(
			JsonTableStore::over(BlobStore::new(LocalStorageStore::new(
				"test-table",
			)))
			.unwrap(),
		)
		.await;
	}
}
