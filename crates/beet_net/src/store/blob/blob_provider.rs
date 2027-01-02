use crate::prelude::*;
use beet_core::prelude::*;
use bytes::Bytes;
use core::ops::Range;

/// What a store knows about an object without handing over its bytes: its
/// size and, where the backend can answer one, its MD5 hex digest. MD5 because
/// that is the etag S3 reports for a single-part object, so a local file and
/// a stored object compare by the same number and a mirror
/// ([`BlobSync`](crate::prelude::BlobSync)) skips what already matches.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub struct BlobStat {
	/// The object's size in bytes.
	pub size: u64,
	/// The MD5 hex digest, `None` where the backend cannot answer one (an S3
	/// multipart object no beet upload recorded one for, see
	/// `S3Store`).
	pub md5: Option<SmolStr>,
}

impl BlobStat {
	/// The stat of `bytes`, digested here.
	pub fn of(bytes: &[u8]) -> Self {
		Self {
			size: bytes.len() as u64,
			md5: Some(digest_ext::hex::<md5::Md5>(bytes).into()),
		}
	}

	/// The stat of what `body` holds, digested as it arrives and never held.
	///
	/// ## Errors
	/// Errors when the body does.
	pub async fn of_body(mut body: Body) -> Result<Self> {
		use md5::Digest;
		let mut hasher = md5::Md5::new();
		let mut size = 0;
		while let Some(chunk) = body.next().await? {
			hasher.update(&chunk);
			size += chunk.len() as u64;
		}
		Self {
			size,
			md5: digest_ext::to_hex(hasher.finalize().as_slice())
				.xmap(SmolStr::new)
				.xsome(),
		}
		.xok()
	}

	/// Whether an object with this stat is the same content as `other`: equal
	/// sizes and equal digests. A side that cannot answer a digest never
	/// matches, so a mirror copies rather than guesses.
	pub fn matches(&self, other: &Self) -> bool {
		self.size == other.size
			&& matches!((&self.md5, &other.md5), (Some(a), Some(b)) if a == b)
	}
}

/// One folder's immediate children, by name, see
/// [`BlobProvider::list_folder`].
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct BlobFolder {
	/// The subfolders, sorted, no trailing slash.
	pub folders: Vec<SmolStr>,
	/// The files, sorted.
	pub files: Vec<SmolStr>,
}

impl BlobFolder {
	/// Sorted and unique on both sides, the shape every provider returns.
	pub fn dedup(mut self) -> Self {
		self.folders.sort();
		self.folders.dedup();
		self.files.sort();
		self.files.dedup();
		self
	}
}

/// A blob's version token, the backend's own: an S3 or R2 ETag, or for a
/// local store the content digest it compares under its lock. Opaque, only
/// compared for equality, so a conditional write never interleaves with
/// another undetected.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Deref)]
pub struct BlobVersion(SmolStr);

impl BlobVersion {
	/// The version `token` names.
	pub fn new(token: impl Into<SmolStr>) -> Self { Self(token.into()) }

	/// The version a local store gives `bytes`: their MD5 hex digest, the
	/// same number an S3 single-part ETag is.
	pub fn of(bytes: &[u8]) -> Self {
		Self(digest_ext::hex::<md5::Md5>(bytes).into())
	}

	/// The token.
	pub fn as_str(&self) -> &str { &self.0 }

	/// The MD5 hex digest this version is, `None` for a token of another
	/// shape, ie a multipart upload's.
	pub fn md5(&self) -> Option<SmolStr> {
		(self.0.len() == 32
			&& self.0.bytes().all(|byte| byte.is_ascii_hexdigit()))
		.then(|| self.0.to_ascii_lowercase().into())
	}
}

/// What a conditional blob write ([`BlobProvider::insert_if`],
/// [`BlobProvider::remove_if`]) requires of the object there now.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub enum BlobCondition {
	/// Whatever is there, including nothing.
	#[default]
	Any,
	/// Nothing is there.
	Absent,
	/// The object there is at exactly this version.
	Matches(BlobVersion),
}

impl BlobCondition {
	/// Whether this holds of the object at `found`, `None` for no object.
	pub fn holds(&self, found: Option<&BlobVersion>) -> bool {
		match (self, found) {
			(Self::Any, _) => true,
			(Self::Absent, found) => found.is_none(),
			(Self::Matches(expected), Some(found)) => expected == found,
			(Self::Matches(_), None) => false,
		}
	}
}

/// A conditional blob write whose [`BlobCondition`] did not hold, the error a
/// caller matches to retry.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[error("blob `{path}` was not as the write required")]
pub struct BlobConflict {
	/// The object written.
	pub path: FwdPath,
}

