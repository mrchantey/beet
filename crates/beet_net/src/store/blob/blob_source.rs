//! [`BlobSource`]: a file in a store, read a part at a time.
use crate::prelude::*;
use beet_core::prelude::*;
use bytes::Bytes;
use core::ops::Range;
use md5::Digest;

/// A file in a store, what [`BlobProvider::insert_from`] writes another from:
/// where it is, how long it is and what is known of its content. It holds no
/// bytes and is read by range, so it is read again from the start, or from
/// any part, for each attempt at a transfer.
///
/// Its bytes are checked as they pass ([`parts`](Self::parts)): a file that
/// is no longer the one described fails the read of its last part, so a
/// destination that shows a file only once it is whole never shows a wrong
/// one.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// # async_ext::block_on(async {
/// let from = BlobStore::temp();
/// let path = fwd_path!("film.mp4");
/// from.insert(&path, "a long film").await?;
///
/// let to = BlobStore::temp();
/// let source = BlobSource::open(&from, &path).await?;
/// to.insert_from(&path, source).await?;
/// to.get(&path).await?.xpect_eq("a long film");
/// # Ok::<_, BevyError>(())
/// # })
/// # .unwrap();
/// ```
#[derive(Debug, Clone, Get)]
pub struct BlobSource {
	/// The store holding the file.
	store: BlobStore,
	/// The file's path in it.
	path: FwdPath,
	/// The file's size and, where known, its MD5.
	stat: BlobStat,
	/// The file's content id, where the caller knows it.
	cid: Option<Cid>,
	/// How many bytes each part holds.
	part_size: u64,
}

impl BlobSource {
	/// How many bytes a part holds unless the source names another size: what
	/// a transfer costs in memory, whatever the file's size, a part or two at
	/// each end. Above S3's 5 MiB minimum, so a part of the source is a part
	/// of an upload.
	pub const PART_SIZE: u64 = 8 * 1024 * 1024;

	/// How many bytes of a local file are read at a time to digest it, where
	/// no part is sent anywhere.
	const LOCAL_CHUNK: u64 = 1024 * 1024;

	/// The file at `path` in `store`, as `stat` describes it.
	pub fn new(store: BlobStore, path: FwdPath, stat: BlobStat) -> Self {
		Self {
			store,
			path,
			stat,
			cid: None,
			part_size: Self::PART_SIZE,
		}
	}

	/// The file at `path` in `store`, as the store describes it now.
	///
	/// ## Errors
	/// Errors with a `404` [`HttpError`] when there is none.
	pub async fn open(store: &BlobStore, path: &FwdPath) -> Result<Self> {
		let stat = store
			.stat(path)
			.await?
			.ok_or_else(|| BlobStore::not_found(path))?;
		Self::new(store.clone(), path.clone(), stat).xok()
	}

	/// The file at `path` in `store`, described by its size alone: for one
	/// whose content id is known or about to be computed, where a store's own
	/// digest may cost a whole read more.
	///
	/// ## Errors
	/// Errors with a `404` [`HttpError`] when there is none.
	pub async fn open_sized(store: &BlobStore, path: &FwdPath) -> Result<Self> {
		let size = store
			.size(path)
			.await?
			.ok_or_else(|| BlobStore::not_found(path))?;
		Self::new(store.clone(), path.clone(), BlobStat { size, md5: None })
			.xok()
	}

	/// `bytes` already in memory as a source, each part a slice of them.
	pub async fn of_bytes(bytes: Bytes) -> Result<Self> {
		let path = fwd_path!("bytes");
		let stat = BlobStat::of(&bytes);
		let store = BlobStore::temp();
		store.insert(&path, bytes).await?;
		Self::new(store, path, stat).xok()
	}

	/// Require the content `cid` names, ie the address the file is stored at.
	pub fn with_cid(mut self, cid: Cid) -> Self {
		self.cid = Some(cid);
		self
	}

	/// Read `part_size` bytes at a time, never none.
	pub fn with_part_size(mut self, part_size: u64) -> Self {
		self.part_size = part_size.max(1);
		self
	}

	/// The file's size in bytes.
	pub fn size(&self) -> u64 { self.stat.size }

