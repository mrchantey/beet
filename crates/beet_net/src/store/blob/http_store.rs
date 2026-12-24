//! [`HttpStore`]: a store over http, the client half of a `{ServeBlobs}`
//! mount, the store protocol's.

use crate::prelude::*;
use beet_core::prelude::*;
use bytes::Bytes;
use core::ops::Range;

/// A store served over http by a `{ServeBlobs}` mount, the client half of
/// beet's one store protocol: a site's package store as its
/// `{ServePackage}` serves it, read by the browser process the site's page
/// boots and by a native process pulling the site into a terminal
/// (`beet --package=https://beetmania.beet.org/package --server=tui`), and
/// a device's store a host writes to.
///
/// | request | answer |
/// | --- | --- |
/// | `GET <path>` | the object, `ETag: "<version>"`; `404` for none |
/// | `GET <path>`, `Range: bytes=0-9` | `206`, those bytes, `Content-Range` naming the object's size |
/// | `HEAD <path>` | the same headers, no body |
/// | `GET <folder>?list` | the keys under `folder` as a json array, relative to it |
/// | `GET <record>?tree` | the folder record at `record` and every one beneath it, a [`StoreBatch`] by file name |
/// | `PUT <path>` | `204`, `ETag`, the body stored as is |
/// | `PUT <folder>?folder` | `204`, a [`StoreBatch`] written beneath `folder` |
/// | `DELETE <path>` | `204`; `404` for none |
/// | `DELETE <folder>?folder` | `204`, everything beneath `folder` removed |
///
/// A file moves a part at a time both ways: read by range, and written as one
/// `PUT` whose body streams, its `Content-Length` known, so a mount never
/// takes a transfer cut short for a whole file.
///
/// A conditional write rides its headers, `If-Match: "<version>"` or
/// `If-None-Match: *`, a failed one answering `412`, the
/// [`BlobConflict`] a caller retries on. Every key is fetched at
/// `{base}/{key}` through [`Request::send`], so an origin-relative base
/// (`http:package`) resolves against the page's origin in a browser and the
/// canonical loopback server natively. A miss is the mount's 404, so a
/// consumer distinguishes an absent file from a broken store.
///
/// A mount serves writes only where it is declared to (`{ServeBlobs{
/// write:true}}`): a site's package mount refuses them with `405`, so a process
/// on a remote package store keeps its edits in a [`StoreReplica`] rather than
/// writing back.
///
/// Compiles wherever `json` does, so the protocol is one declaration; a
/// request needs a transport (wasm's fetch api, or `ureq`/`reqwest`
/// natively) and errors naming that without one.
#[derive(Debug, Clone, Component, Reflect)]
#[reflect(Component)]
#[component(on_insert = BlobStore::on_insert::<Self>)]
pub struct HttpStore {
	/// The url the store is mounted at, absolute (`https://beet.org/package`)
	/// or origin-relative, a rooted path (`/sync`). As a url `http:sync`
	/// names the host `sync`; only the [`StoreUri`] `http:sync` is
	/// origin-relative.
	base: Url,
	/// Optional subfolder prefix for all keys.
	#[reflect(default)]
	subfolder: Option<FwdPath>,
}

impl HttpStore {
	/// The query flag that turns a mount request into a listing of the keys
	/// under its path, `GET /package/docs?list` answering `["a.md", "b/c.md"]`
	/// relative to `docs`: the `list` param `ServeBlobs` declares, which a
	/// strict mount refuses under any other name. A folder write's flag
	/// is [`StoreBatch::FOLDER_PARAM`].
	pub const LIST_PARAM: &'static str = "list";

	/// A browser takes a file whole, up to 64 MiB: two of three refuse a
	/// streamed request body, and the third sends one only over HTTP/2.
	#[cfg(target_arch = "wasm32")]
	const FILES: WholeFiles = WholeFiles::up_to(64 * 1024 * 1024);

	/// The query flag asking for a folder record of a repo laid out in the
	/// store with every one beneath it, in one answer: the `tree` param
	/// `ServeBlobs` declares.
	pub const TREE_PARAM: &'static str = "tree";

	/// A store mounted at `base`.
	pub fn new(base: impl Into<Url>) -> Self {
		Self {
			base: base.into().with_rooted(true),
			subfolder: None,
		}
	}

