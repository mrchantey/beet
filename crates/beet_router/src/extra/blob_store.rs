//! Serving a path from a [`BlobStore`] with static-host conventions, the
//! primitive behind [`ServeBlobs`](crate::prelude::ServeBlobs).

use beet_core::prelude::*;
use beet_net::prelude::*;

/// What a request reads of a file: all of it, one range, or its headers alone.
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct BlobRead {
	/// A `HEAD`, which is told the file's length and type and reads none of it.
	head: bool,
	/// The part a media element seeking into the file asks for.
	range: Option<header::ByteRange>,
}

impl BlobRead {
	/// The longest file answered from memory, and the part of a longer one
	/// held at once as it streams: what each request costs however long its
	/// file is, or its client takes.
	const PART_SIZE: u64 = Body::MAX_BUFFER_SIZE as u64;

	/// What `request` asks of the file it names.
	pub fn of(request: &RequestParts) -> Self {
		let head = *request.method() == HttpMethod::Head;
		Self {
			head,
			range: request
				.headers
				.get::<header::Range>()
				.and_then(Result::ok)
				// a range means nothing to a HEAD
				.filter(|_| !head),
		}
	}

	/// This read of the file at `path`, `None` where there is none: a range
	/// of it where one is asked for, and the object's version as its `ETag`,
	/// which a conditional write names, where the store keeps versions.
	pub async fn respond(
		self,
		store: &BlobStore,
		path: &FwdPath,
	) -> Result<Option<Response>> {
		let Some(size) = store.size(path).await? else {
			return Ok(None);
		};
		let response = Response::ok()
			.with_content_type(path.media_type().unwrap_or(MediaType::Bytes));
		let with_version = |response: Response, version: &BlobVersion| {
			response.with_header("etag", &format!("\"{}\"", version.as_str()))
		};
		// 1. a short file is one read, which its version came with
		if !self.head && size <= Self::PART_SIZE {
			return match store.conditional_writes() {
				true => {
					store.get_versioned(path).await?.map(|(bytes, version)| {
						with_version(response, &version).with_body(bytes)
					})
				}
				false => response.with_body(store.get(path).await?).xsome(),
			}
			.map(|response| response.with_range(self.range))
			.xok();
		}
		// 2. the version is asked before the file is read, so it is never
		// newer than what is sent: a write made on it conflicts instead of
		// erasing a change its author was not shown
		let version = match store.conditional_writes() {
			true => match store.version(path).await? {
				Some(version) => Some(version),
				None => return Ok(None),
			},
			false => None,
		};
		let response = match &version {
			Some(version) => with_version(response, version),
			None => response,
		};
		if self.head {
			return response
				.with_range(None)
				.with_header("content-length", &size.to_string())
				.xsome()
				.xok();
		}
		// 3. a long one streams, checked as it passes where its version is
		// its digest
		let stat = BlobStat {
			size,
			md5: version.and_then(|version| version.md5()),
		};
		let source = BlobSource::new(store.clone(), path.clone(), stat)
			.with_part_size(Self::PART_SIZE);
		response
			.with_range_of(self.range, size, |part| {
				source.into_range_body(part)
			})
			.xsome()
			.xok()
	}

	/// This read of a blob a repo holds, answered as `media_type`: a range of
	/// one kept in a store, the whole of one that only passes through.
	#[cfg(feature = "std")]
	pub fn respond_blob(
		self,
		content: BlobContent,
		media_type: MediaType,
	) -> Response {
		let response = Response::ok().with_content_type(media_type);
		match content {
			BlobContent::File(source) if self.head => response
				.with_range(None)
				.with_header("content-length", &source.size().to_string()),
			_ if self.head => response,
			BlobContent::File(source) => {
				let source = source.with_part_size(Self::PART_SIZE);
				let size = source.size();
				response.with_range_of(self.range, size, |part| {
					source.into_range_body(part)
				})
			}
			BlobContent::Body(body) => response.with_body(body),
		}
	}
}

/// Serves a single path from a [`BlobStore`] using static-host conventions:
/// - extensioned path + a store public URL → permanent redirect
/// - extensioned path, no public URL → the file (mime from extension)
/// - extensionless path → `<path>/index.html` as HTML where it exists,
///   else the extensionless file itself (a blob an emulated PDS keeps by cid)
///
/// A file is answered as `read` asks, a long one streamed ([`BlobRead`]).
pub(crate) async fn serve_blob(
	store: &BlobStore,
	path: &FwdPath,
	read: BlobRead,
) -> Result<Response> {
	let missing = || -> BevyError {
		HttpError::new(StatusCode::NOT_FOUND, format!("no file at `{path}`"))
			.into()
	};
	if path.extension().is_some() {
		if let Some(url) = store.public_url(path).await? {
			return Response::permanent_redirect(url).xok();
		}
		return read.respond(store, path).await?.ok_or_else(missing);
	}
	// a folder's `index.html`, the static-host fallback, else the extensionless
	// file itself, ie a blob an emulated PDS keeps by cid
	let index = path.join(&fwd_path!("index.html"));
	if let Some(response) = read.respond(store, &index).await? {
		return response.xok();
	}
	read.respond(store, path).await?.ok_or_else(missing)
}

// the tests serve from a temp fs-backed store (std-only).
#[cfg(all(test, feature = "std"))]
mod test {
	use super::*;

	/// An extensionless file is served as itself where no `index.html` sits
	/// beneath it, as a blob of an emulated PDS is, and a folder with
	/// neither answers 404.
	#[beet_core::test]
	async fn serves_an_extensionless_file() {
		let store = BlobStore::temp();
		store
			.insert(&fwd_path!("blobs/bafkreiexample"), "bytes")
			.await
			.unwrap();
		serve_blob(&store, &fwd_path!("blobs/bafkreiexample"), default())
			.await
			.unwrap()
			.unwrap_str()
			.await
			.xpect_eq("bytes");
		serve_blob(&store, &fwd_path!("missing"), default())
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("no file at `missing`");
	}

	#[beet_core::test]
	async fn serve_blob_streams_file() {
		let store = BlobStore::temp();
		store
			.insert(&fwd_path!("style.css"), "body { color: red; }")
			.await
			.unwrap();
		serve_blob(&store, &fwd_path!("style.css"), default())
			.await
			.unwrap()
			.text()
			.await
			.unwrap()
			.xpect_eq("body { color: red; }");
	}

	#[beet_core::test]
	async fn serve_blob_appends_index_html() {
		let store = BlobStore::temp();
		store
			.insert(&fwd_path!("docs/index.html"), "<h1>Hello</h1>")
			.await
			.unwrap();
		serve_blob(&store, &fwd_path!("docs"), default())
			.await
			.unwrap()
			.text()
			.await
			.unwrap()
			.xpect_eq("<h1>Hello</h1>");
	}
}
