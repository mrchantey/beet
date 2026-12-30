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

	/// The blob `cid` as a file of the cache, fetched from `pds` and kept
	/// first where the cache lacks it, so none of it is held.
	///
	/// ## Errors
	/// Errors when `pds` holds no such blob or answers another, and when the
	/// cache cannot be read or written.
	pub async fn open(&self, pds: &Pds, cid: &Cid) -> Result<BlobSource> {
		let path = Self::path(cid);
		if self.store.size(&path).await?.is_none() {
			let _fetching = self.fetching.lock(cid.clone()).await;
			if self.store.size(&path).await?.is_none()
				&& !pds.fetch_blob(cid, &self.store, &path).await?
			{
				return Err(Self::missing(pds, cid));
			}
		}
		BlobSource::open_sized(&self.store, &path)
			.await?
			.with_cid(cid.clone())
			.xok()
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
	/// Errors when `pds` holds no such blob, when either answers bytes
	/// hashing to another cid, and when the cache cannot be read or written.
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
		self.store.insert(&Self::path(cid), bytes.clone()).await?;
		CachedBlob {
			bytes,
			fetched: true,
		}
		.xok()
	}

	/// The blob `cid` as the cache holds it, checked, `None` where it does
	/// not.
	async fn cached(&self, cid: &Cid) -> Result<Option<CachedBlob>> {
		let Some(bytes) = self.store.try_get(&Self::path(cid)).await? else {
			return Ok(None);
		};
		let found = Cid::new(cid.codec(), &bytes);
		if &found != cid {
			bevybail!(
				"the cached blob {cid} in {} hashes to {found}",
				self.store.describe()
			);
		}
		CachedBlob {
			bytes,
			fetched: false,
		}
		.xsome()
		.xok()
	}
}