	/// The store an http [`StoreUri`] names: its origin (the page's own when
	/// absent) with the path prefix as the mount.
	pub fn from_uri(uri: &StoreUri) -> Result<Self> {
		let StoreUri::Http {
			origin,
			path_prefix,
		} = uri
		else {
			bevybail!("`{uri}` is not an http store");
		};
		let base = origin
			.as_deref()
			.map(Url::coerce)
			.unwrap_or(Url::ROOT)
			.with_rooted(true);
		Self::new(match path_prefix {
			Some(prefix) => push_segments(base, prefix),
			None => base,
		})
		.xok()
	}

	/// Set the subfolder prefix for all keys.
	pub fn with_subfolder(mut self, subfolder: impl Into<FwdPath>) -> Self {
		self.subfolder = Some(subfolder.into());
		self
	}

	/// The url `path` is fetched at: the base, the subfolder, then the key.
	fn url(&self, path: &FwdPath) -> Url {
		let root = match &self.subfolder {
			Some(subfolder) => push_segments(self.base.clone(), subfolder),
			None => self.base.clone(),
		};
		push_segments(root, path)
	}
}

/// What a mount says of an object without sending it.
struct ObjectHead {
	size: u64,
	/// The digest its etag is, where it is one.
	md5: Option<SmolStr>,
}

impl ObjectHead {
	/// The object at `url`, `None` for none: its first byte alone, whose
	/// `Content-Range` names the whole's size. A server that ignores the
	/// range sends the object, digested as it passes.
	async fn fetch(url: Url) -> Result<Option<Self>> {
		let response = Request::get(url)
			.with_header_raw("range", "bytes=0-0")
			.send()
			.await?;
		match response.status() {
			StatusCode::NOT_FOUND => return Ok(None),
			// no byte of an empty object is satisfiable
			StatusCode::RANGE_NOT_SATISFIABLE => {
				let BlobStat { size, md5 } = BlobStat::of(&[]);
				return Some(Self { size, md5 }).xok();
			}
			_ => {}
		}
		let mut response = response.into_result().await?;
		let headers = response.headers();
		let total = headers
			.first_raw("content-range")
			.and_then(|range| range.rsplit('/').next())
			.and_then(|total| total.parse::<u64>().ok());
		if let Some(size) = total {
			let md5 = headers
				.first_raw("etag")
				.map(parse_etag)
				.and_then(|version| version.md5());
			return Some(Self { size, md5 }).xok();
		}
		use md5::Digest;
		let mut hasher = md5::Md5::new();
		let mut size = 0;
		while let Some(chunk) = response.body.next().await? {
			hasher.update(&chunk);
			size += chunk.len() as u64;
		}
		let md5 = digest_ext::to_hex(hasher.finalize().as_slice());
		Some(Self {
			size,
			md5: Some(md5.into()),
		})
		.xok()
	}
}

/// `url` extended by every segment of `path`, so a key with a `/` lands as
/// its own segments rather than one escaped one.
fn push_segments(url: Url, path: &FwdPath) -> Url {
	path.segments()
		.into_iter()
		.fold(url, |url, segment| url.push(segment))
}

/// Send `request`, a non-2xx status becoming its [`HttpError`].
async fn send(request: Request) -> Result<Response> {
	request.send().await?.into_result().await?.xok()
}

/// Fetch `url`, a non-2xx status becoming its [`HttpError`].
async fn fetch(url: Url) -> Result<Response> { send(Request::get(url)).await }

/// The quoted etag of a version, the token a mount answers and a
/// conditional write names.
pub(crate) fn etag(version: &BlobVersion) -> String {
	format!("\"{}\"", version.as_str())
}

/// The version an `ETag` header names, its quotes and any weak prefix
/// dropped.
pub(crate) fn parse_etag(header: &str) -> BlobVersion {
	BlobVersion::new(header.trim().trim_start_matches("W/").trim_matches('"'))
}

/// `request` carrying `condition` as its headers.
fn with_condition(request: Request, condition: &BlobCondition) -> Request {
	match condition {
		BlobCondition::Any => request,
		BlobCondition::Absent => request.with_header_raw("if-none-match", "*"),
		BlobCondition::Matches(version) => {
			request.with_header_raw("if-match", &etag(version))
		}
	}
}