	/// The file's MD5 hex digest: the one its store described it with, else
	/// computed by reading it through once.
	pub async fn md5(&self) -> Result<SmolStr> {
		if let Some(md5) = &self.stat.md5 {
			return md5.clone().xok();
		}
		let mut hasher = md5::Md5::new();
		let mut parts = self.parts();
		while let Some(part) = parts.next().await? {
			hasher.update(&part);
		}
		digest_ext::to_hex(hasher.finalize().as_slice())
			.xmap(SmolStr::new)
			.xok()
	}

	/// The file read through once and named: its cid, its size and what its
	/// type is told by, unlike [`md5`](Self::md5) always of the bytes read.
	pub async fn hash(&self) -> Result<BlobHasher> {
		let mut hasher = BlobHasher::default();
		let chunk = match self.store.local_path(&self.path) {
			Some(_) => self.part_size.min(Self::LOCAL_CHUNK),
			None => self.part_size,
		};
		let mut parts = self.clone().with_part_size(chunk).parts();
		while let Some(part) = parts.next().await? {
			hasher.update(&part);
		}
		hasher.xok()
	}

	/// [`BlobProvider::move_from`] for a `store` that cannot rename this file:
	/// copied to `path` there, then removed from its own store.
	pub(crate) async fn move_into(
		self,
		store: &dyn BlobProvider,
		path: &FwdPath,
	) -> Result {
		store.insert_from(path, self.clone()).await?;
		self.store.remove(&self.path).await
	}

	/// The reference `uploadBlob` would answer for the file, its type told by
	/// its name, else its first bytes ([`BlobRef::of`]).
	pub async fn blob_ref(&self) -> Result<BlobRef> {
		let declared = self.path.media_type().unwrap_or(MediaType::Bytes);
		self.hash().await?.blob_ref(declared).xok()
	}

	/// The file from its start, a part at a time, checked as it passes.
	pub fn parts(&self) -> BlobParts {
		BlobParts {
			offset: 0,
			ended: false,
			last: None,
			// a digest nobody can compare is not computed
			md5: self.stat.md5.is_some().then(md5::Md5::new),
			cid: self.cid.is_some().then(BlobHasher::default),
			source: self.clone(),
		}
	}

	/// The whole file, checked: for a destination that takes a file whole,
	/// within the limit it states.
	pub async fn into_bytes(self) -> Result<Bytes> {
		let size = self.size();
		self.with_part_size(size)
			.parts()
			.next()
			.await?
			.unwrap_or_default()
			.xok()
	}

	/// The file as a streamed [`Body`], each part read as the last one is
	/// taken. A file that is no longer the one described ends the stream with
	/// an error before its last part.
	pub fn into_body(self) -> Body { self.parts().into_body() }

	/// [`into_body`](Self::into_body) with its last part read already, which
	/// a file cut short has not, for an answer that cannot be taken back once
	/// begun: `None` where the store has lost the file or the end of it. That
	/// part is held until it is sent, and not read again.
	///
	/// ## Errors
	/// Errors when the store cannot say.
	pub async fn open_body(self) -> Result<Option<Body>> {
		let size = self.size();
		let mut parts = self.parts();
		if size > 0 {
			let start = (size - 1) / self.part_size * self.part_size;
			match self.store.get_range(&self.path, start..size).await {
				Ok(last) if last.len() as u64 == size - start => {
					parts.last = Some(last);
				}
				Ok(_) => return Ok(None),
				Err(err) if BlobStore::is_not_found(&err) => return Ok(None),
				Err(err) => return Err(err),
			}
		}
		parts.into_body().xsome().xok()
	}

	/// The bytes of `range` alone as a streamed [`Body`], each part read as
	/// the last one is taken. The whole file is checked as
	/// [`into_body`](Self::into_body) checks it, but a part of one matches no
	/// digest, so only its length is.
	pub fn into_range_body(self, range: Range<u64>) -> Body {
		if range == (0..self.size()) {
			return self.into_body();
		}
		Body::stream(beet_core::exports::futures_lite::stream::unfold(
			Some((self, range)),
			|state| async move {
				let (source, mut range) = state?;
				if range.is_empty() {
					return None;
				}
				let end = (range.start + source.part_size).min(range.end);
				let part =
					source
						.store
						.get_range(&source.path, range.start..end)
						.await
						.and_then(|part| {
							match part.len() as u64 == end - range.start {
								true => Ok(part),
								false => Err(source
									.ends_at(range.start + part.len() as u64)),
							}
						});
				range.start = end;
				// nothing follows an error
				let rest = part.is_ok().then_some((source, range));
				Some((part, rest))
			},
		))
	}

