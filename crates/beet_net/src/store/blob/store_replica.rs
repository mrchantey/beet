//! [`StoreReplica`]: a device's editable replica of a store it does not own,
//! its edits kept local until an explicit push.

use crate::prelude::*;
use beet_core::prelude::*;
use bytes::Bytes;
use core::ops::Range;

/// A device's editable replica of an upstream store: reads are local first,
/// falling through to the upstream for a path the device has not edited,
/// writes and removals land local and shadow the upstream until they are
/// pushed or reset, and a listing is the union less what was removed.
///
/// The composition behind `--replica`: a browser replicates the site's http
/// package store into IndexedDB, a terminal pulling a remote site into an
/// `fs` directory, and a headless process on a remote package store composes the
/// same pair and never writes. It is a store composition with no surface
/// dependency, so the first edit to a published file lands in the local
/// store and every later boot reads it from there while everything unedited
/// still comes from upstream.
///
/// Its invariants, which hold whatever the two halves are:
///
/// - **Reading never edits.** Merely reading or caching an upstream value
///   never marks the device edited.
/// - **Local edits shadow upstream until pushed.** A write lands local, and a
///   removal of a path the upstream holds is kept as a tombstone, so neither
///   a read nor a newer upstream ever shows through an unpushed edit.
/// - **The edited state survives reload.** Each edit is journaled in the
///   local store itself ([`JOURNAL`](Self::JOURNAL)), with the upstream's
///   version it was made against, so [`is_edited`](Self::is_edited) answers
///   the same after a restart, and clears only when the edits are discarded
///   ([`reset`](Self::reset)) or reconciled ([`push`](Self::push)).
/// - **A reset is the device's alone.** It discards this replica's local
///   edits and restores the upstream view, writing nothing upstream and
///   touching no other device's replica.
/// - **A push is explicit and checked.** Each edit is written upstream on the
///   version it was made against, so an upstream changed meanwhile refuses
///   the whole push ([`ReplicaConflict`]) before any of it lands, and an
///   upstream the device has no credential for refuses as that upstream
///   does (a read-only mount's `405`, an anonymous PDS's refusal).
///
/// Erased on construction rather than a reflected component: its two halves
/// are already erased stores, composed by whichever driver resolved them.
///
/// A replica may carry a mark ([`with_mark`](Self::with_mark)), its edited
/// state mirrored where a browser's service worker reads it before any
/// runtime has booted: a key in IndexedDB ([`MARK_DB`](Self::MARK_DB)) set by
/// the first edit and cleared with the last, every change announced on a
/// `BroadcastChannel` named by the mark (`written` or `reset`), so the worker
/// follows the tab. Every other runtime carries the mark inert.
///
/// A replica may also keep what it read from its upstream
/// ([`with_cache`](Self::with_cache)): every upstream read lands in the cache,
/// and an upstream that cannot be reached at all (a transport failure, never
/// an answer such as a `404`) is read from it instead, so a page a browser
/// has visited serves with the network off. The cache is never read while
/// the upstream answers, so it can never shadow a newer upstream.
///
/// A change routes to the replica from three keys: its own base (what its
/// [`WatchDir`] keys the watcher's events to), the local half's and the
/// upstream's (a half spawned as its own store emits keyed to itself). Every
/// other store compares one key, so the replica answers
/// [`did_change`](BlobProvider::did_change) and
/// [`matches_object`](BlobProvider::matches_object) for all three.
#[derive(Clone)]
pub struct StoreReplica {
	/// The store edits land in and reads try first.
	local: BlobStore,
	/// The store reads fall through to, written only by a push.
	upstream: BlobStore,
	/// What the upstream last answered, read when it cannot be reached.
	cache: Option<BlobStore>,
	/// The key a browser mirrors the edited state under, see
	/// [`StoreUri::replica_mark`].
	mark: Option<SmolStr>,
}

impl StoreReplica {
	/// The IndexedDB database a browser mirrors every replica's edited state
	/// in, one key per mark in [`MARK_STORE`](Self::MARK_STORE).
	pub const MARK_DB: &'static str = "beet-replica";
	/// The object store [`MARK_DB`](Self::MARK_DB) keeps the marks in, the
	/// one every database holds ([`IndexedDbProtocol::OBJECT_STORE`]).
	#[cfg(feature = "std")]
	pub const MARK_STORE: &'static str = IndexedDbProtocol::OBJECT_STORE;
	/// The key at the local half's base the edits are journaled under, never
	/// listed: one line per edited path, `w` or `r` (written or removed), the
	/// upstream's version it was made against or `-` for none, and the path
	/// relative to that base.
	pub const JOURNAL: FwdPath = fwd_path!(".replica");

	/// `local` replicating `upstream`.
	pub fn new(local: BlobStore, upstream: BlobStore) -> Self {
		Self {
			local,
			upstream,
			cache: None,
			mark: None,
		}
	}

	/// Mirror the edited state under `mark` ([`StoreUri::replica_mark`]), in
	/// a browser.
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

	/// The local half, where edits land.
	pub fn local(&self) -> &BlobStore { &self.local }

	/// The upstream half, read through.
	pub fn upstream(&self) -> &BlobStore { &self.upstream }

	/// Whether this replica holds edits not yet pushed, on every target.
	///
	/// ## Errors
	/// Errors when the journal cannot be read.
	pub async fn is_edited(&self) -> Result<bool> {
		(!self.journal().await?.is_empty()).xok()
	}

	/// The paths this replica has edited and not pushed, relative to it, in
	/// order: what a push would write.
	///
	/// ## Errors
	/// Errors when the journal cannot be read.
	pub async fn edits(&self) -> Result<Vec<FwdPath>> {
		let scope = self.local.subfolder();
		self.journal()
			.await?
			.edits
			.into_keys()
			.filter_map(|key| key.strip_prefix(&scope))
			.collect::<Vec<_>>()
			.xok()
	}