/// The answer to a conditional write: a `412` is the [`BlobConflict`] at
/// `path`, any other failure its [`HttpError`].
async fn conditional(request: Request, path: &FwdPath) -> Result<Response> {
	let response = request.send().await?;
	match response.status() {
		StatusCode::PRECONDITION_FAILED => Err(BlobConflict::error(path)),
		_ => response.into_result().await?.xok(),
	}
}

/// The version a write's answer names, else the digest of what was sent.
fn answered_version(response: &Response, body: &[u8]) -> BlobVersion {
	response
		.headers()
		.first_raw("etag")
		.map(parse_etag)
		.unwrap_or_else(|| BlobVersion::of(body))
}

impl StoreBackend for HttpStore {
	fn id(&self) -> &'static str { "http" }

	fn describe(&self) -> String { self.root_key().to_string() }

	fn region(&self) -> Option<String> { None }

	/// The mount answers its listing: an unreachable or unmounted one is a
	/// store that does not exist.
	fn store_exists(&self) -> SendBoxedFuture<Result<bool>> {
		let list = self.list();
		Box::pin(async move { list.await.is_ok().xok() })
	}

	/// A mount's store is the server's: there is nothing to create, only a
	/// mount to find, so creating one that does not answer is an error.
	fn store_create(&self) -> SendBoxedFuture<Result> {
		let exists = self.store_exists();
		let describe = self.describe();
		Box::pin(async move {
			match exists.await? {
				true => Ok(()),
				false => bevybail!("`{describe}` is no mount that answers"),
			}
		})
	}

	/// Everything beneath this store's subfolder, the mount itself staying.
	fn store_remove(&self) -> SendBoxedFuture<Result> {
		self.remove_folder(&FwdPath::default())
	}
}

impl BlobProvider for HttpStore {
	fn box_clone(&self) -> Box<dyn BlobProvider> { Box::new(self.clone()) }

	fn with_subfolder(&self, path: FwdPath) -> Box<dyn BlobProvider> {
		Box::new(HttpStore {
			base: self.base.clone(),
			subfolder: Some(match &self.subfolder {
				Some(existing) => existing.join(&path),
				None => path,
			}),
		})
	}

	fn base(&self) -> Box<dyn BlobProvider> {
		Box::new(HttpStore {
			base: self.base.clone(),
			subfolder: None,
		})
	}

	fn root_key(&self) -> SmolStr { format!("http:{}", self.base).into() }

	fn subfolder(&self) -> FwdPath {
		self.subfolder.clone().unwrap_or_default()
	}

	fn insert(&self, path: &FwdPath, body: Bytes) -> SendBoxedFuture<Result> {
		let request = Request::put(self.url(path))
			.with_body(body)
			.with_content_type(MediaType::from_path(path.as_str()));
		Box::pin(async move {
			send(request).await?;
			Ok(())
		})
	}

	/// One folder `PUT` of a postcard [`StoreBatch`], the mount writing
	/// every object.
	fn insert_many(
		&self,
		entries: Vec<(FwdPath, Bytes)>,
	) -> SendBoxedFuture<Result> {
		let url = self
			.url(&FwdPath::default())
			.with_flag(StoreBatch::FOLDER_PARAM);
		Box::pin(async move {
			let body = StoreBatch::new(entries).encode(MediaType::Postcard)?;
			send(
				Request::put(url)
					.with_header_raw("content-type", &body.content_type)
					.with_body(body.body),
			)
			.await?;
			Ok(())
		})
	}

	fn remove_folder(&self, path: &FwdPath) -> SendBoxedFuture<Result> {
		let url = self.url(path).with_flag(StoreBatch::FOLDER_PARAM);
		Box::pin(async move {
			send(Request::delete(url)).await?;
			Ok(())
		})
	}

	fn list(&self) -> SendBoxedFuture<Result<Vec<FwdPath>>> {
		let url = self.url(&FwdPath::default()).with_flag(Self::LIST_PARAM);
		Box::pin(async move { fetch(url).await?.json::<Vec<FwdPath>>().await })
	}

	fn get(&self, path: &FwdPath) -> SendBoxedFuture<Result<Bytes>> {
		let url = self.url(path);
		Box::pin(async move { fetch(url).await?.bytes().await })
	}