impl BlobConflict {
	/// The conflict at `path`, as a [`BevyError`].
	pub fn error(path: &FwdPath) -> BevyError {
		Self { path: path.clone() }.into()
	}

	/// [`BlobCondition::holds`], else the conflict at `path`.
	pub fn check(
		condition: &BlobCondition,
		path: &FwdPath,
		found: Option<&BlobVersion>,
	) -> Result {
		match condition.holds(found) {
			true => Ok(()),
			false => Err(Self::error(path)),
		}
	}
}

/// A write a store has no room for, the error a caller matches to make some.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[error("`{store}` has no room left: {reason}")]
pub struct BlobStoreFull {
	/// The store, as it describes itself.
	pub store: SmolStr,
	/// Why, in the backend's own words.
	pub reason: SmolStr,
}

impl BlobStoreFull {
	/// Whether `err` is a store out of room.
	pub fn is(err: &BevyError) -> bool { err.downcast_ref::<Self>().is_some() }
}

/// Trait for store storage backends (S3, filesystem, memory, etc.).
///
/// Implementations provide the actual storage operations for [`BlobStore`].
/// Each provider stores all required state internally (store name, region,
/// connection info, etc.) so that no external context is needed. A blob store
/// holds bytes and is never a table store: rows over one are opted into, see
/// `JsonTableStore`.
pub trait BlobProvider: StoreBackend {
	/// Returns a boxed clone of this provider.
	fn box_clone(&self) -> Box<dyn BlobProvider>;

	/// Returns a new provider scoped to the given subfolder.
	fn with_subfolder(&self, path: FwdPath) -> Box<dyn BlobProvider>;

	/// The unscoped store at this store's root: the same backing with no subfolder,
	/// the one [`root_key`](Self::root_key) names. A watcher keys its events to it
	/// so they route through [`did_change`](Self::did_change) whichever scope
	/// registered the watch.
	fn base(&self) -> Box<dyn BlobProvider>;

	/// A view of this store rooted at `root` (a cleaned path relative to the
	/// store, which may climb above it with a leading `..`), plus `entry_name`
	/// re-expressed relative to that root. The seam behind
	/// [`BlobStore::rebase_at`].
	///
	/// The default is the key-prefix view every provider supports
	/// ([`with_subfolder`](Self::with_subfolder)), erroring loudly when `root` walks
	/// above the store (`..`): a store with no parent universe cannot widen,
	/// so a path climbing above it names nothing it holds. A provider whose
	/// backing *does* have a parent universe (an [`FsStore`]'s filesystem)
	/// overrides this to re-root above.
	fn rebase(
		&self,
		entry_name: &FwdPath,
		root: &SmolPath,
	) -> Result<(Box<dyn BlobProvider>, FwdPath)> {
		if root.first_segment() == Some("..") {
			bevybail!(
				"`{entry_name}` names a root above the store itself \
				(`{root}`), and a `{}` store has no parent universe, so it \
				holds nothing there",
				self.id()
			);
		}
		let root = FwdPath::new(root)?;
		let entry_name = entry_name.strip_prefix(&root).ok_or_else(|| {
			bevyhow!("`{entry_name}` is not under the root `{root}`")
		})?;
		let provider = match root.is_empty() {
			true => self.box_clone(),
			false => self.with_subfolder(root),
		};
		(provider, entry_name).xok()
	}

	/// This store re-rooted at `root`, relative to its own root, with no entry
	/// to carry: a key-prefix view for a root at or under its own, an error
	/// for one above it (`..`), since a store with no parent universe holds
	/// nothing there. A provider whose backing has one (an [`FsStore`]'s
	/// filesystem) overrides this to re-root above, as it does
	/// [`rebase`](Self::rebase).
	fn reroot(&self, root: &SmolPath) -> Result<Box<dyn BlobProvider>> {
		if root.first_segment() == Some("..") {
			bevybail!(
				"the root `{root}` is above the store itself, and a `{}` \
				 store has no parent universe, so it holds nothing there",
				self.id()
			);
		}
		let root = FwdPath::new(root)?;
		match root.is_empty() {
			true => self.box_clone(),
			false => self.with_subfolder(root),
		}
		.xok()
	}

	/// [`id`](StoreBackend::id) plus the backing-instance identity, *without* the subfolder.
	/// Two stores with the same `root_key` are the same effective store:
	/// - fs:           `"fs:{path}"`             (the base store directory)
	/// - memory:       `"memory:{name}"`         (the backing's name)
	/// - localstorage: `"localstorage:{store_name}"`
	/// - s3:           `"s3:{bucket}"`           (unwatchable)
	fn root_key(&self) -> SmolStr;

