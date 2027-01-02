use crate::prelude::*;
use beet_core::prelude::*;
use bytes::Bytes;
use core::ops::Range;

/// Filesystem-backed store for local storage.
///
/// Stores objects as files on the local filesystem, with the configured
/// path representing the full store directory.
///
/// ## Conditional writes
/// A conditional write holds against every other writer of the directory, in
/// this process and any other: two processes rewriting one file never erase
/// each other's changes. Between processes it is an advisory lock on the
/// directory, which the kernel releases however a process ends, so it holds
/// against other conditional writes alone, as an unconditional one takes no
/// lock. It is in process alone where a directory cannot be opened to lock
/// (Windows, wasm), and may be on a network filesystem.
///
/// ## Default
/// The default store is relative to the workspace root.
///
/// ## Large files
/// Held a part at a time. In wasm the runner's file system has no append, so
/// there a file is written whole, up to 256 MiB, and a longer one refused by
/// name.
#[derive(Debug, Clone, Component, Reflect, Get)]
#[reflect(Component, Default)]
#[component(on_insert = BlobStore::on_insert::<Self>)]
pub struct FsStore {
	/// The full path to the store directory. Coerces from a workspace-relative
	/// string attribute in markup, ie `<FsStore path="assets"/>`.
	path: AbsPath,
	/// Optional subfolder from which all paths are resolved.
	subfolder: Option<FwdPath>,
	/// Whether a listing reads through symbolic links, materializing a linked
	/// directory's files as the store's own. On by default, as a path read
	/// is; off, a link is invisible to [`list`](BlobProvider::list).
	follow_symlinks: bool,
}

impl Default for FsStore {
	fn default() -> Self {
		Self {
			path: WsPath::default().into(),
			subfolder: None,
			follow_symlinks: true,
		}
	}
}

impl FsStore {
	/// The key of `path` in the store rooted at `root`, refusing a path
	/// outside it, ie a followed link's own location.
	fn key_of(root: &AbsPath, path: &AbsPath) -> Result<FwdPath> {
		path.strip_prefix(root).ok_or_else(|| {
			bevyhow!("`{path}` is listed outside the store root `{root}`")
		})
	}

	/// Create a new filesystem store with the given store path.
	pub fn new(path: impl Into<AbsPath>) -> Self {
		Self {
			path: path.into(),
			..default()
		}
	}

	/// List through symbolic links or skip them, see
	/// [`FsStore::follow_symlinks`].
	pub fn with_follow_symlinks(mut self, follow_symlinks: bool) -> Self {
		self.follow_symlinks = follow_symlinks;
		self
	}
	/// Set the subfolder from which all paths are resolved.
	pub fn with_subfolder(mut self, subfolder: impl Into<FwdPath>) -> Self {
		self.subfolder = Some(subfolder.into());
		self
	}
	/// Resolve the effective root directory, including subfolder if set.
	pub fn effective_root(&self) -> AbsPath {
		match &self.subfolder {
			Some(sub) => self.path.join(sub),
			None => self.path.clone(),
		}
	}
	/// Resolve the full path for an object key.
	fn resolve_path(&self, route: &FwdPath) -> AbsPath {
		self.effective_root().join(route)
	}

	/// The runner's fs has neither an append nor a rename, so there a file is
	/// taken whole, up to 256 MiB.
	#[cfg(target_arch = "wasm32")]
	const FILES: WholeFiles = WholeFiles::up_to(256 * 1024 * 1024);

	/// `source` landing at `path` beside whatever is there, then in its place
	/// once it is whole and checked. Every step is a blocking call of its own
	/// handing the file on, so a transfer dropped between or during them
	/// takes the unfinished file with it.
	#[cfg(not(target_arch = "wasm32"))]
	async fn write_from(path: AbsPath, source: BlobSource) -> Result {
		let parts = source.parts();
		let file = match source.store().local_path(source.path()) {
			// between two directories the filesystem copies, a reflink where
			// it has them, and the permissions come along
			Some(from) => {
				let key = source.path().clone();
				async_ext::unblock(move || -> Result<_> {
					let file = fs_ext::ReplacingFile::copy_of(&from, &path)
						.map_err(|err| Self::missing(&key, err))?;
					parts.check_file(file.temp_path())?;
					file.xok()
				})
				.await?
			}
			None => return Self::write_body(path, source.into_body()).await,
		};
		async_ext::unblock(move || file.commit()).await?.xok()
	}

