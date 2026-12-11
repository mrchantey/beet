//! [`StoreFork`]: a local store forked off an upstream one, the fork a process
//! keeps of a package store it does not own.

use crate::prelude::*;
use beet_core::prelude::*;
use bytes::Bytes;

/// A local store forked off an upstream one: reads are local-first, falling
/// through to the upstream for a key the local does not hold; writes land
/// local; a listing is the union.
///
/// The composition behind `--store-fork`: a browser forks the site's http package store
/// into IndexedDB, a terminal pulling a remote site forks it into an `fs` dir,
/// and a headless process on a remote package store composes the same pair and never
/// writes. It is a store composition with no surface dependency, so the first
/// edit to a published scene lands in the local store and every later boot
/// reads the fork from there while everything unedited still comes from
/// upstream. A key only the upstream holds cannot be removed: the fork keeps
/// no tombstones, so a removal reaches only the local copy.
///
/// Erased on construction rather than a reflected component: its two halves
/// are already erased stores, composed by whichever driver resolved them.
///
/// A fork may carry a mark ([`with_mark`](Self::with_mark)), its edited
/// state: in a browser, a key in IndexedDB ([`MARK_DB`](Self::MARK_DB)) set
/// by the fork's first write and read by the origin's service worker, which
/// tells a returning editor from a first visitor before any runtime has
/// booted ([`is_edited`](Self::is_edited)). Every write is also announced on
/// a `BroadcastChannel` named by the mark, so the worker follows the tab
/// that wrote. Merely reading or caching an upstream value never sets it.
/// Every other runtime carries the mark inert.
///
/// A fork may also keep what it read from its upstream
/// ([`with_cache`](Self::with_cache)): every upstream read lands in the cache,
/// and an upstream that cannot be reached at all (a transport failure, never
/// an answer such as a `404`) is read from it instead, so a page a browser
/// has visited serves with the network off. The cache is never read while
/// the upstream answers, so it can never shadow a newer upstream.
///
/// A change routes to the fork from three keys: its own base (what its
/// [`WatchDir`] keys the watcher's events to), the local half's and the
/// upstream's (a half spawned as its own store emits keyed to itself). Every
/// other store compares one key, so the fork answers
/// [`did_change`](BlobProvider::did_change) and
/// [`matches_object`](BlobProvider::matches_object) for all three.
#[derive(Clone)]
pub struct StoreFork {
	/// The store writes land in and reads try first.
	local: BlobStore,
	/// The store reads fall through to, never written.
	upstream: BlobStore,
	/// What the upstream last answered, read when it cannot be reached.
	cache: Option<BlobStore>,
	/// The key a browser keeps the fork's edited state under, see
	/// [`StoreUri::fork_mark`].
	mark: Option<SmolStr>,
}

impl StoreFork {
	/// The IndexedDB database a browser keeps every fork's edited state in,
	/// one key per mark in its `blobs` object store
	/// ([`IndexedDbStore::OBJECT_STORE`]).
	pub const MARK_DB: &'static str = "beet-fork";
	/// The object store [`MARK_DB`](Self::MARK_DB) keeps the marks in.
	#[cfg(all(target_arch = "wasm32", feature = "std"))]
	pub const MARK_STORE: &'static str = IndexedDbStore::OBJECT_STORE;
	/// The object store [`MARK_DB`](Self::MARK_DB) keeps the marks in, the
	/// one every browser store database holds.
	#[cfg(not(all(target_arch = "wasm32", feature = "std")))]
	pub const MARK_STORE: &'static str = "blobs";

	/// `local` forked off `upstream`.
	pub fn new(local: BlobStore, upstream: BlobStore) -> Self {
		Self {
			local,
			upstream,
			cache: None,
			mark: None,
		}
	}

	/// Keep the fork's edited state under `mark` ([`StoreUri::fork_mark`]),
	/// in a browser.
	pub fn with_mark(mut self, mark: impl Into<SmolStr>) -> Self {
		self.mark = Some(mark.into());
		self
	}

