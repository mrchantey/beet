//! [`BlobCache`]: blobs by cid in a local store, layered under a PDS.
use crate::prelude::*;
use beet_core::prelude::*;
use bytes::Bytes;

/// Blobs by cid in a local store, layered under any [`Pds`]: what a runtime
/// fetched once it never fetches again, since a cid names its content and so
/// never invalidates. Shared by every package, every scope and every account,
/// one blob per cid at `<cid>`.
///
/// Every answer is verified before it is used: a hit is hashed against the cid
/// that named it, a miss is fetched through [`Pds::get_blob`], which hashes it
/// too, and only then kept. A cached blob that no longer hashes to its cid is
/// an error naming both, never a refetch, since something wrote to a store
/// only this type writes.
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
	pub fn new(store: BlobStore) -> Self { Self { store } }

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

	/// The blob `cid`, from the cache or else fetched from `pds` and kept.
	///
	/// ## Errors
	/// Errors when `pds` holds no such blob, when either answers bytes
	/// hashing to another cid, and when the cache cannot be read or written.
	pub async fn get(&self, pds: &Pds, cid: &Cid) -> Result<CachedBlob> {
		let path = Self::path(cid);
		if self.store.exists(&path).await? {
			let bytes = self.store.get(&path).await?;
			let found = Cid::new(cid.codec(), &bytes);
			if &found != cid {
				bevybail!(
					"the cached blob {cid} in {} hashes to {found}",
					self.store.describe()
				);
			}
			return CachedBlob {
				bytes,
				fetched: false,
			}
			.xok();
		}
		let bytes = pds.get_blob(cid).await?.ok_or_else(|| {
			bevyhow!("{} holds no blob {cid}", pds.describe())
		})?;
		self.store.insert(&path, bytes.clone()).await?;
		CachedBlob {
			bytes,
			fetched: true,
		}
		.xok()
	}
}