	/// `body` written beside `path` as it arrives, then in its place once it
	/// has ended, as [`write_from`](Self::write_from) is.
	#[cfg(not(target_arch = "wasm32"))]
	async fn write_body(path: AbsPath, mut body: Body) -> Result {
		// read before the file is made, so a missing source leaves nothing
		let mut chunk = body.next().await?;
		let mut file =
			async_ext::unblock(move || fs_ext::ReplacingFile::create(&path))
				.await?;
		while let Some(bytes) = chunk {
			file = async_ext::unblock(move || -> Result<_> {
				file.append(bytes)?;
				file.xok()
			})
			.await?;
			chunk = body.next().await?;
		}
		async_ext::unblock(move || file.commit()).await?.xok()
	}

	/// `write` made on the file at `path`, then known for this process's own by
	/// what watches the directory.
	async fn noted<T>(
		path: AbsPath,
		write: impl Future<Output = Result<T>>,
	) -> Result<T> {
		let written = write.await?;
		cfg_if! {
			if #[cfg(all(feature = "fs", not(target_arch = "wasm32")))] {
				async_ext::unblock(move || {
					super::own_writes::OwnWrites::global().note(&path)
				})
				.await;
			} else {
				let _ = path;
			}
		}
		written.xok()
	}

	/// Whether the file at `path` is an object, not one on its way into place.
	fn is_landed(path: &std::path::Path) -> bool {
		!path.to_string_lossy().ends_with(fs_ext::REPLACING_SUFFIX)
	}

	/// Whether there is an object at `path`: a directory is a folder of them,
	/// not one itself.
	fn is_object(path: &AbsPath) -> Result<bool> {
		(fs_ext::exists(path)? && !fs_ext::is_dir(path)).xok()
	}

	/// What was `read` of a file, `None` where it has gone since it was looked
	/// for, ie another process removed it.
	fn unless_gone<T>(read: Result<T>) -> Result<Option<T>> {
		match read {
			Err(err)
				if matches!(
					err.downcast_ref::<FsError>(),
					Some(
						FsError::FileNotFound { .. }
							| FsError::DirNotFound { .. }
					)
				) =>
			{
				None.xok()
			}
			read => read.map(Some),
		}
	}

	/// `err` reading the blob `key`: a miss is a 404 naming the blob, as every
	/// backend's is, so a caller answering with it says what was missing; any
	/// other failure is itself.
	fn missing(key: &FwdPath, err: FsError) -> BevyError {
		match err {
			FsError::FileNotFound { .. } | FsError::DirNotFound { .. } => {
				HttpError::new(
					StatusCode::NOT_FOUND,
					format!("blob `{key}` not found"),
				)
				.into()
			}
			err => err.into(),
		}
	}
}

/// The locks a conditional write holds while it checks then writes a file,
/// striped by its directory so unrelated directories never wait on each other.
/// Another process is held off by the directory's own lock
/// ([`fs_ext::lock_dir`]), taken inside this one.
static CONDITIONAL_LOCKS: [async_lock::Mutex<()>; 64] =
	[const { async_lock::Mutex::new(()) }; 64];

impl FsStore {
	/// The stripe of [`CONDITIONAL_LOCKS`] guarding `dir`.
	fn conditional_lock(dir: &AbsPath) -> &'static async_lock::Mutex<()> {
		use core::hash::BuildHasher;
		let hash = bevy::platform::hash::FixedHasher.hash_one(dir.as_str());
		&CONDITIONAL_LOCKS[hash as usize % CONDITIONAL_LOCKS.len()]
	}

	/// The file at `path` with its digest, `None` when there is none.
	fn read_versioned(path: &AbsPath) -> Result<Option<(Bytes, BlobVersion)>> {
		if !Self::is_object(path)? {
			return Ok(None);
		}
		let bytes = Bytes::from(fs_ext::read(path)?);
		let version = BlobVersion::of(&bytes);
		Some((bytes, version)).xok()
	}

	/// Run `write` on the file at `path` when `condition` holds of it, checked
	/// and written under its directory's locks.
	///
	/// One blocking step holds the process lock, so a caller dropped midway
	/// leaves a write made or not made, never one landing after the lock is
	/// free.
	async fn conditional<T: 'static + Send>(
		path: AbsPath,
		rel: FwdPath,
		condition: BlobCondition,
		write: impl 'static + Send + FnOnce(&AbsPath, bool) -> Result<T>,
	) -> Result<T> {
		let Some(dir) = path.parent() else {
			bevybail!("`{path}` is no file in a directory");
		};
		let _guard = Self::conditional_lock(&dir).lock().await;
		async_ext::unblock(move || {
			// a missing directory holds no file, and nobody to race for it
			// but a writer creating it, which locks it first
			if !matches!(condition, BlobCondition::Matches(_)) {
				fs_ext::create_dir_all(&dir)?;
			}
			let _lock = match fs_ext::exists(&dir)? {
				true => Some(fs_ext::lock_dir(&dir)?),
				false => None,
			};
			let found = Self::read_versioned(&path)?;
			BlobConflict::check(
				&condition,
				&rel,
				found.as_ref().map(|(_, version)| version),
			)?;
			write(&path, found.is_some())
		})
		.await
	}
}