	/// Keep every upstream read in `cache`, read when the upstream cannot be
	/// reached.
	pub fn with_cache(mut self, cache: BlobStore) -> Self {
		self.cache = Some(cache);
		self
	}

	/// The local half, where writes land.
	pub fn local(&self) -> &BlobStore { &self.local }

	/// The upstream half, read through.
	pub fn upstream(&self) -> &BlobStore { &self.upstream }

	/// Whether this fork has been written: in a browser, whether its mark is
	/// set. A fork carrying no mark, or outside a browser, reads `false`.
	///
	/// ## Errors
	/// Errors when the browser's database cannot be read.
	pub async fn is_edited(&self) -> Result<bool> {
		cfg_if! {
			if #[cfg(all(target_arch = "wasm32", feature = "std"))] {
				match self.mark.clone() {
					Some(mark) => send_wrapper::SendWrapper::new(async move {
						IndexedDbStore::read(Self::MARK_DB, &mark).await
					})
					.await?
					.is_some()
					.xok(),
					None => Ok(false),
				}
			} else {
				Ok(false)
			}
		}
	}

	/// A write landed local: in a browser, set the mark and tell every other
	/// runtime of this origin reading the fork, a service worker among them.
	async fn mark_written(&self) {
		#[cfg(all(target_arch = "wasm32", feature = "std"))]
		if let Some(mark) = self.mark.clone() {
			// the browser's handles are not `Send`, and the runtime that
			// awaits them is single threaded
			send_wrapper::SendWrapper::new(async move {
				if let Err(err) =
					IndexedDbStore::write(Self::MARK_DB, &mark, Some(b"1"))
						.await
				{
					warn!(
						"fork `{mark}` could not keep its edited state: {err}"
					);
				}
				if let Ok(channel) = web_sys::BroadcastChannel::new(&mark) {
					channel
						.post_message(&wasm_bindgen::JsValue::from_str(
							"written",
						))
						.ok();
					channel.close();
				}
			})
			.await;
		}
	}

	/// This fork with each store `scope` makes of its halves.
	fn scoped(&self, scope: impl Fn(&BlobStore) -> BlobStore) -> Self {
		Self {
			local: scope(&self.local),
			upstream: scope(&self.upstream),
			cache: self.cache.as_ref().map(&scope),
			mark: self.mark.clone(),
		}
	}

	/// `read` of the upstream, landing in the cache when it answers and read
	/// from the cache when the upstream cannot be reached at all.
	async fn read_upstream<T: 'static + Send>(
		&self,
		read: impl Fn(&BlobStore) -> SendBoxedFuture<Result<T>>,
		keep: impl AsyncFnOnce(&BlobStore, &T) -> Result,
	) -> Result<T> {
		let Some(cache) = &self.cache else {
			return read(&self.upstream).await;
		};
		match read(&self.upstream).await {
			Ok(value) => {
				if let Err(err) = keep(cache, &value).await {
					debug!("fork cache `{}`: {err}", cache.describe());
				}
				Ok(value)
			}
			// the upstream answered: its answer stands
			Err(err) if err.downcast_ref::<HttpError>().is_some() => Err(err),
			Err(err) => read(cache).await.map_err(|_| err),
		}
	}
}

impl StoreBackend for StoreFork {
	fn id(&self) -> &'static str { "fork" }

	fn describe(&self) -> String { self.root_key().to_string() }

	fn region(&self) -> Option<String> { self.upstream.region() }

	/// The upstream is the store; the local half is created on demand.
	fn store_exists(&self) -> SendBoxedFuture<Result<bool>> {
		self.upstream.store_exists()
	}

	fn store_create(&self) -> SendBoxedFuture<Result> {
		self.local.store_create()
	}

	fn store_remove(&self) -> SendBoxedFuture<Result> {
		self.local.store_remove()
	}
}

