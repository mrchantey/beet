//! A blob on its way into a repo or out of one, never held where it is long.
use crate::prelude::*;
use beet_core::prelude::*;
use bytes::Bytes;
use core::ops::Range;

/// Where an upload reads its blob ([`PdsProvider::upload_blob`]). It names a
/// place rather than holding a stream, so it is opened again for each attempt
/// a refused credential costs, and a dry run remembers it without reading it.
#[derive(Debug, Clone)]
pub enum BlobOrigin {
	/// Bytes already in memory, ie a scene the compiler just wrote.
	Bytes(Bytes),
	/// A file in a store, read a part at a time.
	File(BlobSource),
	/// Another repo holding the blob, asked for it as it is read.
	Repo(Pds),
}

impl BlobOrigin {
	/// Open the blob `cid` from its start, checked as it is read.
	///
	/// ## Errors
	/// Errors with a [`BlobMissing`] when a repo it names holds no such blob.
	pub async fn open(&self, cid: &Cid) -> Result<BlobContent> {
		match self {
			Self::Bytes(bytes) => BlobContent::Body(bytes.clone().into()).xok(),
			Self::File(source) => {
				BlobContent::File(source.clone().with_cid(cid.clone())).xok()
			}
			Self::Repo(pds) => pds.open_blob(cid).await?.ok_or_else(|| {
				BlobMissing {
					repo: pds.describe(),
					cid: cid.clone(),
				}
				.into()
			}),
		}
	}
}

/// A repo, or the blob store beside a folder's tables, asked for a blob it
/// does not hold.
#[derive(Debug, Clone, thiserror::Error)]
#[error("{repo} holds no blob {}", cid.as_str())]
pub struct BlobMissing {
	/// The repo or store, as it describes itself.
	pub repo: String,
	/// The blob asked for.
	pub cid: Cid,
}

/// A blob opened to be read ([`PdsProvider::open_blob`]).
#[derive(Debug)]
pub enum BlobContent {
	/// A file in the store the repo keeps its blobs in, read by range and as
	/// many times as asked.
	File(BlobSource),
	/// The blob as it arrives, read once.
	Body(Body),
}

impl BlobContent {
	/// This content held to `cid`: reading it to its end is an error where it
	/// is anything else, raised before the last of it is handed over, so a
	/// store that shows a file only once it is whole never shows a wrong one.
	/// `repo` is who answered it, named by that error.
	pub(super) fn checked(self, repo: &str, cid: &Cid) -> Result<Self> {
		match self {
			Self::File(source) => Self::File(source.with_cid(cid.clone())),
			Self::Body(Body::Bytes(bytes)) => {
				Self::check(repo, cid, &Cid::new(cid.codec(), &bytes))?;
				Self::Body(Body::Bytes(bytes))
			}
			Self::Body(body) => {
				Self::Body(Self::check_stream(body, repo.into(), cid.clone()))
			}
		}
		.xok()
	}

	/// The error of `repo` answering content named `found` for the blob `cid`.
	fn check(repo: &str, cid: &Cid, found: &Cid) -> Result {
		if found != cid {
			bevybail!(
				"{repo} answered blob {cid} with bytes hashing to {found}"
			);
		}
		OK
	}

	/// `body`, each chunk handed over once the next has arrived, and the last
	/// once the whole is checked.
	#[cfg(feature = "std")]
	fn check_stream(body: Body, repo: SmolStr, cid: Cid) -> Body {
		struct Unchecked {
			body: Body,
			hasher: BlobHasher,
			held: Option<Bytes>,
		}
		let unchecked = Unchecked {
			body,
			hasher: default(),
			held: None,
		};
		Body::stream(beet_core::exports::futures_lite::stream::unfold(
			Some((unchecked, repo, cid)),
			|state| async move {
				let (mut unchecked, repo, cid) = state?;
				loop {
					match unchecked.body.next().await {
						Ok(Some(chunk)) if chunk.is_empty() => {}
						Ok(Some(chunk)) => {
							unchecked.hasher.update(&chunk);
							if let Some(held) = unchecked.held.replace(chunk) {
								let state = (unchecked, repo, cid);
								return Some((Ok(held), Some(state)));
							}
						}
						// nothing follows the last chunk, nor an error
						Ok(None) => {
							let found = unchecked.hasher.cid();
							return match Self::check(&repo, &cid, &found) {
								Ok(()) => {
									unchecked.held.map(|held| (Ok(held), None))
								}
								Err(err) => Some((Err(err), None)),
							};
						}
						Err(err) => return Some((Err(err), None)),
					}
				}
			},
		))
	}