impl StoreBackend for FsStore {
	fn id(&self) -> &'static str { "fs" }

	fn describe(&self) -> String { self.root_key().to_string() }

	fn region(&self) -> Option<String> { None }

	fn is_local(&self) -> bool { true }

	fn store_exists(&self) -> SendBoxedFuture<Result<bool>> {
		let root = self.effective_root();
		Box::pin(async move { fs_ext::exists_async(root).await?.xok() })
	}

	fn store_create(&self) -> SendBoxedFuture<Result> {
		let root = self.effective_root();
		Box::pin(async move {
			fs_ext::create_dir_all_async(root).await?;
			().xok()
		})
	}

	fn store_remove(&self) -> SendBoxedFuture<Result> {
		let root = self.effective_root();
		Box::pin(async move {
			fs_ext::remove_async(root).await?;
			().xok()
		})
	}
}

impl BlobProvider for FsStore {
	fn box_clone(&self) -> Box<dyn BlobProvider> { Box::new(self.clone()) }

	fn with_subfolder(&self, path: FwdPath) -> Box<dyn BlobProvider> {
		Box::new(FsStore {
			subfolder: Some(match &self.subfolder {
				Some(existing) => existing.join(&path),
				None => path,
			}),
			..self.clone()
		})
	}

	fn base(&self) -> Box<dyn BlobProvider> {
		Box::new(FsStore {
			subfolder: None,
			..self.clone()
		})
	}

	/// The filesystem has a parent universe above the store's root, so a
	/// `../..` root re-roots the store at the absolute resolved directory
	/// rather than erroring: walking above the store's directory is the
	/// point, ie a source directory's secrets above an entry's.
	fn rebase(
		&self,
		entry_name: &FwdPath,
		root: &SmolPath,
	) -> Result<(Box<dyn BlobProvider>, FwdPath)> {
		let abs_root = self.effective_root().join(root);
		let entry_name = self
			.effective_root()
			.join(entry_name)
			.strip_prefix(&abs_root)
			.ok_or_else(|| {
				bevyhow!(
					"entry `{entry_name}` is not under its declared store root \
					`{abs_root}`"
				)
			})?;
		(
			(Box::new(FsStore {
				path: abs_root,
				subfolder: None,
				..self.clone()
			}) as Box<dyn BlobProvider>),
			entry_name,
		)
			.xok()
	}

	/// Re-roots at the absolute resolved directory, `..` climbing above the
	/// store's own as [`rebase`](BlobProvider::rebase) does.
	fn reroot(&self, root: &SmolPath) -> Result<Box<dyn BlobProvider>> {
		(Box::new(FsStore {
			path: self.effective_root().join(root),
			subfolder: None,
			..self.clone()
		}) as Box<dyn BlobProvider>)
			.xok()
	}

	fn root_key(&self) -> SmolStr { format!("fs:{}", self.path).into() }

	fn subfolder(&self) -> FwdPath {
		self.subfolder.clone().unwrap_or_default()
	}

	fn watch_dir(&self) -> Option<AbsPath> { Some(self.effective_root()) }

	fn base_dir(&self) -> Option<AbsPath> { Some(self.path.clone()) }

	fn write_dir(&self) -> Option<AbsPath> { Some(self.effective_root()) }

	/// The file replaced whole, as an object store's put lands, so a reader
	/// of a file another process is writing sees the old content or the
	/// new, never a torn write.
	fn insert(&self, path: &FwdPath, body: Bytes) -> SendBoxedFuture<Result> {
		let path = self.resolve_path(path);
		Box::pin(Self::noted(path.clone(), async move {
			async_ext::unblock(move || fs_ext::write_replacing(path, &body))
				.await?;
			().xok()
		}))
	}