impl StoreFork {
	/// The upstream's object at `path` and the version a local copy of its
	/// bytes would have, `None` where the upstream holds none.
	async fn upstream_versioned(
		&self,
		path: &FwdPath,
	) -> Result<Option<(Bytes, BlobVersion)>> {
		let exists = self
			.read_upstream(|store| store.exists(path), async |_, _| OK)
			.await?;
		if !exists {
			return Ok(None);
		}
		let bytes = self
			.read_upstream(
				|store| store.get(path),
				async |cache, bytes: &Bytes| {
					cache.insert(path, bytes.clone()).await
				},
			)
			.await?;
		let version = BlobVersion::of(&bytes);
		Some((bytes, version)).xok()
	}
}

impl BlobProvider for StoreFork {
	fn box_clone(&self) -> Box<dyn BlobProvider> { Box::new(self.clone()) }

	/// Both halves scope together, so keys keep corresponding.
	fn with_subdir(&self, path: FwdPath) -> Box<dyn BlobProvider> {
		Box::new(self.scoped(|store| store.with_subdir(path.clone())))
	}

	/// The pair of bases: what a watcher keys this store's events to.
	fn base(&self) -> Box<dyn BlobProvider> {
		Box::new(self.scoped(BlobStore::base))
	}

	/// Both halves rebase through their own rules, and must agree on where the
	/// entry landed: a local half that cannot follow the upstream above its
	/// root (a browser database under an `fs` upstream) is an error naming it,
	/// since keys that no longer correspond would silently shadow nothing.
	fn rebase(
		&self,
		entry_name: &FwdPath,
		root: &SmolPath,
	) -> Result<(Box<dyn BlobProvider>, FwdPath)> {
		let (upstream, upstream_entry) =
			self.upstream.rebase(entry_name, root)?;
		let (local, local_entry) = self.local.rebase(entry_name, root)?;
		if local_entry != upstream_entry {
			bevybail!(
				"store fork `{}` and its upstream `{}` disagree on the entry after \
				 rebasing to `{root}` (`{local_entry}` vs `{upstream_entry}`)",
				self.local.root_key(),
				self.upstream.root_key()
			);
		}
		// the cache keeps the upstream's keys, so it rebases as the upstream did
		let cache = self
			.cache
			.as_ref()
			.map(|cache| cache.rebase(entry_name, root))
			.transpose()?
			.map(|(cache, _)| BlobStore::from_arc(cache.into()));
		(
			Box::new(Self {
				local: BlobStore::from_arc(local.into()),
				upstream: BlobStore::from_arc(upstream.into()),
				cache,
				mark: self.mark.clone(),
			}) as Box<dyn BlobProvider>,
			upstream_entry,
		)
			.xok()
	}

	fn root_key(&self) -> SmolStr {
		format!(
			"fork:{}+{}",
			self.local.root_key(),
			self.upstream.root_key()
		)
		.into()
	}

	fn subdir(&self) -> FwdPath { self.local.subdir() }

	/// The upstream's watch dir, else the local's: edits to either are edits
	/// to what this store reads.
	fn watch_dir(&self) -> Option<AbsPath> {
		self.upstream.watch_dir().or_else(|| self.local.watch_dir())
	}

	fn base_dir(&self) -> Option<AbsPath> {
		self.upstream.base_dir().or_else(|| self.local.base_dir())
	}

	/// A change keyed to this fork, or to either half, is a change to it.
	fn did_change(&self, event: &BlobEvent) -> bool {
		(self.root_key() == event.store.root_key()
			&& key_covers(&self.subdir(), &event.root_relative_path()))
			|| self.local.did_change(event)
			|| self.upstream.did_change(event)
	}

	/// The object at `path`, keyed to this fork or to either half.
	fn matches_object(&self, event: &BlobEvent, path: &FwdPath) -> bool {
		(self.root_key() == event.store.root_key()
			&& self.subdir().join(path) == event.root_relative_path())
			|| self.local.matches_object(event, path)
			|| self.upstream.matches_object(event, path)
	}

	fn insert(&self, path: &FwdPath, body: Bytes) -> SendBoxedFuture<Result> {
		let write = BlobProvider::insert(&self.local, path, body);
		let fork = self.clone();
		Box::pin(async move {
			write.await?;
			fork.mark_written().await;
			OK
		})
	}