	/// The stream as it is: a build with no clients meets none.
	#[cfg(not(feature = "std"))]
	fn check_stream(body: Body, _repo: SmolStr, _cid: Cid) -> Body { body }

	/// The whole blob in memory.
	pub async fn into_bytes(self) -> Result<Bytes> {
		match self {
			Self::File(source) => source.into_bytes().await,
			Self::Body(body) => body.into_bytes().await,
		}
	}

	/// The bytes of `range`, less where the blob ends first: a file read
	/// there, and one arriving read no further than the range's end.
	pub async fn into_range(self, range: Range<u64>) -> Result<Bytes> {
		match self {
			Self::File(source) => {
				source.store().get_range(source.path(), range).await
			}
			Self::Body(body) => body.into_range(range).await,
		}
	}

	/// The blob a chunk at a time.
	pub fn into_body(self) -> Body {
		match self {
			Self::File(source) => source.into_body(),
			Self::Body(body) => body,
		}
	}

	/// Read the blob to its end and keep none of it, which is an error where it
	/// is not what it is named.
	pub async fn read_through(self) -> Result {
		let mut body = self.into_body();
		while body.next().await?.is_some() {}
		OK
	}

	/// Write the blob at `path` in `store`, shown there only once it is whole
	/// and checked.
	pub async fn write(self, store: &BlobStore, path: &FwdPath) -> Result {
		match self {
			Self::File(source) => store.insert_from(path, source).await,
			Self::Body(body) => store.insert_body(path, body).await,
		}
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// A stream in chunks of `chunks`, held to the cid of `named`.
	fn checked(chunks: &[&'static str], named: &str) -> Body {
		let chunks = chunks
			.iter()
			.map(|chunk| Ok(Bytes::from_static(chunk.as_bytes())))
			.collect::<Vec<_>>();
		let body = Body::stream(
			beet_core::exports::futures_lite::stream::iter(chunks),
		);
		BlobContent::Body(body)
			.checked("a repo", &Cid::raw(named.as_bytes()))
			.unwrap()
			.into_body()
	}

	/// The right content passes however it is cut, and any other fails before
	/// its last chunk, so it never lands.
	#[beet_core::test]
	async fn withholds_the_end_of_an_altered_blob() {
		for chunks in [&["film"][..], &["", "fi", "", "lm"], &["f", "i", "lm"]]
		{
			checked(chunks, "film")
				.into_bytes()
				.await
				.unwrap()
				.xpect_eq(Bytes::from_static(b"film"));
		}
		checked(&[], "")
			.into_bytes()
			.await
			.unwrap()
			.xpect_eq(Bytes::new());

		let mut altered = checked(&["fi", "ln"], "film");
		altered
			.next()
			.await
			.unwrap()
			.unwrap()
			.as_ref()
			.xpect_eq(b"fi");
		altered
			.next()
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("a repo answered blob")
			.xpect_contains("hashing to");
		altered.next().await.unwrap().xpect_none();

		let store = BlobStore::temp();
		let path = fwd_path!("film.mp4");
		BlobContent::Body(checked(&["fi", "ln"], "film"))
			.write(&store, &path)
			.await
			.unwrap_err();
		store.exists(&path).await.unwrap().xpect_false();
	}
}