	/// Discard every edit this replica holds, restoring the upstream view and
	/// clearing its edited state. Writes nothing upstream, and touches no
	/// other device's replica, which is another local store.
	///
	/// ## Errors
	/// Errors when a local copy or the journal cannot be removed.
	pub async fn reset(&self) -> Result {
		let journal = self.journal().await?;
		let base = self.local.base();
		for (key, edit) in &journal.edits {
			if edit.kind == ReplicaEditKind::Written && base.exists(key).await?
			{
				base.remove(key).await?;
			}
		}
		if base.exists(&Self::JOURNAL).await? {
			base.remove(&Self::JOURNAL).await?;
		}
		self.announce(false).await;
		OK
	}

	/// Write every edit upstream and clear it from the replica, answering
	/// the paths pushed. Each is checked against the upstream's version it
	/// was made against before any lands, so an upstream changed meanwhile
	/// refuses the whole push, and each lands conditionally where the
	/// upstream has conditional writes, so a write racing the push conflicts
	/// rather than being overwritten.
	///
	/// ## Errors
	/// Errors with a [`ReplicaConflict`] naming every path the upstream
	/// changed since its edit, or with the upstream's own refusal of a write,
	/// ie no credential for it.
	pub async fn push(&self) -> Result<Vec<FwdPath>> {
		let journal = self.journal().await?;
		let base = self.local.base();
		let upstream = self.upstream_base();
		// check every edit's base before writing any
		let mut conflicts = Vec::new();
		for (key, edit) in &journal.edits {
			let found = upstream.version(key).await?;
			if found != edit.base {
				conflicts.push(key.clone());
			}
		}
		if !conflicts.is_empty() {
			return Err(ReplicaConflict { paths: conflicts }.into());
		}
		let conditional = upstream.conditional_writes();
		let condition = |edit: &ReplicaEdit| match &edit.base {
			Some(version) => BlobCondition::Matches(version.clone()),
			None => BlobCondition::Absent,
		};
		let mut pushed = Vec::new();
		for (key, edit) in &journal.edits {
			match edit.kind {
				ReplicaEditKind::Written => {
					// a write whose local copy never landed has nothing to push
					let Ok(bytes) = base.get(key).await else {
						continue;
					};
					match conditional {
						true => {
							upstream
								.insert_if(key, bytes, condition(edit))
								.await?;
						}
						false => upstream.insert(key, bytes).await?,
					}
					base.remove(key).await?;
				}
				ReplicaEditKind::Removed => match conditional {
					true => upstream.remove_if(key, condition(edit)).await?,
					false => upstream.remove(key).await?,
				},
			}
			let mut rest = self.journal().await?;
			rest.edits.remove(key);
			self.write_journal(&rest).await?;
			pushed.push(key.clone());
		}
		self.announce(false).await;
		let scope = self.local.subfolder();
		pushed
			.into_iter()
			.filter_map(|key| key.strip_prefix(&scope))
			.collect::<Vec<_>>()
			.xok()
	}

	/// The upstream at the local half's base, where journal keys point.
	fn upstream_base(&self) -> BlobStore { self.upstream.base() }

	/// The journal, empty where none was written.
	async fn journal(&self) -> Result<ReplicaJournal> {
		let base = self.local.base();
		match base.exists(&Self::JOURNAL).await? {
			true => ReplicaJournal::parse(&base.get(&Self::JOURNAL).await?),
			false => ReplicaJournal::default().xok(),
		}
	}

	/// Write `journal`, removing the file once it holds no edit.
	async fn write_journal(&self, journal: &ReplicaJournal) -> Result {
		let base = self.local.base();
		match journal.is_empty() {
			true => {
				if base.exists(&Self::JOURNAL).await? {
					base.remove(&Self::JOURNAL).await?;
				}
				OK
			}
			false => base.insert(&Self::JOURNAL, journal.to_bytes()).await,
		}
	}

	/// The key `path` is journaled under, relative to the local base.
	fn key(&self, path: &FwdPath) -> FwdPath {
		self.local.subfolder().join(path)
	}

	/// The edit journaled at `path`, if any.
	async fn edit(&self, path: &FwdPath) -> Result<Option<ReplicaEdit>> {
		self.journal()
			.await?
			.edits
			.get(&self.key(path))
			.cloned()
			.xok()
	}

	/// Journal an edit of `kind` at `path`, keeping the upstream version the
	/// first edit was made against, then mark the replica edited. A write
	/// removing a path the upstream never held leaves no edit.
	async fn record(&self, path: &FwdPath, kind: ReplicaEditKind) -> Result {
		let key = self.key(path);
		let mut journal = self.journal().await?;
		let base = match journal.edits.get(&key) {
			Some(edit) => edit.base.clone(),
			// what the replica last read stands in for an unreachable upstream
			None => {
				self.read_upstream(|store| store.version(path), async |_, _| OK)
					.await?
			}
		};
		match (kind, &base) {
			// created here and removed again: nothing to push
			(ReplicaEditKind::Removed, None) => {
				journal.edits.remove(&key);
			}
			_ => {
				journal.edits.insert(key, ReplicaEdit { kind, base });
			}
		}
		self.write_journal(&journal).await?;
		self.announce(!journal.is_empty()).await;
		OK
	}

	/// In a browser, mirror the edited state into the mark and tell every
	/// other runtime of this origin reading the replica, a service worker
	/// among them.
	async fn announce(&self, edited: bool) {
		#[cfg(all(target_arch = "wasm32", feature = "std"))]
		if let Some(mark) = self.mark.clone() {
			// the browser's handles are not `Send`, and the runtime that
			// awaits them is single threaded
			send_wrapper::SendWrapper::new(async move {
				let body = edited.then_some(b"1".as_slice());
				if let Err(err) =
					IndexedDbStore::write(Self::MARK_DB, &mark, body).await
				{
					warn!(
						"replica `{mark}` could not mirror its edited state: {err}"
					);
				}
				WebChannel::announce(&mark, match edited {
					true => WebChannel::WRITTEN,
					false => WebChannel::RESET,
				});
			})
			.await;
		}
		#[cfg(not(all(target_arch = "wasm32", feature = "std")))]
		let _ = edited;
	}

