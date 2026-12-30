//! [`BlobCache`]: blobs by cid in a local store, layered under a PDS.
use crate::prelude::*;
use beet_core::prelude::*;
use bytes::Bytes;

/// Blobs by cid in a local store, layered under any [`Pds`]: what a runtime
/// fetched once it never fetches again, since a cid names its content and so
/// never invalidates. Shared by every package, every scope and every account,
/// one blob per cid at `<cid>`.
///
/// A blob is checked against its cid as it is kept, and again as it is read
/// whole ([`get`](Self::get)). One of any length is kept a part at a time and
/// read by range ([`open`](Self::open)). A cached blob that no longer hashes to
/// its cid is an error naming both, never a refetch, since something wrote to
/// a store only this type writes. Readers wanting one blob at once share the
/// one fetch of it.
///
/// A fetched blob is answered whether or not it could be kept: where the store
/// has no room, or cannot be read, one no longer than a
/// [part](BlobSource::PART_SIZE) is held in memory instead, for as long as the
/// runtime runs, and a longer one is fetched at each read.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// # async_ext::block_on(async {
/// let pds = Pds::temp();
/// let blob = pds.upload_blob(b"hi".to_vec(), MediaType::Text).await?;
/// let cache = BlobCache::new(BlobStore::temp());
/// cache.get(&pds, &blob.cid).await?.fetched.xpect_true();
/// cache.get(&pds, &blob.cid).await?.fetched.xpect_false();
/// # Ok::<_, BevyError>(())
/// # })
/// # .unwrap();
/// ```
#[derive(Debug, Clone)]
pub struct BlobCache {
	store: BlobStore,
	/// The blobs `store` would not take, in memory.
	overflow: BlobStore,
	/// The blobs being fetched, one reader fetching each as the rest wait
	/// for it to be kept.
	fetching: KeyedLocks<Cid>,
}

/// A blob [`BlobCache::get`] answered, and whether it went to the PDS for it.
#[derive(Debug, Clone)]
pub struct CachedBlob {
	/// The verified bytes.
	pub bytes: Bytes,
	/// Whether they were fetched, rather than found in the cache.
	pub fetched: bool,
}

impl BlobCache {
	/// A cache kept in `store`.
	pub fn new(store: BlobStore) -> Self {
		Self {
			store,
			overflow: BlobStore::temp(),
			fetching: default(),
		}
	}