	/// This store's `subfolder` within its [`root_key`](Self::root_key), empty for
	/// the root. Used for per-event routing.
	fn subfolder(&self) -> FwdPath { FwdPath::default() }

	/// The precise directory a native watcher should observe for this store, ie an
	/// [`FsStore`]'s `effective_root` (base joined with subfolder). `None` for a store
	/// with no watchable directory (memory, S3). Drives [`WatchDir`](crate::prelude::WatchDir),
	/// so only the mounted subtree is watched, never the whole store root.
	fn watch_dir(&self) -> Option<AbsPath> { None }

	/// The store's base path, ie the directory its [`root_key`](Self::root_key) keys
	/// to, used to strip a watched path back to a base-relative [`BlobEvent`] so it
	/// routes via [`did_change`](Self::did_change). `None` for a non-fs store.
	fn base_dir(&self) -> Option<AbsPath> { None }

	/// The directory this store's own writes land in, its base joined with its
	/// subfolder, ie where a lock guarding them belongs: a replica's is its
	/// local half's, since its upstream may be a folder this process cannot
	/// write. `None` for a non-fs store.
	fn write_dir(&self) -> Option<AbsPath> { None }

	/// True if `event` concerns an object inside this store's scope: same
	/// backing, and the event's root-relative location is this scope or a child
	/// of it.
	fn did_change(&self, event: &BlobEvent) -> bool {
		self.root_key() == event.store.root_key()
			&& key_covers(&self.subfolder(), &event.root_relative_path())
	}

	/// True if `event` is exactly the object at `path` in this store: same
	/// backing, and the root-relative locations are equal (object-exact, where
	/// [`did_change`](Self::did_change) is scope-covering). The test behind
	/// [`Blob::matches_event`]; a composite store overrides it to answer for
	/// its parts.
	fn matches_object(&self, event: &BlobEvent, path: &FwdPath) -> bool {
		self.root_key() == event.store.root_key()
			&& self.subfolder().join(path) == event.root_relative_path()
	}

	/// Check if store is empty (contains no objects).
	fn store_is_empty(&self) -> SendBoxedFuture<Result<bool>> {
		let this = self.box_clone();
		Box::pin(async move { this.list().await?.is_empty().xok() })
	}

	/// Insert object into store.
	///
	/// # Example
	/// ```
	/// # use beet_core::prelude::*;
	/// # use beet_net::prelude::*;
	/// # async_ext::block_on(async {
	/// let store = BlobStore::temp();
	/// store.insert(&fwd_path!("file.txt"), "content").await?;
	/// # Ok::<_, BevyError>(())
	/// # })
	/// # .unwrap();
	/// ```
	fn insert(&self, path: &FwdPath, body: Bytes) -> SendBoxedFuture<Result>;

	/// Insert the file `source` names at `path`, for one too large to hold as
	/// [`Bytes`]: read a part at a time and seen at `path` only once it is
	/// whole and checked ([`BlobSource`]), so a transfer that fails or is
	/// dropped leaves the store as it was.
	///
	/// A store whose storage has no parts takes the file whole and says so by
	/// answering through [`WholeFiles`], which refuses one over the limit the
	/// store states. There is no default, so none buffers without saying.
	///
	/// # Example
	/// ```
	/// # use beet_core::prelude::*;
	/// # use beet_net::prelude::*;
	/// # async_ext::block_on(async {
	/// let film = fwd_path!("film.mp4");
	/// let from = BlobStore::temp();
	/// from.insert(&film, "a long film").await?;
	/// let to = BlobStore::temp();
	/// to.insert_from(&film, BlobSource::open(&from, &film).await?).await?;
	/// to.exists(&film).await?.xpect_true();
	/// # Ok::<_, BevyError>(())
	/// # })
	/// # .unwrap();
	/// ```
	fn insert_from(
		&self,
		path: &FwdPath,
		source: BlobSource,
	) -> SendBoxedFuture<Result>;