	/// This replica with each store `scope` makes of its halves.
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
					debug!("replica cache `{}`: {err}", cache.describe());
				}
				Ok(value)
			}
			// the upstream answered: its answer stands
			Err(err) if err.downcast_ref::<HttpError>().is_some() => Err(err),
			Err(err) => read(cache).await.map_err(|_| err),
		}
	}

	/// Whether `path` is shadowed by a removal not yet pushed.
	async fn is_removed(&self, path: &FwdPath) -> Result<bool> {
		self.edit(path)
			.await?
			.is_some_and(|edit| edit.kind == ReplicaEditKind::Removed)
			.xok()
	}

	/// The upstream's object at `path` and the version a local copy of its
	/// bytes would have, `None` where the upstream holds none.
	async fn upstream_versioned(
		&self,
		path: &FwdPath,
	) -> Result<Option<(Bytes, BlobVersion)>> {
		self.upstream_bytes(path)
			.await?
			.map(|bytes| {
				let version = BlobVersion::of(&bytes);
				(bytes, version)
			})
			.xok()
	}

	/// The upstream's bytes at `path`, kept in the cache, `None` where the
	/// upstream holds none.
	async fn upstream_bytes(&self, path: &FwdPath) -> Result<Option<Bytes>> {
		self.read_upstream(
			|store| store.try_get(path),
			async |cache, bytes: &Option<Bytes>| match bytes {
				Some(bytes) => cache.insert(path, bytes.clone()).await,
				None => OK,
			},
		)
		.await
	}

	/// What the replica shows at `path` with its version: the local copy, a
	/// removal's nothing, else the upstream's.
	async fn shown_versioned(
		&self,
		path: &FwdPath,
	) -> Result<Option<(Bytes, BlobVersion)>> {
		if let Some(found) = self.local.get_versioned(path).await? {
			return Ok(Some(found));
		}
		if self.is_removed(path).await? {
			return Ok(None);
		}
		self.upstream_versioned(path).await
	}
}

/// A push refused because the upstream changed at these paths since the
/// replica's edits of them were made, the error a caller resolves by reading
/// the upstream again, then resetting or editing on top of it.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[error(
	"the upstream changed since these were edited here, so nothing was pushed: {}",
	paths.iter().map(|path| format!("`{path}`")).collect::<Vec<_>>().join(", ")
)]
pub struct ReplicaConflict {
	/// The conflicting paths, relative to the local base.
	pub paths: Vec<FwdPath>,
}

/// How a path was edited.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReplicaEditKind {
	Written,
	Removed,
}

/// One journaled edit.
#[derive(Debug, Clone, PartialEq, Eq)]
struct ReplicaEdit {
	kind: ReplicaEditKind,
	/// The upstream's version when the path was first edited, `None` where
	/// it held nothing.
	base: Option<BlobVersion>,
}

/// Every edit a replica holds, by its key at the local base.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct ReplicaJournal {
	edits: alloc::collections::BTreeMap<FwdPath, ReplicaEdit>,
}

impl ReplicaJournal {
	fn is_empty(&self) -> bool { self.edits.is_empty() }

	/// The journal as its lines, see [`StoreReplica::JOURNAL`].
	fn to_bytes(&self) -> Bytes {
		self.edits
			.iter()
			.map(|(key, edit)| {
				format!(
					"{} {} {key}\n",
					match edit.kind {
						ReplicaEditKind::Written => "w",
						ReplicaEditKind::Removed => "r",
					},
					edit.base.as_ref().map_or("-", |version| version.as_str())
				)
			})
			.collect::<String>()
			.xmap(Bytes::from)
	}

	fn parse(bytes: &[u8]) -> Result<Self> {
		let text = core::str::from_utf8(bytes)?;
		let mut edits = alloc::collections::BTreeMap::default();
		for line in text.lines().filter(|line| !line.is_empty()) {
			let mut parts = line.splitn(3, ' ');
			let (Some(kind), Some(base), Some(key)) =
				(parts.next(), parts.next(), parts.next())
			else {
				bevybail!(
					"a replica journal line is `<w|r> <version|-> <path>`: `{line}`"
				);
			};
			let kind = match kind {
				"w" => ReplicaEditKind::Written,
				"r" => ReplicaEditKind::Removed,
				other => bevybail!("unknown replica edit `{other}`"),
			};
			let base = (base != "-").then(|| BlobVersion::new(base));
			edits.insert(FwdPath::new(key)?, ReplicaEdit { kind, base });
		}
		Self { edits }.xok()
	}
}

impl StoreBackend for StoreReplica {
	fn id(&self) -> &'static str { "replica" }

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

impl BlobProvider for StoreReplica {
	fn box_clone(&self) -> Box<dyn BlobProvider> { Box::new(self.clone()) }