	/// The error of a source whose file ends early, at byte `end`.
	fn ends_at(&self, end: u64) -> BevyError {
		self.altered(format!("it ends at byte {end}, not {}", self.size()))
	}

	/// The error of a source whose file is no longer the one described.
	fn altered(&self, what: impl core::fmt::Display) -> BevyError {
		BlobAltered {
			path: self.path.clone(),
			store: self.store.describe(),
			reason: what.to_string(),
		}
		.into()
	}
}

/// A file is no longer the one its [`BlobSource`] describes.
#[derive(Debug, thiserror::Error)]
#[error("`{path}` in `{store}` changed while it was read: {reason}")]
pub struct BlobAltered {
	/// The file's path in its store.
	pub path: FwdPath,
	/// The store, as it describes itself.
	pub store: String,
	/// How the file differs from what was described.
	pub reason: String,
}

impl BlobAltered {
	/// The altered file `err` is about, when it is about one.
	pub fn of(err: &BevyError) -> Option<&Self> { err.downcast_ref::<Self>() }
}

/// The parts of a [`BlobSource`] in order, see [`BlobSource::parts`].
pub struct BlobParts {
	source: BlobSource,
	offset: u64,
	/// Whether the whole file was read and checked.
	ended: bool,
	/// The last part, where it was read before the rest.
	last: Option<Bytes>,
	md5: Option<md5::Md5>,
	cid: Option<BlobHasher>,
}

impl BlobParts {
	/// How many bytes were read so far.
	pub fn offset(&self) -> u64 { self.offset }

	/// The next part, `None` past the last. The last is answered only once
	/// the whole file is checked against its source's description.
	///
	/// ## Errors
	/// Errors when the store cannot read it, or the file is shorter than its
	/// source describes or holds other content.
	pub async fn next(&mut self) -> Result<Option<Bytes>> {
		if self.ended {
			return Ok(None);
		}
		let end = (self.offset + self.source.part_size).min(self.source.size());
		let last = (end == self.source.size())
			.then(|| self.last.take())
			.flatten();
		let part = match last {
			Some(last) => last,
			None if self.offset < end => {
				self.source
					.store
					.get_range(&self.source.path, self.offset..end)
					.await?
			}
			None => Bytes::new(),
		};
		self.pass(&part, end)?;
		(!part.is_empty()).then_some(part).xok()
	}

	/// The parts left as a streamed [`Body`].
	fn into_body(self) -> Body {
		Body::stream(beet_core::exports::futures_lite::stream::unfold(
			Some(self),
			|parts| async move {
				let mut parts = parts?;
				match parts.next().await {
					Ok(Some(part)) => Some((Ok(part), Some(parts))),
					Ok(None) => None,
					// nothing follows an error
					Err(err) => Some((Err(err), None)),
				}
			},
		))
	}

	/// Pass the file at `copy`, a copy the filesystem made of the whole
	/// source, through the same check, a chunk at a time. Blocks.
	#[cfg(all(feature = "std", not(target_arch = "wasm32")))]
	pub(crate) fn check_file(
		mut self,
		copy: impl AsRef<std::path::Path>,
	) -> Result {
		let copy = copy.as_ref();
		let size = fs_ext::file_size(copy)?;
		// a digest nobody knows leaves the size alone to compare
		if size != self.source.size()
			|| (self.md5.is_none() && self.cid.is_none())
		{
			return match size == self.source.size() {
				true => Ok(()),
				false => Err(self.source.altered(format!(
					"it holds {size} bytes, not {}",
					self.source.size()
				))),
			};
		}
		while !self.ended {
			let end = (self.offset + BlobSource::LOCAL_CHUNK).min(size);
			let chunk = fs_ext::read_range(
				copy,
				self.offset,
				(end - self.offset) as usize,
			)?;
			self.pass(&chunk, end)?;
		}
		Ok(())
	}

	/// Count and digest `part`, which should reach byte `end`, checking the
	/// whole where it is the last.
	fn pass(&mut self, part: &[u8], end: u64) -> Result {
		let size = self.source.size();
		if part.len() as u64 != end - self.offset {
			return Err(self.source.ends_at(self.offset + part.len() as u64));
		}
		if let Some(md5) = &mut self.md5 {
			md5.update(part);
		}
		if let Some(cid) = &mut self.cid {
			cid.update(part);
		}
		self.offset = end;
		if end == size {
			self.check()?;
			self.ended = true;
		}
		Ok(())
	}