	/// The cache a runtime keeps by default: the user's cache directory
	/// natively (`~/.cache/beet/blobs`), IndexedDB in a browser tab or its
	/// service worker, memory anywhere else (a Cloudflare Worker, Deno), so a
	/// target with no lasting store fetches once per process.
	pub fn local() -> Self {
		cfg_if! {
			if #[cfg(all(feature = "fs", not(target_arch = "wasm32")))] {
				let dir = fs_ext::cache_dir().and_then(|dir| {
					AbsPath::new(dir.join("beet/blobs")).map_err(BevyError::from)
				});
				match dir {
					Ok(dir) => Self::new(BlobStore::new(FsStore::new(dir))),
					Err(err) => {
						warn!("no cache directory, caching in memory: {err}");
						Self::new(BlobStore::temp())
					}
				}
			} else if #[cfg(all(feature = "std", target_arch = "wasm32"))] {
				match js_runtime::environment().has_indexed_db() {
					true => Self::new(BlobStore::new(IndexedDbStore::new(
						"beet-blobs",
					))),
					false => Self::new(BlobStore::temp()),
				}
			} else {
				Self::new(BlobStore::temp())
			}
		}
	}

	/// The store the cache is kept in.
	pub fn store(&self) -> &BlobStore { &self.store }

	fn path(cid: &Cid) -> FwdPath { FwdPath::from(cid) }

	/// The blob `blob` names, opened as a file of the cache, or as it arrived
	/// where the cache kept none. One longer than a
	/// [part](BlobSource::PART_SIZE) is kept first where the cache lacks it,
	/// so none of it is held.
	///
	/// ## Errors
	/// Errors when `pds` holds no such blob or answers another.
	pub async fn open(&self, pds: &Pds, blob: &BlobRef) -> Result<BlobContent> {
		let cid = &blob.cid;
		if let Some(file) = self.file(cid).await {
			return BlobContent::File(file).xok();
		}
		if blob.size <= BlobSource::PART_SIZE {
			return BlobContent::Body(self.get(pds, cid).await?.bytes.into())
				.xok();
		}
		let _fetching = self.fetching.lock(cid.clone()).await;
		if let Some(file) = self.file(cid).await {
			return BlobContent::File(file).xok();
		}
		match pds.fetch_blob(cid, &self.store, &Self::path(cid)).await {
			Ok(true) => {
				if let Some(file) = self.file(cid).await {
					return BlobContent::File(file).xok();
				}
			}
			Ok(false) => return Err(Self::missing(pds, cid)),
			// the store's failure or the repo's own, which asking again tells
			Err(err) => self.warn_unkept(cid, &err),
		}
		pds.open_blob(cid)
			.await?
			.ok_or_else(|| Self::missing(pds, cid))
	}

	/// The blob `cid` as a file of whichever store holds it.
	async fn file(&self, cid: &Cid) -> Option<BlobSource> {
		let path = Self::path(cid);
		for store in [&self.store, &self.overflow] {
			match BlobSource::open_sized(store, &path).await {
				Ok(file) => return file.with_cid(cid.clone()).xsome(),
				Err(err) if BlobStore::is_not_found(&err) => {}
				Err(err) => Self::warn_unread(store, cid, &err),
			}
		}
		None
	}

	fn warn_unkept(&self, cid: &Cid, err: &BevyError) {
		warn!(
			"the blob {cid} was not kept in {}: {err}",
			self.store.describe()
		);
	}

	fn warn_unread(store: &BlobStore, cid: &Cid, err: &BevyError) {
		warn!(
			"{} was not read for the blob {cid}: {err}",
			store.describe()
		);
	}

	fn missing(pds: &Pds, cid: &Cid) -> BevyError {
		BlobMissing {
			repo: pds.describe(),
			cid: cid.clone(),
		}
		.into()
	}

	/// The whole blob `cid`, from the cache or else fetched from `pds` and
	/// kept.
	///
	/// ## Errors
	/// Errors when `pds` holds no such blob, and when either answers bytes
	/// hashing to another cid.
	pub async fn get(&self, pds: &Pds, cid: &Cid) -> Result<CachedBlob> {
		if let Some(cached) = self.cached(cid).await? {
			return cached.xok();
		}
		let _fetching = self.fetching.lock(cid.clone()).await;
		if let Some(cached) = self.cached(cid).await? {
			return cached.xok();
		}
		let bytes = pds
			.get_blob(cid)
			.await?
			.ok_or_else(|| Self::missing(pds, cid))?;
		let path = Self::path(cid);
		if let Err(err) = self.store.insert(&path, bytes.clone()).await {
			self.warn_unkept(cid, &err);
			self.overflow.insert(&path, bytes.clone()).await?;
		}
		CachedBlob {
			bytes,
			fetched: true,
		}
		.xok()
	}

	/// The blob `cid` as the cache holds it, checked, `None` where it does
	/// not.
	async fn cached(&self, cid: &Cid) -> Result<Option<CachedBlob>> {
		let path = Self::path(cid);
		for store in [&self.store, &self.overflow] {
			let bytes = match store.try_get(&path).await {
				Ok(Some(bytes)) => bytes,
				Ok(None) => continue,
				Err(err) => {
					Self::warn_unread(store, cid, &err);
					continue;
				}
			};
			let found = Cid::new(cid.codec(), &bytes);
			if &found != cid {
				bevybail!(
					"the cached blob {cid} in {} hashes to {found}",
					store.describe()
				);
			}
			return CachedBlob {
				bytes,
				fetched: false,
			}
			.xsome()
			.xok();
		}
		Ok(None)
	}
}