	/// Both halves scope together, so keys keep corresponding.
	fn with_subfolder(&self, path: FwdPath) -> Box<dyn BlobProvider> {
		Box::new(self.scoped(|store| store.with_subfolder(path.clone())))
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
				"replica `{}` and its upstream `{}` disagree on the entry after \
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

	/// Every half re-roots through its own rules, the cache as the upstream.
	fn reroot(&self, root: &SmolPath) -> Result<Box<dyn BlobProvider>> {
		let reroot = |store: &BlobStore| store.reroot_at(root.as_str());
		(Box::new(Self {
			local: reroot(&self.local)?,
			upstream: reroot(&self.upstream)?,
			cache: self.cache.as_ref().map(reroot).transpose()?,
			mark: self.mark.clone(),
		}) as Box<dyn BlobProvider>)
			.xok()
	}

	fn root_key(&self) -> SmolStr {
		format!(
			"replica:{}+{}",
			self.local.root_key(),
			self.upstream.root_key()
		)
		.into()
	}

	fn subfolder(&self) -> FwdPath { self.local.subfolder() }

	/// The upstream's watch dir, else the local's: edits to either are edits
	/// to what this store reads.
	fn watch_dir(&self) -> Option<AbsPath> {
		self.upstream.watch_dir().or_else(|| self.local.watch_dir())
	}

	fn base_dir(&self) -> Option<AbsPath> {
		self.upstream.base_dir().or_else(|| self.local.base_dir())
	}

	fn write_dir(&self) -> Option<AbsPath> { self.local.write_dir() }

	/// A change keyed to this replica, or to either half, is a change to it.
	fn did_change(&self, event: &BlobEvent) -> bool {
		(self.root_key() == event.store.root_key()
			&& key_covers(&self.subfolder(), &event.root_relative_path()))
			|| self.local.did_change(event)
			|| self.upstream.did_change(event)
	}

	/// The object at `path`, keyed to this replica or to either half.
	fn matches_object(&self, event: &BlobEvent, path: &FwdPath) -> bool {
		(self.root_key() == event.store.root_key()
			&& self.subfolder().join(path) == event.root_relative_path())
			|| self.local.matches_object(event, path)
			|| self.upstream.matches_object(event, path)
	}

	fn insert(&self, path: &FwdPath, body: Bytes) -> SendBoxedFuture<Result> {
		let replica = self.clone();
		let path = path.clone();
		Box::pin(async move {
			replica.record(&path, ReplicaEditKind::Written).await?;
			replica.local.insert(&path, body).await
		})
	}

	/// The union less what was removed, each key once, in order, never the
	/// journal: an unreachable upstream lists what its cache holds.
	fn list(&self) -> SendBoxedFuture<Result<Vec<FwdPath>>> {
		let replica = self.clone();
		Box::pin(async move {
			let journal = replica.journal().await?;
			let scope = replica.local.subfolder();
			let removed = journal
				.edits
				.iter()
				.filter(|(_, edit)| edit.kind == ReplicaEditKind::Removed)
				.filter_map(|(key, _)| key.strip_prefix(&scope))
				.collect::<Vec<_>>();
			let mut keys = replica.local.list().await?;
			let upstream = replica
				.read_upstream(|store| store.list(), async |_, _| OK)
				.await?;
			for key in upstream {
				if !keys.contains(&key) && !removed.contains(&key) {
					keys.push(key);
				}
			}
			let journal_key = StoreReplica::JOURNAL.strip_prefix(&scope);
			keys.retain(|key| Some(key) != journal_key.as_ref());
			keys.sort();
			keys.xok()
		})
	}

	/// The upstream's own answer, since a record is named by its cid and so
	/// is the same bytes in either half, kept in the cache record by record. A
	/// root written here and not yet pushed is read a record at a time.
	fn get_folder_tree(
		&self,
		path: &FwdPath,
	) -> SendBoxedFuture<Result<Option<Vec<(FwdPath, Bytes)>>>> {
		let replica = self.clone();
		let path = path.clone();
		Box::pin(async move {
			if replica.local.exists(&path).await? {
				return Ok(None);
			}
			replica
				.read_upstream(
					|store| store.get_folder_tree(&path),
					async |cache, records: &Option<Vec<(FwdPath, Bytes)>>| {
						let folder = path
							.split_last()
							.map(|(folder, _)| folder)
							.unwrap_or_default();
						cache
							.insert_many(
								records
									.iter()
									.flatten()
									.map(|(name, bytes)| {
										(folder.join(name), bytes.clone())
									})
									.collect::<Vec<_>>(),
							)
							.await
					},
				)
				.await
		})
	}

	fn get(&self, path: &FwdPath) -> SendBoxedFuture<Result<Bytes>> {
		let replica = self.clone();
		let path = path.clone();
		Box::pin(async move {
			if replica.local.exists(&path).await? {
				return replica.local.get(&path).await;
			}
			if replica.is_removed(&path).await? {
				return Err(BlobStore::not_found(&path));
			}
			replica
				.read_upstream(
					|store| store.get(&path),
					async |cache, bytes: &Bytes| {
						cache.insert(&path, bytes.clone()).await
					},
				)
				.await
		})
	}

	fn try_get(
		&self,
		path: &FwdPath,
	) -> SendBoxedFuture<Result<Option<Bytes>>> {
		let replica = self.clone();
		let path = path.clone();
		Box::pin(async move {
			if let Some(bytes) = replica.local.try_get(&path).await? {
				return Some(bytes).xok();
			}
			if replica.is_removed(&path).await? {
				return Ok(None);
			}
			replica.upstream_bytes(&path).await
		})
	}

	/// Edited as [`insert`](Self::insert) is, the file landing in the local
	/// half as that store takes one.
	fn insert_from(
		&self,
		path: &FwdPath,
		source: BlobSource,
	) -> SendBoxedFuture<Result> {
		let replica = self.clone();
		let path = path.clone();
		Box::pin(async move {
			replica.record(&path, ReplicaEditKind::Written).await?;
			replica.local.insert_from(&path, source).await
		})
	}

	fn insert_body(
		&self,
		path: &FwdPath,
		body: Body,
	) -> SendBoxedFuture<Result> {
		let replica = self.clone();
		let path = path.clone();
		Box::pin(async move {
			replica.record(&path, ReplicaEditKind::Written).await?;
			replica.local.insert_body(&path, body).await
		})
	}

	/// Read where [`get`](Self::get) reads it. A part is never kept in the
	/// cache, which holds whole objects, so an unreachable upstream answers a
	/// range only of what was once read whole.
	fn get_range(
		&self,
		path: &FwdPath,
		range: Range<u64>,
	) -> SendBoxedFuture<Result<Bytes>> {
		let replica = self.clone();
		let path = path.clone();
		Box::pin(async move {
			if replica.local.exists(&path).await? {
				return replica.local.get_range(&path, range).await;
			}
			if replica.is_removed(&path).await? {
				return Err(BlobStore::not_found(&path));
			}
			replica
				.read_upstream(
					|store| store.get_range(&path, range.clone()),
					async |_, _| OK,
				)
				.await
		})
	}

	fn exists(&self, path: &FwdPath) -> SendBoxedFuture<Result<bool>> {
		let replica = self.clone();
		let path = path.clone();
		Box::pin(async move {
			if replica.local.exists(&path).await? {
				return Ok(true);
			}
			if replica.is_removed(&path).await? {
				return Ok(false);
			}
			replica
				.read_upstream(|store| store.exists(&path), async |_, _| OK)
				.await
		})
	}

	/// As whichever half holds it says, the upstream asked for no bytes.
	fn stat(
		&self,
		path: &FwdPath,
	) -> SendBoxedFuture<Result<Option<BlobStat>>> {
		let replica = self.clone();
		let path = path.clone();
		Box::pin(async move {
			if let Some(stat) = replica.local.stat(&path).await? {
				return Some(stat).xok();
			}
			if replica.is_removed(&path).await? {
				return Ok(None);
			}
			replica
				.read_upstream(|store| store.stat(&path), async |_, _| OK)
				.await
		})
	}

	/// As [`stat`](Self::stat) is answered.
	fn size(&self, path: &FwdPath) -> SendBoxedFuture<Result<Option<u64>>> {
		let replica = self.clone();
		let path = path.clone();
		Box::pin(async move {
			if let Some(size) = replica.local.size(&path).await? {
				return Some(size).xok();
			}
			if replica.is_removed(&path).await? {
				return Ok(None);
			}
			replica
				.read_upstream(|store| store.size(&path), async |_, _| OK)
				.await
		})
	}

	/// The local copy removed, and a path the upstream holds kept removed
	/// until a push or a reset.
	fn remove(&self, path: &FwdPath) -> SendBoxedFuture<Result> {
		let replica = self.clone();
		let path = path.clone();
		Box::pin(async move {
			if !replica.exists(&path).await? {
				return Err(BlobStore::not_found(&path));
			}
			replica.record(&path, ReplicaEditKind::Removed).await?;
			if replica.local.exists(&path).await? {
				replica.local.remove(&path).await?;
			}
			OK
		})
	}

	/// Conditional writes land local, so a replica has them where its local
	/// half does.
	fn conditional_writes(&self) -> bool { self.local.conditional_writes() }

	/// What the replica shows with its version: the local copy's own, else
	/// the upstream's object at the version a local copy of its bytes would
	/// have ([`BlobVersion::of`]), so a swap on what the replica read is
	/// checked against what it shows.
	fn get_versioned(
		&self,
		path: &FwdPath,
	) -> SendBoxedFuture<Result<Option<(Bytes, BlobVersion)>>> {
		let replica = self.clone();
		let path = path.clone();
		Box::pin(async move { replica.shown_versioned(&path).await })
	}

	/// `condition` checked against what the replica shows, then the write
	/// lands local: on the local copy's version where there is one, else as a
	/// create, so a concurrent local write still conflicts.
	fn insert_if(
		&self,
		path: &FwdPath,
		body: Bytes,
		condition: BlobCondition,
	) -> SendBoxedFuture<Result<BlobVersion>> {
		let replica = self.clone();
		let path = path.clone();
		Box::pin(async move {
			if replica.local.exists(&path).await? {
				let version =
					replica.local.insert_if(&path, body, condition).await?;
				replica.record(&path, ReplicaEditKind::Written).await?;
				return version.xok();
			}
			let found = replica.shown_versioned(&path).await?;
			BlobConflict::check(
				&condition,
				&path,
				found.as_ref().map(|(_, version)| version),
			)?;
			replica.record(&path, ReplicaEditKind::Written).await?;
			replica
				.local
				.insert_if(&path, body, BlobCondition::Absent)
				.await
		})
	}

	/// What the replica shows removed when `condition` holds of it.
	fn remove_if(
		&self,
		path: &FwdPath,
		condition: BlobCondition,
	) -> SendBoxedFuture<Result> {
		let replica = self.clone();
		let path = path.clone();
		Box::pin(async move {
			let found = replica.shown_versioned(&path).await?;
			BlobConflict::check(
				&condition,
				&path,
				found.as_ref().map(|(_, version)| version),
			)?;
			let Some(_) = found else {
				return OK;
			};
			replica.record(&path, ReplicaEditKind::Removed).await?;
			if replica.local.exists(&path).await? {
				replica.local.remove(&path).await?;
			}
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
	use core::ops::Range;

	/// A replica of a seeded upstream, `shared.txt` and `upstream.txt`, with
	/// `shared.txt` edited and `local.txt` written through the replica.
	async fn replica() -> (BlobStore, StoreReplica, BlobStore, BlobStore) {
		let local = BlobStore::temp();
		let upstream = BlobStore::temp();
		for (path, body) in
			[("shared.txt", "published"), ("upstream.txt", "upstream")]
		{
			upstream
				.insert(&FwdPath::new(path).unwrap(), body)
				.await
				.unwrap();
		}
		let replica = StoreReplica::new(local.clone(), upstream.clone());
		let store = BlobStore::new(replica.clone());
		store
			.insert(&fwd_path!("shared.txt"), "edited")
			.await
			.unwrap();
		store
			.insert(&fwd_path!("local.txt"), "local")
			.await
			.unwrap();
		(store, replica, local, upstream)
	}

	/// `path`'s bytes in `store` as text.
	async fn read(store: &BlobStore, path: &str) -> Result<String> {
		store
			.get(&FwdPath::new(path).unwrap())
			.await
			.map(|bytes| String::from_utf8_lossy(&bytes).to_string())
	}

	/// A read is local first: an edited key reads the local copy, a key only
	/// the upstream holds falls through, a key neither holds is a miss.
	#[beet_core::test]
	async fn reads_local_first() {
		let (store, ..) = replica().await;
		read(&store, "shared.txt").await.unwrap().xpect_eq("edited");
		read(&store, "upstream.txt")
			.await
			.unwrap()
			.xpect_eq("upstream");
		read(&store, "local.txt").await.unwrap().xpect_eq("local");
		read(&store, "missing.txt").await.xpect_err();
		store
			.exists(&fwd_path!("missing.txt"))
			.await
			.unwrap()
			.xpect_false();
	}

	/// Reading and caching an upstream document marks nothing edited.
	#[beet_core::test]
	async fn reading_marks_nothing() {
		let local = BlobStore::temp();
		let upstream = BlobStore::temp();
		upstream.insert(&fwd_path!("a.md"), "# a").await.unwrap();
		let replica = StoreReplica::new(local.clone(), upstream)
			.with_cache(BlobStore::temp());
		let store = BlobStore::new(replica.clone());
		read(&store, "a.md").await.unwrap().xpect_eq("# a");
		store.list().await.unwrap();
		replica.is_edited().await.unwrap().xpect_false();
		local.list().await.unwrap().xpect_empty();
	}

	/// A write and a removal mark the replica edited, and the mark is read
	/// from the local store, so a fresh replica over it after a reload
	/// answers the same; a removal of an upstream path shadows it.
	#[beet_core::test]
	async fn edits_survive_a_reload() {
		let (store, replica, local, upstream) = replica().await;
		store.remove(&fwd_path!("upstream.txt")).await.unwrap();
		replica.is_edited().await.unwrap().xpect_true();
		// a reload: a new replica over the same two stores
		let reloaded = StoreReplica::new(local, upstream.clone());
		reloaded.is_edited().await.unwrap().xpect_true();
		reloaded.edits().await.unwrap().xpect_eq(vec![
			fwd_path!("local.txt"),
			fwd_path!("shared.txt"),
			fwd_path!("upstream.txt"),
		]);
		let reloaded = BlobStore::new(reloaded);
		read(&reloaded, "upstream.txt").await.xpect_err();
		reloaded
			.list()
			.await
			.unwrap()
			.xpect_eq(vec![fwd_path!("local.txt"), fwd_path!("shared.txt")]);
		// the upstream itself is untouched
		upstream
			.exists(&fwd_path!("upstream.txt"))
			.await
			.unwrap()
			.xpect_true();
	}

	/// An upstream change never overwrites an unpushed edit: the replica
	/// keeps showing its own copy, and its removal.
	#[beet_core::test]
	async fn an_upstream_change_never_overwrites_an_edit() {
		let (store, _, _, upstream) = replica().await;
		store.remove(&fwd_path!("upstream.txt")).await.unwrap();
		upstream
			.insert(&fwd_path!("shared.txt"), "republished")
			.await
			.unwrap();
		upstream
			.insert(&fwd_path!("upstream.txt"), "changed")
			.await
			.unwrap();
		read(&store, "shared.txt").await.unwrap().xpect_eq("edited");
		read(&store, "upstream.txt").await.xpect_err();
	}

	/// A reset restores the upstream view and clears the mark, writing
	/// nothing upstream and leaving another device's replica as it was.
	#[beet_core::test]
	async fn a_reset_is_this_devices_alone() {
		let (store, replica, _, upstream) = replica().await;
		store.remove(&fwd_path!("upstream.txt")).await.unwrap();
		let other_local = BlobStore::temp();
		let other = BlobStore::new(StoreReplica::new(
			other_local.clone(),
			upstream.clone(),
		));
		other
			.insert(&fwd_path!("theirs.txt"), "theirs")
			.await
			.unwrap();
		let before = upstream.get_all().await.unwrap();

		replica.reset().await.unwrap();
		replica.is_edited().await.unwrap().xpect_false();
		read(&store, "shared.txt")
			.await
			.unwrap()
			.xpect_eq("published");
		read(&store, "upstream.txt")
			.await
			.unwrap()
			.xpect_eq("upstream");
		read(&store, "local.txt").await.xpect_err();
		upstream.get_all().await.unwrap().xpect_eq(before);
		read(&other, "theirs.txt").await.unwrap().xpect_eq("theirs");
	}

	/// A push writes each edit upstream and clears the mark; an upstream
	/// changed since an edit refuses the whole push, writing none of it.
	#[beet_core::test]
	async fn a_push_lands_unless_the_upstream_moved() {
		let (store, replica, _, upstream) = replica().await;
		store.remove(&fwd_path!("upstream.txt")).await.unwrap();
		upstream
			.insert(&fwd_path!("shared.txt"), "republished")
			.await
			.unwrap();
		replica
			.push()
			.await
			.unwrap_err()
			.downcast_ref::<ReplicaConflict>()
			.unwrap()
			.paths
			.clone()
			.xpect_eq(vec![fwd_path!("shared.txt")]);
		read(&upstream, "local.txt").await.xpect_err();
		replica.is_edited().await.unwrap().xpect_true();
		// read again, edit on top, and push
		replica.reset().await.unwrap();
		store
			.insert(&fwd_path!("shared.txt"), "edited")
			.await
			.unwrap();
		store.remove(&fwd_path!("upstream.txt")).await.unwrap();
		replica
			.push()
			.await
			.unwrap()
			.xpect_eq(vec![fwd_path!("shared.txt"), fwd_path!("upstream.txt")]);
		read(&upstream, "shared.txt")
			.await
			.unwrap()
			.xpect_eq("edited");
		read(&upstream, "upstream.txt").await.xpect_err();
		replica.is_edited().await.unwrap().xpect_false();
	}

	/// A push to an upstream that refuses writes, as a read-only mount or an
	/// anonymous PDS does, is refused and keeps every edit.
	#[beet_core::test]
	async fn a_push_without_a_credential_is_refused() {
		let upstream = BlobStore::temp();
		upstream.insert(&fwd_path!("a.md"), "# a").await.unwrap();
		let replica = StoreReplica::new(
			BlobStore::temp(),
			BlobStore::new(ReadOnlyUpstream(upstream.clone())),
		);
		let store = BlobStore::new(replica.clone());
		store.insert(&fwd_path!("a.md"), "# edited").await.unwrap();
		replica
			.push()
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("no credential");
		replica.is_edited().await.unwrap().xpect_true();
		read(&upstream, "a.md").await.unwrap().xpect_eq("# a");
	}

	/// An upstream answering every read and refusing every write.
	#[derive(Clone)]
	struct ReadOnlyUpstream(BlobStore);

	impl ReadOnlyUpstream {
		fn refuse<T: 'static + Send>(&self) -> SendBoxedFuture<Result<T>> {
			Box::pin(async { Err(bevyhow!("no credential for this upstream")) })
		}
	}

	impl StoreBackend for ReadOnlyUpstream {
		fn id(&self) -> &'static str { "read-only" }
		fn describe(&self) -> String { "read-only".into() }
		fn region(&self) -> Option<String> { None }
		fn store_exists(&self) -> SendBoxedFuture<Result<bool>> {
			self.0.store_exists()
		}
		fn store_create(&self) -> SendBoxedFuture<Result> { self.refuse() }
		fn store_remove(&self) -> SendBoxedFuture<Result> { self.refuse() }
	}

	impl BlobProvider for ReadOnlyUpstream {
		fn box_clone(&self) -> Box<dyn BlobProvider> { Box::new(self.clone()) }
		fn with_subfolder(&self, path: FwdPath) -> Box<dyn BlobProvider> {
			Box::new(Self(self.0.with_subfolder(path)))
		}
		fn base(&self) -> Box<dyn BlobProvider> {
			Box::new(Self(self.0.base()))
		}
		fn root_key(&self) -> SmolStr { self.0.root_key() }
		fn subfolder(&self) -> FwdPath { self.0.subfolder() }
		fn insert(
			&self,
			_path: &FwdPath,
			_body: Bytes,
		) -> SendBoxedFuture<Result> {
			self.refuse()
		}
		fn list(&self) -> SendBoxedFuture<Result<Vec<FwdPath>>> {
			self.0.list()
		}
		fn get(&self, path: &FwdPath) -> SendBoxedFuture<Result<Bytes>> {
			self.0.get(path)
		}
		fn insert_from(
			&self,
			_path: &FwdPath,
			_source: BlobSource,
		) -> SendBoxedFuture<Result> {
			self.refuse()
		}
		fn get_range(
			&self,
			path: &FwdPath,
			range: Range<u64>,
		) -> SendBoxedFuture<Result<Bytes>> {
			self.0.get_range(path, range)
		}
		fn exists(&self, path: &FwdPath) -> SendBoxedFuture<Result<bool>> {
			self.0.exists(path)
		}
		fn remove(&self, _path: &FwdPath) -> SendBoxedFuture<Result> {
			self.refuse()
		}
		fn public_url(
			&self,
			_path: &FwdPath,
		) -> SendBoxedFuture<Result<Option<String>>> {
			Box::pin(async { Ok(None) })
		}
	}

	/// A conditional write is checked against what the replica shows: an
	/// upstream-only key swaps on its bytes' version and lands local, a create
	/// over it conflicts, and a stale version conflicts.
	#[beet_core::test]
	async fn writes_conditionally_over_what_it_shows() {
		let (store, _, local, upstream) = replica().await;
		store.conditional_writes().xpect_true();
		let path = fwd_path!("upstream.txt");
		let (_, version) = store.get_versioned(&path).await.unwrap().unwrap();
		version.clone().xpect_eq(BlobVersion::of(b"upstream"));
		store
			.insert_if(&path, Bytes::from_static(b"one"), BlobCondition::Absent)
			.await
			.unwrap_err()
			.downcast_ref::<BlobConflict>()
			.xpect_some();
		let written = store
			.insert_if(
				&path,
				Bytes::from_static(b"one"),
				BlobCondition::Matches(version.clone()),
			)
			.await
			.unwrap();
		read(&local, "upstream.txt").await.unwrap().xpect_eq("one");
		read(&upstream, "upstream.txt")
			.await
			.unwrap()
			.xpect_eq("upstream");
		store
			.insert_if(
				&path,
				Bytes::from_static(b"two"),
				BlobCondition::Matches(version),
			)
			.await
			.unwrap_err()
			.downcast_ref::<BlobConflict>()
			.xpect_some();
		store
			.remove_if(&path, BlobCondition::Matches(written))
			.await
			.unwrap();
		read(&store, "upstream.txt").await.xpect_err();
	}

	/// A listing is the union, each key once, and a subfolder scopes both
	/// halves and the journal's keys alike.
	#[beet_core::test]
	async fn lists_the_union() {
		let (store, replica, ..) = replica().await;
		store.list().await.unwrap().xpect_eq(vec![
			fwd_path!("local.txt"),
			fwd_path!("shared.txt"),
			fwd_path!("upstream.txt"),
		]);
		let scoped = store.with_subfolder(fwd_path!("docs"));
		scoped
			.insert(&fwd_path!("a.md"), Bytes::from_static(b"a"))
			.await
			.unwrap();
		store
			.exists(&fwd_path!("docs/a.md"))
			.await
			.unwrap()
			.xpect_true();
		scoped
			.list()
			.await
			.unwrap()
			.xpect_eq(vec![fwd_path!("a.md")]);
		replica
			.edits()
			.await
			.unwrap()
			.contains(&fwd_path!("docs/a.md"))
			.xpect_true();
	}

	/// An event keyed to either half or to the replica's own base (what its
	/// watcher keys to) is a change to a scoped replica and to its blob, so a
	/// replica-backed package store reloads and its documents re-read; a
	/// sibling object or an unrelated store is neither.
	#[beet_core::test]
	fn routes_events_from_either_half_and_its_base() {
		let (local, upstream) = (BlobStore::temp(), BlobStore::temp());
		let replica =
			BlobStore::new(StoreReplica::new(local.clone(), upstream.clone()));
		let scoped = replica.with_subfolder(fwd_path!("docs"));
		let blob = scoped.blob(fwd_path!("a.md"));
		let event = |store: &BlobStore, path: &str| {
			BlobEvent::new(
				store.clone(),
				FwdPath::new(path).unwrap(),
				BlobEventKind::Changed,
			)
		};
		for source in [&local, &upstream, &replica.base()] {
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
		fn with_subfolder(&self, _path: FwdPath) -> Box<dyn BlobProvider> {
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
		fn insert_from(
			&self,
			_path: &FwdPath,
			_source: BlobSource,
		) -> SendBoxedFuture<Result> {
			self.fail()
		}
		fn get_range(
			&self,
			_path: &FwdPath,
			_range: Range<u64>,
		) -> SendBoxedFuture<Result<Bytes>> {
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

	/// What a replica read from its upstream serves once the upstream cannot
	/// be reached, a listing included, while an upstream that answers is
	/// never shadowed by it, a key never read fails with the upstream's
	/// error, and an edit made offline still lands.
	#[beet_core::test]
	async fn an_unreachable_upstream_reads_the_cache() {
		let (_, _, local, upstream) = replica().await;
		let cache = BlobStore::temp();
		let online = StoreReplica::new(local.clone(), upstream)
			.with_cache(cache.clone());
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
			.contains(&fwd_path!("upstream.txt"))
			.xpect_true();

		let offline = BlobStore::new(
			StoreReplica::new(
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
		offline
			.get(&fwd_path!("unread.txt"))
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("connection refused");

		let answering = BlobStore::new(
			StoreReplica::new(
				local,
				BlobStore::new(FailingUpstream { answers: true }),
			)
			.with_cache(cache),
		);
		answering.get(&fwd_path!("upstream.txt")).await.xpect_err();
		// an edit made offline lands, made against what was last read
		offline
			.insert(&fwd_path!("upstream.txt"), "edited offline")
			.await
			.unwrap();
		offline
			.insert(&fwd_path!("created.txt"), "made offline")
			.await
			.unwrap();
		offline
			.get(&fwd_path!("created.txt"))
			.await
			.unwrap()
			.xpect_eq(Bytes::from_static(b"made offline"));
	}

	/// The upstream is asked once for each read, whichever read it is, and
	/// never for a file's bytes to say its size.
	///
	/// REGRESSION: a replica's `size` and `stat` were the provider's default,
	/// an existence check and a whole read, so a tab booting a package asked
	/// its server three times for each blob.
	#[beet_core::test]
	async fn asks_the_upstream_once() {
		let upstream = BlobStore::temp();
		let path = fwd_path!("upstream.txt");
		upstream.insert(&path, "upstream").await.unwrap();
		let counting = CountingBlobStore::new(upstream);
		let cache = BlobStore::temp();
		let replica = BlobStore::new(
			StoreReplica::new(
				BlobStore::temp(),
				BlobStore::new(counting.clone()),
			)
			.with_cache(cache.clone()),
		);
		replica.size(&path).await.unwrap().xpect_eq(Some(8));
		counting.calls(BlobOp::Size).xpect_eq(1);
		counting.total_calls().xpect_eq(1);
		replica
			.stat(&path)
			.await
			.unwrap()
			.xpect_eq(Some(BlobStat::of(b"upstream")));
		counting.calls(BlobOp::Stat).xpect_eq(1);
		counting.total_calls().xpect_eq(2);
		replica
			.try_get(&path)
			.await
			.unwrap()
			.xpect_eq(Some(Bytes::from_static(b"upstream")));
		counting.total_calls().xpect_eq(3);
		// kept for when the upstream cannot be reached
		cache.exists(&path).await.unwrap().xpect_true();
		replica.get_versioned(&path).await.unwrap().xpect_some();
		counting.total_calls().xpect_eq(4);
		let missing = fwd_path!("missing.txt");
		replica.try_get(&missing).await.unwrap().xpect_none();
		counting.total_calls().xpect_eq(5);

		// a local copy, and a removal, each shadow the upstream
		replica.insert(&path, "edited here").await.unwrap();
		let asked = counting.total_calls();
		replica.size(&path).await.unwrap().xpect_eq(Some(11));
		replica
			.stat(&path)
			.await
			.unwrap()
			.xpect_eq(Some(BlobStat::of(b"edited here")));
		replica.remove(&path).await.unwrap();
		replica.size(&path).await.unwrap().xpect_none();
		replica.stat(&path).await.unwrap().xpect_none();
		replica.try_get(&path).await.unwrap().xpect_none();
		counting.total_calls().xpect_eq(asked);
	}

	/// Both halves rebase together, so a key keeps naming the same file on
	/// each side.
	#[beet_core::test]
	async fn rebases_both_halves() {
		let local = BlobStore::temp();
		let upstream = BlobStore::temp();
		upstream
			.insert(&fwd_path!("site/app/main.bsx"), "<Router/>")
			.await
			.unwrap();
		let replica = BlobStore::new(StoreReplica::new(local, upstream));
		let (rebased, entry_name) =
			replica.rebase_at("site/app/main.bsx", "..").unwrap();
		entry_name.xpect_eq("app/main.bsx");
		rebased
			.exists(&fwd_path!("app/main.bsx"))
			.await
			.unwrap()
			.xpect_true();
		rebased
			.insert(&fwd_path!("app/edit.json"), Bytes::from_static(b"{}"))
			.await
			.unwrap();
		replica
			.exists(&fwd_path!("site/app/edit.json"))
			.await
			.unwrap()
			.xpect_true();
	}
}