	/// Whether what passed is what the source describes.
	fn check(&mut self) -> Result {
		let found = self
			.md5
			.take()
			.map(|md5| digest_ext::to_hex(md5.finalize().as_slice()));
		if let (Some(found), Some(expected)) = (&found, &self.source.stat.md5)
			&& found.as_str() != expected.as_str()
		{
			return Err(self
				.source
				.altered(format!("its md5 is {found}, not {expected}")));
		}
		let found = self.cid.take().map(|hasher| hasher.cid());
		if let (Some(found), Some(expected)) = (&found, &self.source.cid)
			&& found != expected
		{
			return Err(self.source.altered(format!(
				"its content is {}, not {}",
				found.as_str(),
				expected.as_str()
			)));
		}
		Ok(())
	}
}

/// A store that holds a file whole in memory to write or read it, and the
/// largest it takes: how a backend whose storage has no parts states so,
/// answering [`BlobProvider::insert_from`] and [`BlobProvider::get_range`]
/// through this rather than buffering whatever it is given.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WholeFiles {
	/// The largest file taken, in bytes.
	max: u64,
}

impl WholeFiles {
	/// Whole files of up to `max` bytes.
	pub const fn up_to(max: u64) -> Self { Self { max } }

	/// [`BlobProvider::insert_from`] for `store`: the file read whole, checked
	/// and inserted, refused before a byte is read where it is over the
	/// limit.
	pub fn insert_from(
		self,
		store: &dyn BlobProvider,
		path: &FwdPath,
		source: BlobSource,
	) -> SendBoxedFuture<Result> {
		let store = store.box_clone();
		let path = path.clone();
		Box::pin(async move {
			self.check(&store.describe(), path.as_str(), source.size())?;
			store.insert(&path, source.into_bytes().await?).await
		})
	}

	/// Refuse the file `name` of `size` bytes where it is over the limit of
	/// `taker`, the store or client holding it whole.
	pub(crate) fn check(self, taker: &str, name: &str, size: u64) -> Result {
		if size > self.max {
			bevybail!(
				"`{taker}` takes a file whole, up to {} bytes, and `{name}` is \
				 {size}",
				self.max
			);
		}
		Ok(())
	}

	/// [`BlobProvider::get_range`] for `store`: the file read whole and cut.
	pub fn get_range(
		self,
		store: &dyn BlobProvider,
		path: &FwdPath,
		range: Range<u64>,
	) -> SendBoxedFuture<Result<Bytes>> {
		let get = store.get(path);
		Box::pin(async move { Self::cut(&get.await?, range).xok() })
	}