	/// Written a part at a time beside whatever is at `path` and renamed over
	/// it, or copied by the filesystem where the source is a directory too.
	fn insert_from(
		&self,
		path: &FwdPath,
		source: BlobSource,
	) -> SendBoxedFuture<Result> {
		cfg_if! {
			if #[cfg(target_arch = "wasm32")] {
				Self::FILES.insert_from(self, path, source)
			} else {
				let path = self.resolve_path(path);
				Box::pin(Self::noted(
					path.clone(),
					Self::write_from(path, source),
				))
			}
		}
	}

	/// Renamed, its bytes unread, where the source is a directory on the same
	/// filesystem, else copied then removed.
	fn move_from(
		&self,
		path: &FwdPath,
		source: BlobSource,
	) -> SendBoxedFuture<Result> {
		let this = self.clone();
		let path = path.clone();
		Box::pin(Self::noted(self.resolve_path(&path), async move {
			let Some(from) = source.store().local_path(source.path()) else {
				return source.move_into(&this, &path).await;
			};
			let to = this.resolve_path(&path);
			let moved = async_ext::unblock(move || {
				if let Some(parent) = to.parent() {
					fs_ext::create_dir_all(parent)?;
				}
				fs_ext::rename(from, to)
			})
			.await;
			match moved {
				Err(FsError::Io { err, .. })
					if err.kind() == std::io::ErrorKind::CrossesDevices =>
				{
					source.move_into(&this, &path).await
				}
				Err(err) => Err(Self::missing(source.path(), err)),
				Ok(()) => Ok(()),
			}
		}))
	}

	/// Written beside whatever is at `path` as it arrives and renamed over
	/// it, never held; the runner's fs on wasm takes it whole.
	fn insert_body(
		&self,
		path: &FwdPath,
		body: Body,
	) -> SendBoxedFuture<Result> {
		cfg_if! {
			if #[cfg(target_arch = "wasm32")] {
				let this = self.clone();
				let path = path.clone();
				Box::pin(async move {
					this.insert(&path, body.into_bytes().await?).await
				})
			} else {
				let path = self.resolve_path(path);
				Box::pin(Self::noted(path.clone(), Self::write_body(path, body)))
			}
		}
	}

	/// Only the range is read, but on wasm, whose runner reads a file whole.
	fn get_range(
		&self,
		path: &FwdPath,
		range: Range<u64>,
	) -> SendBoxedFuture<Result<Bytes>> {
		let key = path.clone();
		let path = self.resolve_path(path);
		let len = range.end.saturating_sub(range.start) as usize;
		Box::pin(async move {
			async_ext::unblock(move || {
				fs_ext::read_range(&path, range.start, len)
			})
			.await
			.map_err(|err| Self::missing(&key, err))?
			.xmap(Bytes::from)
			.xok()
		})
	}

	fn local_path(&self, path: &FwdPath) -> Option<AbsPath> {
		Some(self.resolve_path(path))
	}

	fn list(&self) -> SendBoxedFuture<Result<Vec<FwdPath>>> {
		let root = self.effective_root();
		let scoped = self.subfolder.is_some();
		let read = ReadDir {
			files: true,
			recursive: true,
			follow_symlinks: self.follow_symlinks,
			..default()
		};
		Box::pin(async move {
			// a subfolder never written to holds no files, as a missing prefix in
			// an object store does; only a missing root is an error
			if scoped && !fs_ext::exists_async(&root).await? {
				return Vec::new().xok();
			}
			read.read_async(&root)
				.await?
				.into_iter()
				.filter(|path| Self::is_landed(path))
				.map(|path| {
					AbsPath::new_unchecked(path.to_string_lossy())
						.xmap(|path| FsStore::key_of(&root, &path))
				})
				.collect()
		})
	}

	/// One `read_dir`, a missing directory empty.
	fn list_folder(
		&self,
		path: &FwdPath,
	) -> SendBoxedFuture<Result<BlobFolder>> {
		let dir = self.resolve_path(path);
		Box::pin(async move {
			if !fs_ext::exists_async(&dir).await? {
				return BlobFolder::default().xok();
			}
			let name_of = |path: std::path::PathBuf| {
				path.file_name()
					.map(|name| SmolStr::new(name.to_string_lossy()))
			};
			BlobFolder {
				folders: ReadDir::dirs_async(&dir)
					.await?
					.into_iter()
					.filter_map(name_of)
					.collect(),
				files: ReadDir::files_async(&dir)
					.await?
					.into_iter()
					.filter(|path| Self::is_landed(path))
					.filter_map(name_of)
					.collect(),
			}
			.dedup()
			.xok()
		})
	}

	fn get(&self, path: &FwdPath) -> SendBoxedFuture<Result<Bytes>> {
		let key = path.clone();
		let path = self.resolve_path(path);
		Box::pin(async move {
			fs_ext::read_async(&path)
				.await
				.map_err(|err| Self::missing(&key, err))?
				.xmap(Bytes::from)
				.xok()
		})
	}

	fn exists(&self, path: &FwdPath) -> SendBoxedFuture<Result<bool>> {
		let path = self.resolve_path(path);
		Box::pin(async move { fs_ext::exists_async(path).await?.xok() })
	}

	fn remove(&self, path: &FwdPath) -> SendBoxedFuture<Result> {
		let path = self.resolve_path(path);
		Box::pin(Self::noted(path.clone(), async move {
			fs_ext::remove_async(path).await?.xok()
		}))
	}

	fn conditional_writes(&self) -> bool { true }

	fn get_versioned(
		&self,
		path: &FwdPath,
	) -> SendBoxedFuture<Result<Option<(Bytes, BlobVersion)>>> {
		let path = self.resolve_path(path);
		Box::pin(async move {
			async_ext::unblock(move || Self::read_versioned(&path)).await
		})
	}

	/// The content's digest, which a large file at rest is read for once.
	fn version(
		&self,
		path: &FwdPath,
	) -> SendBoxedFuture<Result<Option<BlobVersion>>> {
		let stat = self.stat(path);
		Box::pin(async move {
			stat.await?
				.and_then(|stat| stat.md5)
				.map(BlobVersion::new)
				.xok()
		})
	}

	/// Checked and written under the directory's locks, this process's and
	/// every other's ([`FsStore`]'s docs), the version the content's digest,
	/// the file replaced whole so an unlocked reader never reads it torn.
	fn insert_if(
		&self,
		path: &FwdPath,
		body: Bytes,
		condition: BlobCondition,
	) -> SendBoxedFuture<Result<BlobVersion>> {
		let rel = path.clone();
		let path = self.resolve_path(path);
		Box::pin(Self::noted(
			path.clone(),
			Self::conditional(path, rel, condition, move |path, _existed| {
				fs_ext::write_replacing(path, &body)?;
				BlobVersion::of(&body).xok()
			}),
		))
	}

	fn remove_if(
		&self,
		path: &FwdPath,
		condition: BlobCondition,
	) -> SendBoxedFuture<Result> {
		let rel = path.clone();
		let path = self.resolve_path(path);
		Box::pin(Self::noted(
			path.clone(),
			Self::conditional(path, rel, condition, |path, existed| {
				if existed {
					fs_ext::remove(path)?;
				}
				Ok(())
			}),
		))
	}

	/// Digested in chunks on the blocking pool, so a stat of a multi-gigabyte
	/// file never holds it, and once for as long as the file is not changed.
	fn stat(
		&self,
		path: &FwdPath,
	) -> SendBoxedFuture<Result<Option<BlobStat>>> {
		let path = self.resolve_path(path);
		Box::pin(async move {
			if !Self::is_object(&path)? {
				return Ok(None);
			}
			cfg_if! {
				if #[cfg(all(feature = "fs", not(target_arch = "wasm32")))] {
					async_ext::unblock(move || -> Result<BlobStat> {
						let (size, md5) =
							super::file_digests::FileDigests::global()
								.digest(&path)?;
						BlobStat {
							size,
							md5: Some(md5),
						}
						.xok()
					})
					.await
					.xmap(Self::unless_gone)
				} else {
					fs_ext::read(&path)
						.map(|bytes| BlobStat::of(&bytes))
						.map_err(BevyError::from)
						.xmap(Self::unless_gone)
				}
			}
		})
	}

	/// From metadata, without reading the file.
	fn size(&self, path: &FwdPath) -> SendBoxedFuture<Result<Option<u64>>> {
		let path = self.resolve_path(path);
		Box::pin(async move {
			if !Self::is_object(&path)? {
				return Ok(None);
			}
			fs_ext::file_size(&path)
				.map_err(BevyError::from)
				.xmap(Self::unless_gone)
		})
	}

	/// Every followed link at any depth, a directory's own links included.
	fn empty_links(&self) -> SendBoxedFuture<Result<Vec<FwdPath>>> {
		let root = self.effective_root();
		let follow = self.follow_symlinks;
		Box::pin(async move {
			if !follow {
				return Vec::new().xok();
			}
			async_ext::unblock(move || {
				let mut found = Vec::new();
				let mut dirs = vec![root.clone()];
				while let Some(dir) = dirs.pop() {
					for link in fs_ext::symlinks(&dir)? {
						// a link to a file is no directory, and not empty
						if !fs_ext::exists(&link)?
							|| (fs_ext::is_dir(&link)
								&& fs_ext::is_dir_empty(&link)?)
						{
							let link =
								AbsPath::new_unchecked(link.to_string_lossy());
							found.push(FsStore::key_of(&root, &link)?);
						}
					}
					dirs.extend(ReadDir::dirs(&dir)?.into_iter().map(|dir| {
						AbsPath::new_unchecked(dir.to_string_lossy())
					}));
				}
				found.sort();
				found.xok()
			})
			.await
		})
	}

	fn public_url(
		&self,
		_path: &FwdPath,
	) -> SendBoxedFuture<Result<Option<String>>> {
		Box::pin(async move { Ok(None) })
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	// cross-platform: `FsStore` reads/writes through `fs_ext`, which routes to the
	// deno runner's fs globals on wasm, so the same suite runs under both. On wasm
	// the runner supplies `BEET_WORKSPACE_ROOT` (resolving the workspace-relative
	// `TempDir`) and `--allow-write`.
	#[beet_core::test]
	async fn works() {
		let dir = TempDir::new_ws().unwrap();
		store_test::run(FsStore::new(dir.path().clone())).await;
	}

	/// A reader racing writes of one file reads one write's bytes whole every
	/// time, never a torn file, and the listing never shows the file on its
	/// way into place. Found by parallel launches compiling one package, a
	/// reader decoding a record another was half way through writing.
	///
	/// A listing racing a rename may miss the renamed entry or see it twice
	/// (whether `readdir` returns an entry added or removed mid-walk is
	/// unspecified), so it is held to naming nothing but the file.
	#[cfg(not(target_arch = "wasm32"))]
	#[beet_core::test]
	async fn an_insert_is_never_read_torn() {
		let dir = TempDir::new_ws().unwrap();
		let store = BlobStore::new(FsStore::new(dir.path().clone()));
		let path = fwd_path!("record.bin");
		let bodies =
			(0..4u8).map(|byte| vec![byte; 1 << 20]).collect::<Vec<_>>();
		store.insert(&path, bodies[0].clone()).await.unwrap();
		let writer = {
			let (store, path, bodies) =
				(store.clone(), path.clone(), bodies.clone());
			async move {
				for body in bodies.iter().cycle().take(32) {
					store.insert(&path, body.clone()).await.unwrap();
				}
			}
		};
		let reader = async {
			for _ in 0..32 {
				let read = store.get(&path).await.unwrap();
				bodies.iter().any(|body| read[..] == body[..]).xpect_true();
				store
					.list()
					.await
					.unwrap()
					.iter()
					.all(|listed| *listed == path)
					.xpect_true();
			}
		};
		futures_lite::future::zip(writer, reader).await;
	}

	/// REGRESSION: a file another process removed between being looked for and
	/// measured was an error, and not a file that is not there.
	#[cfg(not(target_arch = "wasm32"))]
	#[beet_core::test]
	async fn measures_a_file_forever_removed() {
		let dir = TempDir::new_ws().unwrap();
		let store = BlobStore::new(FsStore::new(dir.path().clone()));
		let path = fwd_path!("file");
		let file = dir.join("file");
		let remover = std::thread::spawn(move || {
			for _ in 0..3_000 {
				fs_ext::write(&file, "bytes").unwrap();
				fs_ext::remove(&file).unwrap();
			}
		});
		while !remover.is_finished() {
			store.size(&path).await.unwrap();
			store.stat(&path).await.unwrap();
		}
		remover.join().unwrap();
		store.size(&path).await.unwrap().xpect_none();
	}

	/// A file from a store that is no directory lands a part at a time, and one
	/// that fails or is dropped part way leaves the file that was there, with
	/// nothing beside it for any listing to show.
	#[cfg(not(target_arch = "wasm32"))]
	#[beet_core::test]
	async fn an_unfinished_file_is_never_seen() {
		let dir = TempDir::new_ws().unwrap();
		let store = BlobStore::new(FsStore::new(dir.path().clone()));
		let path = fwd_path!("film.bin");
		store.insert(&path, "first").await.unwrap();
		let left_as_it_was = async || {
			store.get(&path).await.unwrap().xpect_eq("first");
			// read past the store, which hides a file on its way into place
			ReadDir::files(dir.path()).unwrap().len().xpect_eq(1);
		};
		let source = BlobSource::of_bytes(vec![7; 1000].into())
			.await
			.unwrap()
			.with_part_size(10);
		// 1. the content is not what the source says
		store
			.insert_from(&path, source.clone().with_cid(Cid::raw(b"other")))
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("changed while it was read");
		left_as_it_was().await;
		// 2. dropped once it has begun, its next part never sent
		let (part, parts) = async_channel::unbounded();
		part.try_send(Ok(bytes::Bytes::from_static(b"part")))
			.unwrap();
		let mut transfer =
			Box::pin(store.insert_body(&path, Body::stream(parts)));
		while ReadDir::files(dir.path()).unwrap().len() == 1 {
			futures_lite::future::poll_once(&mut transfer)
				.await
				.xpect_none();
			futures_lite::future::yield_now().await;
		}
		store
			.list_folder(&FwdPath::default())
			.await
			.unwrap()
			.files
			.xpect_eq(vec![SmolStr::new("film.bin")]);
		drop(transfer);
		// the step it was dropped in may still be handing its file back
		async_ext::timeout(Duration::from_secs(10), async {
			while ReadDir::files(dir.path()).unwrap().len() > 1 {
				time_ext::sleep_millis(1).await;
			}
		})
		.await
		.unwrap();
		left_as_it_was().await;
		// 3. and one left to finish lands whole
		store.insert_from(&path, source).await.unwrap();
		store.get(&path).await.unwrap().xpect_eq(vec![7; 1000]);
	}

	/// Between two directories the filesystem copies, permissions included,
	/// under the same check.
	#[cfg(unix)]
	#[beet_core::test]
	async fn a_copy_between_directories_is_checked() {
		use std::os::unix::fs::PermissionsExt;
		let dir = TempDir::new_ws().unwrap();
		let store =
			|name: &str| BlobStore::new(FsStore::new(dir.path().join(name)));
		let (from, to) = (store("from"), store("to"));
		let path = fwd_path!("bin/tool");
		from.insert(&path, "a program").await.unwrap();
		let file = from.local_path(&path).unwrap();
		std::fs::set_permissions(&file, PermissionsExt::from_mode(0o755))
			.unwrap();
		let source = BlobSource::open(&from, &path).await.unwrap();
		to.insert_from(&path, source.clone()).await.unwrap();
		let copied = to.local_path(&path).unwrap();
		(std::fs::metadata(&copied).unwrap().permissions().mode() & 0o777)
			.xpect_eq(0o755);
		// altered under the same size, then under another
		for altered in ["b program", "a longer program"] {
			from.insert(&path, altered).await.unwrap();
			to.insert_from(&path, source.clone())
				.await
				.unwrap_err()
				.to_string()
				.xpect_contains("changed while it was read");
			to.get(&path).await.unwrap().xpect_eq("a program");
		}
		to.list().await.unwrap().xpect_eq(vec![path]);
	}

	/// A subfolder never written to lists empty, as a missing prefix in an object
	/// store does, so a table that has no rows yet reads as empty.
	#[beet_core::test]
	async fn lists_a_missing_subfolder_as_empty() {
		let dir = TempDir::new_ws().unwrap();
		BlobStore::new(FsStore::new(dir.path().clone()))
			.with_subfolder(fwd_path!("never/written"))
			.list()
			.await
			.unwrap()
			.xpect_eq(Vec::<FwdPath>::new());
	}

	/// The filesystem's parent universe lets a rebase walk above the store's
	/// current root: the store re-roots at the absolute resolved directory and
	/// the entry name grows the path back down to it.
	#[cfg(not(target_arch = "wasm32"))]
	#[beet_core::test]
	async fn rebases_above_its_root() {
		let temp = TempDir::new_ws().unwrap();
		let entry_dir = temp.join("a/b");
		fs_ext::create_dir_all(&entry_dir).unwrap();
		fs_ext::write(entry_dir.join("main.bsx"), "<Router/>").unwrap();
		fs_ext::write(temp.join("shared.txt"), "shared").unwrap();
		let store = BlobStore::new(FsStore::new(entry_dir));
		let (rebased, entry_name) =
			store.rebase_at("main.bsx", "../..").unwrap();
		entry_name.xpect_eq("a/b/main.bsx");
		rebased
			.get_media(&fwd_path!("a/b/main.bsx"))
			.await
			.unwrap()
			.as_utf8()
			.unwrap()
			.xpect_eq("<Router/>");
		rebased
			.get_media(&fwd_path!("shared.txt"))
			.await
			.unwrap()
			.as_utf8()
			.unwrap()
			.xpect_eq("shared");
	}

	/// Two processes rewriting one file never erase each other's changes: the
	/// other is this binary again, running [`second_process`].
	#[cfg(all(unix, feature = "json"))]
	#[beet_core::test(timeout_ms = 60_000)]
	async fn processes_share_a_file() {
		let dir = TempDir::new_ws().unwrap();
		let mut child = spawn_second_process(dir.path(), "counts");
		count(dir.path()).await;
		async_ext::unblock(move || child.wait().unwrap())
			.await
			.success()
			.xpect_true();
		JsonTableStore::over(BlobStore::new(FsStore::new(dir.path().clone())))
			.unwrap()
			.table::<table_test::NamedRow>()
			.get("n")
			.await
			.unwrap()
			.unwrap()
			.value
			.xpect_eq(COUNTS * 2);
	}

	/// A process holding the lock holds a write off, through a symlink to the
	/// directory too, and the moment it is killed the write goes through.
	#[cfg(unix)]
	#[beet_core::test(timeout_ms = 60_000)]
	async fn a_killed_process_leaves_no_lock() {
		let dir = TempDir::new_ws().unwrap();
		let links = TempDir::new_ws().unwrap();
		std::os::unix::fs::symlink(dir.path(), links.join("link")).unwrap();
		let mut child = spawn_second_process(dir.path(), "holds");
		while !fs_ext::exists(dir.join("held")).unwrap() {
			time_ext::sleep_millis(10).await;
		}
		let store = BlobStore::new(FsStore::new(links.join("link")));
		let written = store.clone();
		let write = async move {
			written
				.insert_if(
					&fwd_path!("a.txt"),
					"a".into(),
					BlobCondition::Absent,
				)
				.await
		};
		let kill = async {
			time_ext::sleep_millis(500).await;
			// still held off, then let go by the kill alone
			fs_ext::exists(dir.join("a.txt")).unwrap().xpect_false();
			child.kill().unwrap();
			child.wait().unwrap();
		};
		let (written, ()) =
			beet_core::exports::futures_lite::future::zip(write, kill).await;
		written.unwrap();
		store
			.exists(&fwd_path!("a.txt"))
			.await
			.unwrap()
			.xpect_true();
		// nothing to clean up
		let mut paths = store.list().await.unwrap();
		paths.sort();
		paths.xpect_eq(vec![fwd_path!("a.txt"), fwd_path!("held")]);
	}

	/// How many each process counts.
	#[cfg(all(unix, feature = "json"))]
	const COUNTS: i64 = 40;

	/// Count one row up, conditionally, yielding so writers interleave.
	#[cfg(all(unix, feature = "json"))]
	async fn count(dir: &AbsPath) {
		let rows =
			JsonTableStore::over(BlobStore::new(FsStore::new(dir.clone())))
				.unwrap()
				.table::<table_test::NamedRow>();
		for _ in 0..COUNTS {
			loop {
				let (row, precondition) =
					match rows.get_with_cid("n").await.unwrap() {
						Some((row, cid)) => (row, Precondition::Matches(cid)),
						None => (
							table_test::NamedRow::new("n", 0),
							Precondition::Absent,
						),
					};
				let next = table_test::NamedRow::new("n", row.value + 1);
				match rows.put_if(next, precondition).await {
					Ok(_) => break,
					Err(err) if TableError::is_conflict(&err) => {}
					Err(err) => panic!("{err}"),
				}
			}
		}
	}

	/// Where [`second_process`] is told its directory and its part.
	#[cfg(unix)]
	const SECOND_PROCESS: &str = "BEET_TEST_FS_STORE_SECOND_PROCESS";

	#[cfg(unix)]
	fn spawn_second_process(dir: &AbsPath, part: &str) -> std::process::Child {
		process_ext::this_test(["second_process", "--ignored"])
			.unwrap()
			.env(SECOND_PROCESS, format!("{part}:{dir}"))
			.stdout(std::process::Stdio::null())
			.spawn()
			.unwrap()
	}

	/// The other process of the tests above, run by them alone.
	#[cfg(unix)]
	#[beet_core::test(timeout_ms = 60_000)]
	#[ignore = "the second process of `processes_share_a_file` and `a_killed_process_leaves_no_lock`"]
	async fn second_process() {
		let Ok(told) = env_ext::var(SECOND_PROCESS) else {
			return;
		};
		let (part, dir) = told.split_once(':').unwrap();
		let dir = AbsPath::new(dir).unwrap();
		match part {
			#[cfg(feature = "json")]
			"counts" => count(&dir).await,
			_ => {
				let lock = fs_ext::lock_dir(&dir).unwrap();
				lock.is_held().xpect_true();
				fs_ext::write(dir.join("held"), "").unwrap();
				std::thread::sleep(Duration::from_secs(50));
				drop(lock);
			}
		}
	}

	/// A file on the same filesystem is renamed, so its size costs nothing.
	#[cfg(unix)]
	#[beet_core::test]
	async fn moves_by_renaming() {
		use std::os::unix::fs::MetadataExt;
		let (from, to) = (TempDir::new().unwrap(), TempDir::new().unwrap());
		let staged = BlobStore::new(FsStore::new(from.path().clone()));
		let store = BlobStore::new(FsStore::new(to.path().clone()));
		let path = fwd_path!("films/film.bin");
		staged.insert(&path, "a long film").await.unwrap();
		store.insert(&path, "an old one").await.unwrap();
		let inode = |store: &BlobStore| {
			std::fs::metadata(store.local_path(&path).unwrap())
				.unwrap()
				.ino()
		};
		let expected = inode(&staged);
		store
			.move_from(&path, BlobSource::open(&staged, &path).await.unwrap())
			.await
			.unwrap();
		inode(&store).xpect_eq(expected);
		store.get(&path).await.unwrap().xpect_eq("a long film");
		staged.exists(&path).await.unwrap().xpect_false();
	}
}