	/// Move the file `source` describes to `path`, another place than its own:
	/// seen at `path` whole or not at all, then gone from where it was.
	///
	/// The default copies it, checked as [`insert_from`](Self::insert_from)
	/// checks it, then removes it from its store. A directory renames a file
	/// already on its filesystem, whatever its size, its bytes not read.
	///
	/// # Example
	/// ```
	/// # use beet_core::prelude::*;
	/// # use beet_net::prelude::*;
	/// # async_ext::block_on(async {
	/// let film = fwd_path!("film.mp4");
	/// let staged = BlobStore::temp();
	/// staged.insert(&film, "a long film").await?;
	/// let store = BlobStore::temp();
	/// store.move_from(&film, BlobSource::open(&staged, &film).await?).await?;
	/// store.exists(&film).await?.xpect_true();
	/// staged.exists(&film).await?.xpect_false();
	/// # Ok::<_, BevyError>(())
	/// # })
	/// # .unwrap();
	/// ```
	fn move_from(
		&self,
		path: &FwdPath,
		source: BlobSource,
	) -> SendBoxedFuture<Result> {
		let this = self.box_clone();
		let path = path.clone();
		Box::pin(async move { source.move_into(&*this, &path).await })
	}

	/// Insert `body` at `path` as it arrives, for one read once and of any
	/// length, ie an upload: seen at `path` only once it has ended, so one that
	/// fails or is dropped leaves the store as it was.
	///
	/// The default writes a streamed body to a temporary file, then takes it
	/// from there ([`insert_from`](Self::insert_from)), as a store retrying
	/// or digesting an upload reads it more than once. A directory writes it
	/// in place. On wasm, which has no temporary file, a streamed body is
	/// buffered, within the body's own limit
	/// ([`Body::with_buffer_limit`]).
	///
	/// # Example
	/// ```
	/// # use beet_core::prelude::*;
	/// # use beet_net::prelude::*;
	/// # async_ext::block_on(async {
	/// let chunks = ["a long ", "film"].map(|chunk| Ok(chunk.into()));
	/// let body =
	///     Body::stream(beet_core::exports::futures_lite::stream::iter(chunks));
	/// let store = BlobStore::temp();
	/// let film = fwd_path!("film.mp4");
	/// store.insert_body(&film, body).await?;
	/// store.get(&film).await?.xpect_eq("a long film");
	/// # Ok::<_, BevyError>(())
	/// # })
	/// # .unwrap();
	/// ```
	fn insert_body(
		&self,
		path: &FwdPath,
		body: Body,
	) -> SendBoxedFuture<Result> {
		let this = self.box_clone();
		let path = path.clone();
		Box::pin(async move {
			cfg_if! {
				if #[cfg(all(feature = "fs", not(target_arch = "wasm32")))] {
					if body.as_bytes().is_none() {
						// the directory lives until the file is taken from it
						let dir = TempDir::new()?;
						let spool =
							BlobStore::new(FsStore::new(dir.path().clone()));
						let file = fwd_path!("body");
						spool.insert_body(&file, body).await?;
						let source = BlobSource::open(&spool, &file).await?;
						return this.insert_from(&path, source).await;
					}
				}
			}
			this.insert(&path, body.into_bytes().await?).await
		})
	}

	/// Insert every one of `entries` at its path, relative to this store:
	/// a folder written in one step where the backend can (the store
	/// protocol's folder `PUT`, see [`StoreBatch`]). The default inserts
	/// each in turn, a few at a time, so a failure may leave some written.
	fn insert_many(
		&self,
		entries: Vec<(FwdPath, Bytes)>,
	) -> SendBoxedFuture<Result> {
		let this = self.box_clone();
		Box::pin(async move {
			async_ext::try_join_all_bounded(
				16,
				entries.into_iter().map(|(path, body)| {
					let this = this.box_clone();
					async move { this.insert(&path, body).await }
				}),
			)
			.await?;
			Ok(())
		})
	}

	/// Remove every object beneath `path`, a missing folder removing
	/// nothing, and never the store itself, which
	/// [`store_remove`](StoreBackend::store_remove) is. The default lists
	/// the folder and removes each object.
	fn remove_folder(&self, path: &FwdPath) -> SendBoxedFuture<Result> {
		let this = self.box_clone();
		let path = path.clone();
		Box::pin(async move {
			let folder = this.with_subfolder(path.clone());
			for key in folder.list().await? {
				this.remove(&path.join(&key)).await?;
			}
			Ok(())
		})
	}

	/// List all objects in store.
	///
	/// # Example
	/// ```
	/// # use beet_core::prelude::*;
	/// # use beet_net::prelude::*;
	/// # async_ext::block_on(async {
	/// let store = BlobStore::temp();
	/// let paths = store.list().await?;
	/// # Ok::<_, BevyError>(())
	/// # })
	/// # .unwrap();
	/// ```
	fn list(&self) -> SendBoxedFuture<Result<Vec<FwdPath>>>;

	/// The immediate children of one folder (the root for an empty
	/// `path`), as names: a missing folder is empty. The default derives
	/// it from a whole [`list`](Self::list); the filesystem reads the one
	/// directory and S3 lists with a delimiter, so a caller narrowing a large
	/// store (a dated series beside a document at the source directory's root) never walks
	/// the whole tree.
	///
	/// # Example
	/// ```
	/// # use beet_core::prelude::*;
	/// # use beet_net::prelude::*;
	/// # async_ext::block_on(async {
	/// let store = BlobStore::temp();
	/// let listing = store.list_folder(&fwd_path!("2026")).await?;
	/// for month in listing.folders {
	/// 	println!("{month}");
	/// }
	/// # Ok::<_, BevyError>(())
	/// # })
	/// # .unwrap();
	/// ```
	fn list_folder(
		&self,
		path: &FwdPath,
	) -> SendBoxedFuture<Result<BlobFolder>> {
		let this = self.box_clone();
		let path = path.clone();
		Box::pin(async move {
			let mut listing = BlobFolder::default();
			for child in this.list().await? {
				let Some(rest) = child.strip_prefix(&path) else {
					continue;
				};
				match rest.as_str().split_once('/') {
					Some((folder, _)) => listing.folders.push(folder.into()),
					None if rest.as_str().is_empty() => {}
					None => listing.files.push(rest.as_str().into()),
				}
			}
			listing.dedup().xok()
		})
	}

	/// Get object from store.
	///
	/// # Example
	/// ```
	/// # use beet_core::prelude::*;
	/// # use beet_net::prelude::*;
	/// # async_ext::block_on(async {
	/// let store = BlobStore::temp();
	/// store.insert(&fwd_path!("file.txt"), "hi").await?;
	/// store.get(&fwd_path!("file.txt")).await?.xpect_eq("hi".as_bytes());
	/// # Ok::<_, BevyError>(())
	/// # })
	/// # .unwrap();
	/// ```
	fn get(&self, path: &FwdPath) -> SendBoxedFuture<Result<Bytes>>;

	/// The folder record at `path` of a repo laid out in this store with
	/// every one beneath it, each by its file name, where whatever serves the
	/// store sends them in one answer (an `HttpStore`'s mount): a reader
	/// across a network asking for each folder would pay a round trip a
	/// level. `None`, the default, where each is read by its path.
	fn get_folder_tree(
		&self,
		path: &FwdPath,
	) -> SendBoxedFuture<Result<Option<Vec<(FwdPath, Bytes)>>>> {
		let _ = path;
		Box::pin(async { Ok(None) })
	}

	/// The object's bytes, `None` where there is no object: one read, where
	/// an [`exists`](Self::exists) before a [`get`](Self::get) is two, each a
	/// round trip to a store across a network.
	///
	/// # Example
	/// ```
	/// # use beet_core::prelude::*;
	/// # use beet_net::prelude::*;
	/// # async_ext::block_on(async {
	/// let store = BlobStore::temp();
	/// let path = fwd_path!("file.txt");
	/// store.try_get(&path).await?.xpect_none();
	/// store.insert(&path, "hello").await?;
	/// store.try_get(&path).await?.unwrap().xpect_eq("hello");
	/// # Ok::<_, BevyError>(())
	/// # })
	/// # .unwrap();
	/// ```
	fn try_get(
		&self,
		path: &FwdPath,
	) -> SendBoxedFuture<Result<Option<Bytes>>> {
		let get = self.get(path);
		Box::pin(async move {
			match get.await {
				Ok(bytes) => Some(bytes).xok(),
				Err(err) if BlobStore::is_not_found(&err) => Ok(None),
				Err(err) => Err(err),
			}
		})
	}

	/// The bytes of the object at `path` within `range`, less where the object
	/// ends first and none past its end, reading no more of it than that: how
	/// a [`BlobSource`] reads an object of any size. A store whose storage
	/// has no parts reads it whole and says so by answering through
	/// [`WholeFiles`].
	///
	/// # Example
	/// ```
	/// # use beet_core::prelude::*;
	/// # use beet_net::prelude::*;
	/// # async_ext::block_on(async {
	/// let store = BlobStore::temp();
	/// store.insert(&fwd_path!("file.txt"), "hello world").await?;
	/// store
	/// 	.get_range(&fwd_path!("file.txt"), 6..100)
	/// 	.await?
	/// 	.xpect_eq("world");
	/// # Ok::<_, BevyError>(())
	/// # })
	/// # .unwrap();
	/// ```
	fn get_range(
		&self,
		path: &FwdPath,
		range: Range<u64>,
	) -> SendBoxedFuture<Result<Bytes>>;

	/// The local file `path` names, for a store on this machine's
	/// filesystem, so a copy between two of them is the filesystem's own and a
	/// program can be handed it.
	fn local_path(&self, path: &FwdPath) -> Option<AbsPath> {
		let _ = path;
		None
	}

	/// Check if object exists in store.
	///
	/// # Example
	/// ```
	/// # use beet_core::prelude::*;
	/// # use beet_net::prelude::*;
	/// # async_ext::block_on(async {
	/// let store = BlobStore::temp();
	/// let exists = store.exists(&fwd_path!("file.txt")).await?;
	/// # Ok::<_, BevyError>(())
	/// # })
	/// # .unwrap();
	/// ```
	fn exists(&self, path: &FwdPath) -> SendBoxedFuture<Result<bool>>;

	/// Remove object from store.
	///
	/// # Example
	/// ```
	/// # use beet_core::prelude::*;
	/// # use beet_net::prelude::*;
	/// # async_ext::block_on(async {
	/// let store = BlobStore::temp();
	/// store.insert(&fwd_path!("file.txt"), "hi").await?;
	/// store.remove(&fwd_path!("file.txt")).await?;
	/// store.exists(&fwd_path!("file.txt")).await?.xpect_false();
	/// # Ok::<_, BevyError>(())
	/// # })
	/// # .unwrap();
	/// ```
	fn remove(&self, path: &FwdPath) -> SendBoxedFuture<Result>;

	/// Whether [`get_versioned`](Self::get_versioned),
	/// [`insert_if`](Self::insert_if) and [`remove_if`](Self::remove_if) are
	/// answered, so a caller that cannot do without them refuses a backend as
	/// it is declared rather than on its first write. A backend overriding
	/// them overrides this.
	fn conditional_writes(&self) -> bool { false }

	/// The object with its [`BlobVersion`], `None` when it does not exist:
	/// the read a conditional write swaps on. Refused by a backend without
	/// conditional writes, which is the default.
	fn get_versioned(
		&self,
		path: &FwdPath,
	) -> SendBoxedFuture<Result<Option<(Bytes, BlobVersion)>>> {
		let refusal = self.refuse_conditional(path);
		Box::pin(async move { Err(refusal) })
	}

	/// The object's [`BlobVersion`] alone, `None` when it does not exist: what
	/// a replica records an edit as made against, and a read of a large file
	/// names as its `ETag`. The default reads the object, through
	/// [`get_versioned`](Self::get_versioned) where the backend keeps
	/// versions; one that can say without the object overrides it.
	fn version(
		&self,
		path: &FwdPath,
	) -> SendBoxedFuture<Result<Option<BlobVersion>>> {
		let this = self.box_clone();
		let path = path.clone();
		Box::pin(async move {
			if this.conditional_writes() {
				return this
					.get_versioned(&path)
					.await?
					.map(|(_, version)| version)
					.xok();
			}
			this.try_get(&path)
				.await?
				.map(|bytes| BlobVersion::of(&bytes))
				.xok()
		})
	}

	/// Insert `body` when `condition` holds of the object there now, checked
	/// and written as one step, answering the new version; a
	/// [`BlobConflict`] when it does not hold. Refused by a backend without
	/// conditional writes, which is the default.
	fn insert_if(
		&self,
		path: &FwdPath,
		body: Bytes,
		condition: BlobCondition,
	) -> SendBoxedFuture<Result<BlobVersion>> {
		let _ = (body, condition);
		let refusal = self.refuse_conditional(path);
		Box::pin(async move { Err(refusal) })
	}

	/// Remove the object when `condition` holds of it, a [`BlobConflict`]
	/// when it does not; removing a missing object under
	/// [`BlobCondition::Any`] succeeds. Refused by a backend without
	/// conditional writes, which is the default.
	fn remove_if(
		&self,
		path: &FwdPath,
		condition: BlobCondition,
	) -> SendBoxedFuture<Result> {
		let _ = condition;
		let refusal = self.refuse_conditional(path);
		Box::pin(async move { Err(refusal) })
	}

	/// The refusal of a conditional write by a backend that cannot make one.
	fn refuse_conditional(&self, path: &FwdPath) -> BevyError {
		bevyhow!(
			"`{}` cannot write `{path}` conditionally: it has no conditional \
			 writes",
			self.describe()
		)
	}

	/// The object's [`BlobStat`], `None` when it does not exist. The default
	/// reads the object and digests it; a backend that answers from metadata
	/// (S3's `HeadObject`) overrides it.
	fn stat(
		&self,
		path: &FwdPath,
	) -> SendBoxedFuture<Result<Option<BlobStat>>> {
		let bytes = self.try_get(path);
		Box::pin(
			async move { bytes.await?.map(|bytes| BlobStat::of(&bytes)).xok() },
		)
	}

	/// The object's size alone, `None` where there is no object: the cheap
	/// half of [`stat`](Self::stat), what a writer checks before trusting an
	/// object at a content address (a write cut short leaves a shorter one).
	/// The default stats; a filesystem answers from metadata.
	fn size(&self, path: &FwdPath) -> SendBoxedFuture<Result<Option<u64>>> {
		let this = self.box_clone();
		let path = path.clone();
		Box::pin(async move {
			this.stat(&path)
				.await
				.map(|stat| stat.map(|stat| stat.size))
		})
	}

	/// Every object with its [`BlobStat`], what a mirror diffs. The default
	/// lists then stats each object; S3 answers it from the listing alone.
	fn list_stats(&self) -> SendBoxedFuture<Result<Vec<(FwdPath, BlobStat)>>> {
		let this = self.box_clone();
		Box::pin(async move {
			let paths = this.list().await?;
			async_ext::try_join_all_bounded(
				16,
				paths.into_iter().map(|path| {
					let this = this.box_clone();
					async move {
						let stat =
							this.stat(&path).await?.ok_or_else(|| {
								bevyhow!(
									"object {path} vanished between list and stat"
								)
							})?;
						Ok((path, stat))
					}
				}),
			)
			.await
		})
	}

	/// The links a listing reads through that name an empty or missing
	/// directory, relative to this store: what a mirror refuses to publish as
	/// nothing. None but on a filesystem whose links are followed.
	fn empty_links(&self) -> SendBoxedFuture<Result<Vec<FwdPath>>> {
		Box::pin(async { Vec::new().xok() })
	}

	/// Get public URL of object.
	/// - fs: `file:///data/stores/my-store/key`
	/// - s3: `https://my-store.s3.us-west-2.amazonaws.com/key`
	///
	/// # Example
	/// ```
	/// # use beet_core::prelude::*;
	/// # use beet_net::prelude::*;
	/// # async_ext::block_on(async {
	/// let store = BlobStore::temp();
	/// let url = store.public_url(&fwd_path!("file.txt")).await?;
	/// # Ok::<_, BevyError>(())
	/// # })
	/// # .unwrap();
	/// ```
	fn public_url(
		&self,
		path: &FwdPath,
	) -> SendBoxedFuture<Result<Option<String>>>;
}