	/// The union, each key once, in order: an unreachable upstream lists
	/// what its cache holds.
	fn list(&self) -> SendBoxedFuture<Result<Vec<FwdPath>>> {
		let fork = self.clone();
		Box::pin(async move {
			let mut keys = fork.local.list().await?;
			let upstream = fork
				.read_upstream(|store| store.list(), async |_, _| OK)
				.await?;
			for key in upstream {
				if !keys.contains(&key) {
					keys.push(key);
				}
			}
			keys.sort();
			keys.xok()
		})
	}

	fn get(&self, path: &FwdPath) -> SendBoxedFuture<Result<Bytes>> {
		let fork = self.clone();
		let path = path.clone();
		Box::pin(async move {
			if fork.local.exists(&path).await? {
				return fork.local.get(&path).await;
			}
			fork.read_upstream(
				|store| store.get(&path),
				async |cache, bytes: &Bytes| {
					cache.insert(&path, bytes.clone()).await
				},
			)
			.await
		})
	}

	fn exists(&self, path: &FwdPath) -> SendBoxedFuture<Result<bool>> {
		let fork = self.clone();
		let path = path.clone();
		Box::pin(async move {
			if fork.local.exists(&path).await? {
				return Ok(true);
			}
			fork.read_upstream(|store| store.exists(&path), async |_, _| OK)
				.await
		})
	}

	fn remove(&self, path: &FwdPath) -> SendBoxedFuture<Result> {
		let fork = self.clone();
		let path = path.clone();
		Box::pin(async move {
			// a key only the upstream holds has no local copy to remove
			if !fork.local.exists(&path).await? {
				return OK;
			}
			fork.local.remove(&path).await?;
			fork.mark_written().await;
			OK
		})
	}

	/// Conditional writes land local, so a fork has them where its local
	/// half does.
	fn conditional_writes(&self) -> bool { self.local.conditional_writes() }

	/// The local copy with its version, else the upstream's object at the
	/// version a local copy of its bytes would have ([`BlobVersion::of`]),
	/// so a swap on what the fork read is checked against what it shows.
	fn get_versioned(
		&self,
		path: &FwdPath,
	) -> SendBoxedFuture<Result<Option<(Bytes, BlobVersion)>>> {
		let fork = self.clone();
		let path = path.clone();
		Box::pin(async move {
			if let Some(found) = fork.local.get_versioned(&path).await? {
				return Ok(Some(found));
			}
			fork.upstream_versioned(&path).await
		})
	}

	/// `condition` checked against what the fork shows, then the write lands
	/// local: on the local copy's version where there is one, else as a
	/// create, so a concurrent local write still conflicts.
	fn insert_if(
		&self,
		path: &FwdPath,
		body: Bytes,
		condition: BlobCondition,
	) -> SendBoxedFuture<Result<BlobVersion>> {
		let fork = self.clone();
		let path = path.clone();
		Box::pin(async move {
			let version = match fork.local.exists(&path).await? {
				true => fork.local.insert_if(&path, body, condition).await?,
				false => {
					let found = fork.upstream_versioned(&path).await?;
					BlobConflict::check(
						&condition,
						&path,
						found.as_ref().map(|(_, version)| version),
					)?;
					fork.local
						.insert_if(&path, body, BlobCondition::Absent)
						.await?
				}
			};
			fork.mark_written().await;
			version.xok()
		})
	}

	/// The local copy removed when `condition` holds of it; a key only the
	/// upstream holds has no local copy, so as [`remove`](Self::remove) it is
	/// left, once `condition` holds of the upstream's.
	fn remove_if(
		&self,
		path: &FwdPath,
		condition: BlobCondition,
	) -> SendBoxedFuture<Result> {
		let fork = self.clone();
		let path = path.clone();
		Box::pin(async move {
			if !fork.local.exists(&path).await? {
				let found = fork.upstream_versioned(&path).await?;
				return BlobConflict::check(
					&condition,
					&path,
					found.as_ref().map(|(_, version)| version),
				);
			}
			fork.local.remove_if(&path, condition).await?;
			fork.mark_written().await;
			OK
		})
	}

