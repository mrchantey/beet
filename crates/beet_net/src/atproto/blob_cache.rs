//! [`BlobCache`]: blobs by cid in a local store, layered under a PDS.
#[cfg(feature = "std")]
use super::blob_reads::BlobReads;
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
/// A cache keeps every blob it is given for good, but for a browser's
/// ([`local`](Self::local)), which drops one unread for 30 days, and the longest
/// unread where the browser has no room for another
/// ([`dropping_unread`](Self::dropping_unread)).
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
	fetching: KeyedLocks,
	/// When each blob was last read, `None` where none is ever dropped.
	#[cfg(feature = "std")]
	reads: Option<BlobReads>,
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
			#[cfg(feature = "std")]
			reads: None,
		}
	}

	/// Drop each blob unread for 30 days, and the longest unread, never one
	/// of today's or yesterday's, where the store has no room for another. For a
	/// store that grows with each release and that nothing else clears, each
	/// blob in it one its repo can give again.
	#[cfg(feature = "std")]
	pub fn dropping_unread(mut self) -> Self {
		self.reads = Some(BlobReads::new(self.store.clone()));
		self
	}

	#[cfg(all(test, feature = "std"))]
	pub(super) fn reads_mut(&mut self) -> Option<&mut BlobReads> {
		self.reads.as_mut()
	}

	/// Note that `cid` was read from the store or kept there.
	#[cfg(feature = "std")]
	async fn note_read(&self, cid: &Cid) {
		if let Some(reads) = &self.reads {
			reads.note(cid).await;
		}
	}

	/// Make room for a write `err` refused, answering whether any was made.
	#[cfg(feature = "std")]
	async fn free(&self, err: &BevyError) -> bool {
		match &self.reads {
			Some(reads) if BlobStoreFull::is(err) => reads.free().await,
			_ => false,
		}
	}

	/// What became of keeping `bytes` as the blob `cid`, tried again for as
	/// long as the store has no room and some can be made.
	#[cfg(feature = "std")]
	async fn kept_in_room(
		&self,
		mut kept: Result,
		cid: &Cid,
		bytes: &Bytes,
	) -> Result {
		while let Err(err) = &kept
			&& self.free(err).await
		{
			kept = self.store.insert(&Self::path(cid), bytes.clone()).await;
		}
		if kept.is_ok() {
			self.note_read(cid).await;
		}
		kept
	}

	/// What became of fetching the blob `cid` into the store. One it had no
	/// room for is fetched once more, after every blob that may go has,
	/// rather than once for each.
	#[cfg(feature = "std")]
	async fn fetched_in_room(
		&self,
		fetched: Result<bool>,
		pds: &Pds,
		cid: &Cid,
	) -> Result<bool> {
		match fetched {
			Err(err) if self.free(&err).await => {
				while self.free(&err).await {}
				pds.fetch_blob(cid, &self.store, &Self::path(cid)).await
			}
			fetched => fetched,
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
					)))
					.dropping_unread(),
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
		let _fetching = self.fetching.lock(cid.as_str()).await;
		if let Some(file) = self.file(cid).await {
			return BlobContent::File(file).xok();
		}
		let fetched = pds.fetch_blob(cid, &self.store, &Self::path(cid)).await;
		#[cfg(feature = "std")]
		let fetched = self.fetched_in_room(fetched, pds, cid).await;
		match fetched {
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
				Ok(file) => {
					#[cfg(feature = "std")]
					self.note_read(cid).await;
					return file.with_cid(cid.clone()).xsome();
				}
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
		let _fetching = self.fetching.lock(cid.as_str()).await;
		if let Some(cached) = self.cached(cid).await? {
			return cached.xok();
		}
		let bytes = pds
			.get_blob(cid)
			.await?
			.ok_or_else(|| Self::missing(pds, cid))?;
		let path = Self::path(cid);
		let kept = self.store.insert(&path, bytes.clone()).await;
		#[cfg(feature = "std")]
		let kept = self.kept_in_room(kept, cid, &bytes).await;
		if let Err(err) = kept {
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
			#[cfg(feature = "std")]
			self.note_read(cid).await;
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