	/// One `PUT` whose body streams from the source under its known length.
	/// A source that fails or changed sends less than that, which no server
	/// takes for the file.
	fn insert_from(
		&self,
		path: &FwdPath,
		source: BlobSource,
	) -> SendBoxedFuture<Result> {
		cfg_if! {
			if #[cfg(target_arch = "wasm32")] {
				Self::FILES.insert_from(self, path, source)
			} else {
				let request = Request::put(self.url(path))
					.with_header::<header::ContentLength>(source.size())
					.with_content_type(MediaType::from_path(path.as_str()))
					.with_body(source.into_body());
				Box::pin(async move {
					send(request).await?;
					Ok(())
				})
			}
		}
	}

	/// A `Range` request. A server that ignores it sends the whole object,
	/// of which only the range is kept.
	fn get_range(
		&self,
		path: &FwdPath,
		range: Range<u64>,
	) -> SendBoxedFuture<Result<Bytes>> {
		if range.is_empty() {
			return Box::pin(async { Bytes::new().xok() });
		}
		let request = Request::get(self.url(path)).with_header_raw(
			"range",
			&format!("bytes={}-{}", range.start, range.end - 1),
		);
		Box::pin(async move {
			let response = request.send().await?;
			match response.status() {
				// it starts past the object's end
				StatusCode::RANGE_NOT_SATISFIABLE => Bytes::new().xok(),
				StatusCode::PARTIAL_CONTENT => response.bytes().await,
				_ => {
					let mut response = response.into_result().await?;
					let mut kept = bytes::BytesMut::new();
					let mut offset = 0;
					while offset < range.end
						&& let Some(chunk) = response.body.next().await?
					{
						let len = chunk.len() as u64;
						kept.extend_from_slice(&WholeFiles::cut(
							&chunk,
							range.start.saturating_sub(offset)
								..range.end - offset,
						));
						offset += len;
					}
					kept.freeze().xok()
				}
			}
		})
	}

	/// From the headers of its first byte: the size, and the digest a mount
	/// over a store keeping one names as its `ETag`. One naming none is read
	/// through, a part at a time.
	fn stat(
		&self,
		path: &FwdPath,
	) -> SendBoxedFuture<Result<Option<BlobStat>>> {
		let store = BlobStore::new(self.clone());
		let url = self.url(path);
		let path = path.clone();
		Box::pin(async move {
			let Some(ObjectHead { size, md5 }) = ObjectHead::fetch(url).await?
			else {
				return Ok(None);
			};
			let stat = BlobStat { size, md5 };
			let md5 = BlobSource::new(store, path, stat).md5().await?.xsome();
			Some(BlobStat { size, md5 }).xok()
		})
	}

	fn size(&self, path: &FwdPath) -> SendBoxedFuture<Result<Option<u64>>> {
		let url = self.url(path);
		Box::pin(async move {
			ObjectHead::fetch(url)
				.await?
				.map(|object| object.size)
				.xok()
		})
	}

	/// `None` too where what serves the store knows nothing of the flag, ie a
	/// bucket, which answers the one record as its bytes.
	fn get_folder_tree(
		&self,
		path: &FwdPath,
	) -> SendBoxedFuture<Result<Option<Vec<(FwdPath, Bytes)>>>> {
		let url = self.url(path).with_flag(Self::TREE_PARAM);
		Box::pin(async move {
			let response = Request::get(url).send().await?;
			if !response.status().is_ok()
				|| response.headers().get::<header::ContentType>().is_none_or(
					|media_type| !matches!(media_type, Ok(MediaType::Postcard)),
				) {
				return Ok(None);
			}
			StoreBatch::decode(
				&MediaType::Postcard.to_string(),
				&response.bytes().await?,
			)?
			.into_entries()
			.xsome()
			.xok()
		})
	}

	/// A fetch whose status answers: a 404 is absence, any other failure is
	/// the store's.
	fn exists(&self, path: &FwdPath) -> SendBoxedFuture<Result<bool>> {
		let url = self.url(path);
		Box::pin(async move {
			let response = Request::head(url).send().await?;
			match response.status() {
				StatusCode::NOT_FOUND => Ok(false),
				status if status.is_ok() => Ok(true),
				_ => Err(response.into_error().await.into()),
			}
		})
	}

	fn remove(&self, path: &FwdPath) -> SendBoxedFuture<Result> {
		let url = self.url(path);
		Box::pin(async move {
			send(Request::delete(url)).await?;
			Ok(())
		})
	}

	fn conditional_writes(&self) -> bool { true }

	fn get_versioned(
		&self,
		path: &FwdPath,
	) -> SendBoxedFuture<Result<Option<(Bytes, BlobVersion)>>> {
		let url = self.url(path);
		Box::pin(async move {
			let response = Request::get(url).send().await?;
			if response.status() == StatusCode::NOT_FOUND {
				return Ok(None);
			}
			let response = response.into_result().await?;
			let version = response.headers().first_raw("etag").map(parse_etag);
			let bytes = response.bytes().await?;
			let version = version.unwrap_or_else(|| BlobVersion::of(&bytes));
			Some((bytes, version)).xok()
		})
	}

	/// A `HEAD`, its `ETag` the version: absence is a `404` asked without a
	/// body, and only a mount keeping no versions sends the bytes after.
	fn version(
		&self,
		path: &FwdPath,
	) -> SendBoxedFuture<Result<Option<BlobVersion>>> {
		let url = self.url(path);
		Box::pin(async move {
			let response = Request::head(url.clone()).send().await?;
			if response.status() == StatusCode::NOT_FOUND {
				return Ok(None);
			}
			let response = response.into_result().await?;
			match response.headers().first_raw("etag").map(parse_etag) {
				Some(version) => Some(version).xok(),
				None => {
					Some(BlobVersion::of(&fetch(url).await?.bytes().await?))
						.xok()
				}
			}
		})
	}

	fn insert_if(
		&self,
		path: &FwdPath,
		body: Bytes,
		condition: BlobCondition,
	) -> SendBoxedFuture<Result<BlobVersion>> {
		let request = with_condition(
			Request::put(self.url(path))
				.with_body(body.clone())
				.with_content_type(MediaType::from_path(path.as_str())),
			&condition,
		);
		let path = path.clone();
		Box::pin(async move {
			let response = conditional(request, &path).await?;
			answered_version(&response, &body).xok()
		})
	}

	fn remove_if(
		&self,
		path: &FwdPath,
		condition: BlobCondition,
	) -> SendBoxedFuture<Result> {
		let request =
			with_condition(Request::delete(self.url(path)), &condition);
		let path = path.clone();
		Box::pin(async move {
			let response = request.send().await?;
			match response.status() {
				StatusCode::PRECONDITION_FAILED => {
					Err(BlobConflict::error(&path))
				}
				// removing a missing object under no condition succeeds
				StatusCode::NOT_FOUND if condition == BlobCondition::Any => {
					Ok(())
				}
				_ => {
					response.into_result().await?;
					Ok(())
				}
			}
		})
	}

	/// The url a key is served at, absolute only: an origin-relative mount
	/// has no public url of its own, so a consumer streams the bytes instead.
	fn public_url(
		&self,
		path: &FwdPath,
	) -> SendBoxedFuture<Result<Option<String>>> {
		let url = self.url(path);
		Box::pin(async move {
			url.authority().is_some().then(|| url.to_string()).xok()
		})
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// Keys land below the mount and the subfolder, each segment its own.
	#[beet_core::test]
	fn builds_key_urls() {
		HttpStore::from_uri(
			&StoreUri::parse("https://beetmania.beet.org/package").unwrap(),
		)
		.unwrap()
		.with_subfolder(fwd_path!("docs"))
		.url(&fwd_path!("a/b.md"))
		.to_string()
		.xpect_eq("https://beetmania.beet.org/package/docs/a/b.md");
		// an origin-relative mount is a rooted path, resolved by the transport
		HttpStore::from_uri(&StoreUri::parse("http:package").unwrap())
			.unwrap()
			.url(&fwd_path!("main.bsx"))
			.to_string()
			.xpect_eq("/package/main.bsx");
		HttpStore::from_uri(&StoreUri::parse("http").unwrap())
			.unwrap()
			.url(&fwd_path!("main.bsx"))
			.to_string()
			.xpect_eq("/main.bsx");
		// a declared base is a url: origin-relative as a rooted path, while
		// `http:sync` names the host `sync`, a fetch no origin answers
		HttpStore::new(Url::parse("/sync").unwrap())
			.url(&fwd_path!("@root.json"))
			.to_string()
			.xpect_eq("/sync/@root.json");
		Url::parse("http:sync")
			.unwrap()
			.authority()
			.xpect_eq(Some("sync"));
	}
}