	fn public_url(
		&self,
		path: &FwdPath,
	) -> SendBoxedFuture<Result<Option<String>>> {
		let (local, upstream) = (self.local.clone(), self.upstream.clone());
		let path = path.clone();
		Box::pin(async move {
			match local.exists(&path).await? {
				true => local.public_url(&path).await,
				false => upstream.public_url(&path).await,
			}
		})
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use bytes::Bytes;

	/// A fork of two seeded memory stores: `shared.txt` in both (the local
	/// copy edited), `upstream.txt` only upstream, `local.txt` only local.
	async fn fork() -> (BlobStore, BlobStore, BlobStore) {
		let local = BlobStore::temp();
		let upstream = BlobStore::temp();
		for (store, path, body) in [
			(&upstream, "shared.txt", "published"),
			(&upstream, "upstream.txt", "upstream"),
			(&local, "shared.txt", "edited"),
			(&local, "local.txt", "local"),
		] {
			store
				.insert(&FwdPath::new(path).unwrap(), body)
				.await
				.unwrap();
		}
		let fork =
			BlobStore::new(StoreFork::new(local.clone(), upstream.clone()));
		(fork, local, upstream)
	}

	/// A read is local-first: a key both hold reads the local copy, a key
	/// only the upstream holds falls through, a key neither holds is a miss.
	#[beet_core::test]
	async fn reads_local_first() {
		let (fork, ..) = fork().await;
		let read = async |path: &str| {
			fork.get(&FwdPath::new(path).unwrap())
				.await
				.map(|bytes| String::from_utf8_lossy(&bytes).to_string())
		};
		read("shared.txt").await.unwrap().xpect_eq("edited");
		read("upstream.txt").await.unwrap().xpect_eq("upstream");
		read("local.txt").await.unwrap().xpect_eq("local");
		read("missing.txt").await.xpect_err();
		fork.exists(&fwd_path!("upstream.txt"))
			.await
			.unwrap()
			.xpect_true();
		fork.exists(&fwd_path!("missing.txt"))
			.await
			.unwrap()
			.xpect_false();
	}

	/// A write lands local and never reaches the upstream, and a removal
	/// reaches only the local copy so the upstream's shows through again.
	#[beet_core::test]
	async fn writes_land_local() {
		let (fork, local, upstream) = fork().await;
		fork.insert(&fwd_path!("new.txt"), Bytes::from_static(b"new"))
			.await
			.unwrap();
		local
			.exists(&fwd_path!("new.txt"))
			.await
			.unwrap()
			.xpect_true();
		upstream
			.exists(&fwd_path!("new.txt"))
			.await
			.unwrap()
			.xpect_false();
		fork.remove(&fwd_path!("shared.txt")).await.unwrap();
		fork.get(&fwd_path!("shared.txt"))
			.await
			.unwrap()
			.xpect_eq(Bytes::from_static(b"published"));
		// a key only the upstream holds has no local copy, so a removal
		// changes nothing, as a repo releasing a blob it never copied does
		fork.remove(&fwd_path!("upstream.txt")).await.unwrap();
		upstream
			.exists(&fwd_path!("upstream.txt"))
			.await
			.unwrap()
			.xpect_true();
	}

	/// A conditional write is checked against what the fork shows: an
	/// upstream-only key swaps on its bytes' version and lands local, a create
	/// over it conflicts, and a stale version conflicts.
	#[beet_core::test]
	async fn writes_conditionally_over_what_it_shows() {
		let (fork, local, upstream) = fork().await;
		fork.conditional_writes().xpect_true();
		let path = fwd_path!("upstream.txt");
		let (_, version) = fork.get_versioned(&path).await.unwrap().unwrap();
		version.clone().xpect_eq(BlobVersion::of(b"upstream"));
		fork.insert_if(
			&path,
			Bytes::from_static(b"one"),
			BlobCondition::Absent,
		)
		.await
		.unwrap_err()
		.downcast_ref::<BlobConflict>()
		.xpect_some();
		let written = fork
			.insert_if(
				&path,
				Bytes::from_static(b"one"),
				BlobCondition::Matches(version.clone()),
			)
			.await
			.unwrap();
		local
			.get(&path)
			.await
			.unwrap()
			.xpect_eq(Bytes::from_static(b"one"));
		upstream
			.get(&path)
			.await
			.unwrap()
			.xpect_eq(Bytes::from_static(b"upstream"));
		// the stale version no longer holds, the written one does
		fork.insert_if(
			&path,
			Bytes::from_static(b"two"),
			BlobCondition::Matches(version),
		)
		.await
		.unwrap_err()
		.downcast_ref::<BlobConflict>()
		.xpect_some();
		fork.remove_if(&path, BlobCondition::Matches(written))
			.await
			.unwrap();
		fork.get(&path)
			.await
			.unwrap()
			.xpect_eq(Bytes::from_static(b"upstream"));
	}

	/// A listing is the union, each key once, and a subdir scopes both halves.
	#[beet_core::test]
	async fn lists_the_union() {
		let (fork, ..) = fork().await;
		fork.list().await.unwrap().xpect_eq(vec![
			fwd_path!("local.txt"),
			fwd_path!("shared.txt"),
			fwd_path!("upstream.txt"),
		]);
		let scoped = fork.with_subdir(fwd_path!("docs"));
		scoped
			.insert(&fwd_path!("a.md"), Bytes::from_static(b"a"))
			.await
			.unwrap();
		fork.exists(&fwd_path!("docs/a.md"))
			.await
			.unwrap()
			.xpect_true();
		scoped
			.list()
			.await
			.unwrap()
			.xpect_eq(vec![fwd_path!("a.md")]);
	}

	/// Both halves rebase together, so a key keeps naming the same file on
	/// each side.
	/// An event keyed to either half or to the fork's own base (what its
	/// watcher keys to) is a change to a scoped fork and to its blob, so a
	/// fork-backed package store reloads and its documents re-read; a sibling
	/// object or an unrelated store is neither.
	#[beet_core::test]
	fn routes_events_from_either_half_and_its_base() {
		let (local, upstream) = (BlobStore::temp(), BlobStore::temp());
		let fork =
			BlobStore::new(StoreFork::new(local.clone(), upstream.clone()));
		let scoped = fork.with_subdir(fwd_path!("docs"));
		let blob = scoped.blob(fwd_path!("a.md"));
		let event = |store: &BlobStore, path: &str| {
			BlobEvent::new(
				store.clone(),
				FwdPath::new(path).unwrap(),
				BlobEventKind::Changed,
			)
		};
		for source in [&local, &upstream, &fork.base()] {
			scoped.did_change(&event(source, "docs/a.md")).xpect_true();
			blob.matches_event(&event(source, "docs/a.md")).xpect_true();
			blob.matches_event(&event(source, "docs/b.md"))
				.xpect_false();
		}
		let unrelated = BlobStore::temp();
		scoped
			.did_change(&event(&unrelated, "docs/a.md"))
			.xpect_false();
		blob.matches_event(&event(&unrelated, "docs/a.md"))
			.xpect_false();
	}

	/// An upstream that fails every read, unreachable (a transport failure)
	/// or answering each with a `404`.
	#[derive(Clone)]
	struct FailingUpstream {
		answers: bool,
	}

	impl FailingUpstream {
		fn fail<T>(&self) -> SendBoxedFuture<Result<T>>
		where
			T: 'static + Send,
		{
			let err: BevyError = match self.answers {
				true => HttpError::from_status(StatusCode::NOT_FOUND).into(),
				false => bevyhow!("connection refused"),
			};
			Box::pin(async move { Err(err) })
		}
	}

	impl StoreBackend for FailingUpstream {
		fn id(&self) -> &'static str { "failing" }
		fn describe(&self) -> String { "failing".into() }
		fn region(&self) -> Option<String> { None }
		fn store_exists(&self) -> SendBoxedFuture<Result<bool>> { self.fail() }
		fn store_create(&self) -> SendBoxedFuture<Result> { self.fail() }
		fn store_remove(&self) -> SendBoxedFuture<Result> { self.fail() }
	}

	impl BlobProvider for FailingUpstream {
		fn box_clone(&self) -> Box<dyn BlobProvider> { Box::new(self.clone()) }
		fn with_subdir(&self, _path: FwdPath) -> Box<dyn BlobProvider> {
			self.box_clone()
		}
		fn base(&self) -> Box<dyn BlobProvider> { self.box_clone() }
		fn root_key(&self) -> SmolStr { "failing".into() }
		fn insert(
			&self,
			_path: &FwdPath,
			_body: Bytes,
		) -> SendBoxedFuture<Result> {
			self.fail()
		}
		fn list(&self) -> SendBoxedFuture<Result<Vec<FwdPath>>> { self.fail() }
		fn get(&self, _path: &FwdPath) -> SendBoxedFuture<Result<Bytes>> {
			self.fail()
		}
		fn exists(&self, _path: &FwdPath) -> SendBoxedFuture<Result<bool>> {
			self.fail()
		}
		fn remove(&self, _path: &FwdPath) -> SendBoxedFuture<Result> {
			self.fail()
		}
		fn public_url(
			&self,
			_path: &FwdPath,
		) -> SendBoxedFuture<Result<Option<String>>> {
			self.fail()
		}
	}

	/// What a fork read from its upstream serves once the upstream cannot be
	/// reached, a listing included, while an upstream that answers is never
	/// shadowed by it, and a key never read fails with the upstream's error.
	#[beet_core::test]
	async fn an_unreachable_upstream_reads_the_cache() {
		let (_, local, upstream) = fork().await;
		let cache = BlobStore::temp();
		let online =
			StoreFork::new(local.clone(), upstream).with_cache(cache.clone());
		online
			.get(&fwd_path!("upstream.txt"))
			.await
			.unwrap()
			.xpect_eq(Bytes::from_static(b"upstream"));
		// a local hit is no upstream read
		online.get(&fwd_path!("local.txt")).await.unwrap();
		cache
			.list()
			.await
			.unwrap()
			.xpect_eq(vec![fwd_path!("upstream.txt")]);

		let offline = BlobStore::new(
			StoreFork::new(
				local.clone(),
				BlobStore::new(FailingUpstream { answers: false }),
			)
			.with_cache(cache.clone()),
		);
		offline
			.get(&fwd_path!("upstream.txt"))
			.await
			.unwrap()
			.xpect_eq(Bytes::from_static(b"upstream"));
		offline
			.exists(&fwd_path!("upstream.txt"))
			.await
			.unwrap()
			.xpect_true();
		offline.list().await.unwrap().xpect_eq(vec![
			fwd_path!("local.txt"),
			fwd_path!("shared.txt"),
			fwd_path!("upstream.txt"),
		]);
		offline
			.get(&fwd_path!("unread.txt"))
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("connection refused");

		let answering = BlobStore::new(
			StoreFork::new(
				local,
				BlobStore::new(FailingUpstream { answers: true }),
			)
			.with_cache(cache),
		);
		answering.get(&fwd_path!("upstream.txt")).await.xpect_err();
	}

	#[beet_core::test]
	async fn rebases_both_halves() {
		let local = BlobStore::temp();
		let upstream = BlobStore::temp();
		upstream
			.insert(&fwd_path!("site/app/main.bsx"), "<Router/>")
			.await
			.unwrap();
		let fork = BlobStore::new(StoreFork::new(local, upstream));
		let (rebased, entry_name) =
			fork.rebase_at("site/app/main.bsx", "..").unwrap();
		entry_name.xpect_eq("app/main.bsx");
		rebased
			.exists(&fwd_path!("app/main.bsx"))
			.await
			.unwrap()
			.xpect_true();
		rebased
			.insert(&fwd_path!("app/fork.json"), Bytes::from_static(b"{}"))
			.await
			.unwrap();
		fork.exists(&fwd_path!("site/app/fork.json"))
			.await
			.unwrap()
			.xpect_true();
	}
}