impl StoreBackend for Box<dyn BlobProvider> {
	fn id(&self) -> &'static str { self.as_ref().id() }

	fn describe(&self) -> String { self.as_ref().describe() }

	fn region(&self) -> Option<String> { self.as_ref().region() }

	fn is_local(&self) -> bool { self.as_ref().is_local() }

	fn store_exists(&self) -> SendBoxedFuture<Result<bool>> {
		self.as_ref().store_exists()
	}

	fn store_create(&self) -> SendBoxedFuture<Result> {
		self.as_ref().store_create()
	}

	fn store_try_create(&self) -> SendBoxedFuture<Result> {
		self.as_ref().store_try_create()
	}

	fn store_remove(&self) -> SendBoxedFuture<Result> {
		self.as_ref().store_remove()
	}
}

impl BlobProvider for Box<dyn BlobProvider> {
	fn box_clone(&self) -> Box<dyn BlobProvider> { self.as_ref().box_clone() }
	fn with_subfolder(&self, path: FwdPath) -> Box<dyn BlobProvider> {
		self.as_ref().with_subfolder(path)
	}
	fn base(&self) -> Box<dyn BlobProvider> { self.as_ref().base() }
	fn rebase(
		&self,
		entry_name: &FwdPath,
		root: &SmolPath,
	) -> Result<(Box<dyn BlobProvider>, FwdPath)> {
		self.as_ref().rebase(entry_name, root)
	}
	fn reroot(&self, root: &SmolPath) -> Result<Box<dyn BlobProvider>> {
		self.as_ref().reroot(root)
	}
	fn root_key(&self) -> SmolStr { self.as_ref().root_key() }
	fn subfolder(&self) -> FwdPath { self.as_ref().subfolder() }
	fn watch_dir(&self) -> Option<AbsPath> { self.as_ref().watch_dir() }
	fn base_dir(&self) -> Option<AbsPath> { self.as_ref().base_dir() }
	fn write_dir(&self) -> Option<AbsPath> { self.as_ref().write_dir() }
	fn did_change(&self, event: &BlobEvent) -> bool {
		self.as_ref().did_change(event)
	}
	fn matches_object(&self, event: &BlobEvent, path: &FwdPath) -> bool {
		self.as_ref().matches_object(event, path)
	}
	fn insert(&self, path: &FwdPath, body: Bytes) -> SendBoxedFuture<Result> {
		self.as_ref().insert(path, body)
	}
	fn insert_from(
		&self,
		path: &FwdPath,
		source: BlobSource,
	) -> SendBoxedFuture<Result> {
		self.as_ref().insert_from(path, source)
	}
	fn move_from(
		&self,
		path: &FwdPath,
		source: BlobSource,
	) -> SendBoxedFuture<Result> {
		self.as_ref().move_from(path, source)
	}
	fn insert_body(
		&self,
		path: &FwdPath,
		body: Body,
	) -> SendBoxedFuture<Result> {
		self.as_ref().insert_body(path, body)
	}
	fn insert_many(
		&self,
		entries: Vec<(FwdPath, Bytes)>,
	) -> SendBoxedFuture<Result> {
		self.as_ref().insert_many(entries)
	}
	fn remove_folder(&self, path: &FwdPath) -> SendBoxedFuture<Result> {
		self.as_ref().remove_folder(path)
	}
	fn list(&self) -> SendBoxedFuture<Result<Vec<FwdPath>>> {
		self.as_ref().list()
	}
	fn list_folder(
		&self,
		path: &FwdPath,
	) -> SendBoxedFuture<Result<BlobFolder>> {
		self.as_ref().list_folder(path)
	}
	fn get(&self, path: &FwdPath) -> SendBoxedFuture<Result<Bytes>> {
		self.as_ref().get(path)
	}
	fn try_get(
		&self,
		path: &FwdPath,
	) -> SendBoxedFuture<Result<Option<Bytes>>> {
		self.as_ref().try_get(path)
	}
	fn get_range(
		&self,
		path: &FwdPath,
		range: Range<u64>,
	) -> SendBoxedFuture<Result<Bytes>> {
		self.as_ref().get_range(path, range)
	}
	fn local_path(&self, path: &FwdPath) -> Option<AbsPath> {
		self.as_ref().local_path(path)
	}
	fn exists(&self, path: &FwdPath) -> SendBoxedFuture<Result<bool>> {
		self.as_ref().exists(path)
	}
	fn remove(&self, path: &FwdPath) -> SendBoxedFuture<Result> {
		self.as_ref().remove(path)
	}
	fn conditional_writes(&self) -> bool { self.as_ref().conditional_writes() }
	fn get_versioned(
		&self,
		path: &FwdPath,
	) -> SendBoxedFuture<Result<Option<(Bytes, BlobVersion)>>> {
		self.as_ref().get_versioned(path)
	}
	fn version(
		&self,
		path: &FwdPath,
	) -> SendBoxedFuture<Result<Option<BlobVersion>>> {
		self.as_ref().version(path)
	}
	fn insert_if(
		&self,
		path: &FwdPath,
		body: Bytes,
		condition: BlobCondition,
	) -> SendBoxedFuture<Result<BlobVersion>> {
		self.as_ref().insert_if(path, body, condition)
	}
	fn remove_if(
		&self,
		path: &FwdPath,
		condition: BlobCondition,
	) -> SendBoxedFuture<Result> {
		self.as_ref().remove_if(path, condition)
	}
	fn stat(
		&self,
		path: &FwdPath,
	) -> SendBoxedFuture<Result<Option<BlobStat>>> {
		self.as_ref().stat(path)
	}
	fn size(&self, path: &FwdPath) -> SendBoxedFuture<Result<Option<u64>>> {
		self.as_ref().size(path)
	}
	fn list_stats(&self) -> SendBoxedFuture<Result<Vec<(FwdPath, BlobStat)>>> {
		self.as_ref().list_stats()
	}
	fn get_folder_tree(
		&self,
		path: &FwdPath,
	) -> SendBoxedFuture<Result<Option<Vec<(FwdPath, Bytes)>>>> {
		self.as_ref().get_folder_tree(path)
	}
	fn empty_links(&self) -> SendBoxedFuture<Result<Vec<FwdPath>>> {
		self.as_ref().empty_links()
	}
	fn public_url(
		&self,
		path: &FwdPath,
	) -> SendBoxedFuture<Result<Option<String>>> {
		self.as_ref().public_url(path)
	}
}