	/// `range` of `bytes`, less where they end first: a slice, never a copy.
	pub fn cut(bytes: &Bytes, range: Range<u64>) -> Bytes {
		let len = bytes.len() as u64;
		let start = range.start.min(len);
		let end = range.end.clamp(start, len);
		bytes.slice(start as usize..end as usize)
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use bytes::Bytes;

	const BODY: &[u8] = b"the quick brown fox jumps over the lazy dog";

	/// A store holding [`BODY`] at the path answered, and its source cut into
	/// parts of ten bytes.
	async fn source() -> (BlobStore, FwdPath, BlobSource) {
		let store = BlobStore::temp();
		let path = fwd_path!("fox.txt");
		store.insert(&path, BODY).await.unwrap();
		let source = BlobSource::open(&store, &path)
			.await
			.unwrap()
			.with_part_size(10);
		(store, path, source)
	}

	/// Each part is a range of its own, and every attempt starts again.
	#[beet_core::test]
	async fn reads_in_parts_again_and_again() {
		let (.., source) = source().await;
		for _ in 0..2 {
			let mut parts = source.parts();
			let mut lens = Vec::new();
			let mut read = Vec::new();
			while let Some(part) = parts.next().await.unwrap() {
				lens.push(part.len());
				read.extend_from_slice(&part);
			}
			lens.xpect_eq(vec![10, 10, 10, 10, 3]);
			read.xpect_eq(BODY.to_vec());
		}
		source
			.clone()
			.into_bytes()
			.await
			.unwrap()
			.xpect_eq(Bytes::from_static(BODY));
	}

	/// A body opened costs the store the reads of one that is not, and is none
	/// where the file is gone or cut short, wherever it was cut.
	#[beet_core::test]
	async fn opens_a_body_by_its_last_part() {
		for (part_size, reads) in [(10, 5), (BODY.len() as u64, 1), (100, 1)] {
			let (store, path, _) = source().await;
			let counting = CountingBlobStore::new(store.clone());
			let opened = BlobSource::new(
				BlobStore::new(counting.clone()),
				path.clone(),
				BlobStat {
					size: BODY.len() as u64,
					md5: None,
				},
			)
			.with_part_size(part_size);
			opened
				.clone()
				.open_body()
				.await
				.unwrap()
				.unwrap()
				.into_bytes()
				.await
				.unwrap()
				.xpect_eq(Bytes::from_static(BODY));
			counting.calls(BlobOp::GetRange).xpect_eq(reads);
			counting.total_calls().xpect_eq(reads);

			for cut in [3, 20, 42] {
				store.insert(&path, &BODY[..cut]).await.unwrap();
				opened.clone().open_body().await.unwrap().xpect_none();
			}
			store.remove(&path).await.unwrap();
			opened.open_body().await.unwrap().xpect_none();
		}
		// nothing is asked of a file that holds nothing
		BlobSource::new(
			BlobStore::temp(),
			fwd_path!("empty"),
			BlobStat::of(b""),
		)
		.open_body()
		.await
		.unwrap()
		.unwrap()
		.into_bytes()
		.await
		.unwrap()
		.xpect_eq(Bytes::new());
	}

	/// An altered file reads every part but its last, whichever digest
	/// knows it, and a shortened one fails where it ends.
	#[beet_core::test]
	async fn an_altered_file_withholds_its_last_part() {
		let (store, path, source) = source().await;
		let by_cid = BlobSource::new(store.clone(), path.clone(), BlobStat {
			size: BODY.len() as u64,
			md5: None,
		})
		.with_part_size(10)
		.with_cid(Cid::raw(BODY));
		by_cid.clone().into_bytes().await.unwrap();
		let mut altered = BODY.to_vec();
		altered[0] = b'T';
		store.insert(&path, altered).await.unwrap();
		for source in [source.clone(), by_cid] {
			let mut parts = source.parts();
			for _ in 0..4 {
				parts.next().await.unwrap().xpect_some();
			}
			parts
				.next()
				.await
				.unwrap_err()
				.to_string()
				.xpect_contains("changed while it was read");
		}
		store.insert(&path, &BODY[..25]).await.unwrap();
		let mut parts = source.parts();
		parts.next().await.unwrap();
		parts.next().await.unwrap();
		parts
			.next()
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("ends at byte 25, not 43");
	}

	/// An empty file has no part, and is still the file described.
	#[beet_core::test]
	async fn an_empty_file_has_no_part() {
		let source = BlobSource::of_bytes(Bytes::new()).await.unwrap();
		source.parts().next().await.unwrap().xpect_none();
		source.md5().await.unwrap().xpect_eq(
			digest_ext::hex::<md5::Md5>(b"").as_str().xmap(SmolStr::new),
		);
	}

	/// A store taking a file whole refuses one over its limit unread, naming
	/// the path, its size and the store.
	#[beet_core::test]
	async fn a_whole_store_refuses_over_its_limit() {
		let (from, path, _) = source().await;
		let counting = CountingBlobStore::new(from);
		let source = BlobSource::new(
			BlobStore::new(counting.clone()),
			path.clone(),
			BlobStat::of(BODY),
		);
		let to = BlobStore::temp();
		let refusal = WholeFiles::up_to(42)
			.insert_from(&to, &path, source.clone())
			.await
			.unwrap_err()
			.to_string();
		refusal
			.as_str()
			.xpect_contains("`fox.txt` is 43")
			.xpect_contains("up to 42 bytes")
			.xpect_contains(&to.describe());
		counting.total_calls().xpect_eq(0);
		WholeFiles::up_to(43)
			.insert_from(&to, &path, source)
			.await
			.unwrap();
		to.get(&path)
			.await
			.unwrap()
			.xpect_eq(Bytes::from_static(BODY));
	}
}
