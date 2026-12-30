//! [`R2LocalStore`]: an R2 bucket of a local `wrangler dev`.

use crate::prelude::*;
use beet_core::prelude::*;
use bytes::Bytes;
use core::ops::Range;

/// An R2 bucket of a local `wrangler dev`, read and written through the dev
/// server's local explorer api, so a process outside the Worker fills the
/// bucket the Worker reads through its binding. The local counterpart of
/// `S3Store::r2`, since no local bucket answers R2's S3 api.
///
/// An object's etag is its MD5 digest, so a mirror ([`BlobSync`]) diffs from
/// the listing alone.
///
/// ```no_run
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// # async_ext::block_on(async {
/// let store = BlobStore::new(R2LocalStore::new(
/// 	Url::parse("http://localhost:8787")?,
/// 	"beetmania-site",
/// ));
/// store.insert(&fwd_path!("index.html"), "<h1>Beetmania</h1>").await?;
/// # Ok::<_, BevyError>(())
/// # })
/// # .unwrap();
/// ```
///
/// ## Large files
/// The explorer api takes a file whole, up to 100 MiB, and a longer one is
/// refused by name.
#[derive(Debug, Clone)]
pub struct R2LocalStore {
	/// The dev server, ie `http://localhost:8787`.
	origin: Url,
	/// The bucket's name, as the Worker's `r2_buckets` declares it.
	bucket: SmolStr,
	/// Optional subfolder prefix for all keys.
	subfolder: Option<FwdPath>,
}

impl R2LocalStore {
	/// The explorer api's path on a dev server.
	pub const API: &'static str = "/cdn-cgi/local/explorer/api";

	/// The longest file the explorer api takes, 100 MiB, the largest body a
	/// Worker's own request takes.
	pub const MAX_FILE: u64 = 100 * 1024 * 1024;

	const FILES: WholeFiles = WholeFiles::up_to(Self::MAX_FILE);

	/// The bucket `bucket` of the dev server at `origin`.
	pub fn new(origin: Url, bucket: impl Into<SmolStr>) -> Self {
		Self {
			origin,
			bucket: bucket.into(),
			subfolder: None,
		}
	}

	/// The url listing the dev server's buckets, which answers once the
	/// server is ready.
	pub fn buckets_url(origin: &Url) -> Url {
		Url::split_path(Self::API)
			.into_iter()
			.chain(["r2".into(), "buckets".into()])
			.fold(
				origin.clone().with_path(Vec::new()).with_rooted(true),
				Url::push,
			)
	}

	/// The url of this bucket's objects.
	fn objects_url(&self) -> Url {
		Self::buckets_url(&self.origin)
			.push(self.bucket.clone())
			.push("objects")
	}

	/// The key `path` is stored under, the subfolder prefixed.
	fn key(&self, path: &FwdPath) -> FwdPath {
		match &self.subfolder {
			Some(subfolder) => subfolder.join(path),
			None => path.clone(),
		}
	}

	/// The url of the object at `path`, its key one segment as the api
	/// takes it, every `/` escaped.
	fn object_url(&self, path: &FwdPath) -> Url {
		self.objects_url().push(self.key(path).to_string())
	}

	/// Every object under the subfolder with its stat, a page at a time.
	async fn list_objects(&self) -> Result<Vec<(FwdPath, BlobStat)>> {
		let prefix = self
			.subfolder
			.as_ref()
			.map(|subfolder| format!("{subfolder}/"))
			.unwrap_or_default();
		let mut objects = Vec::new();
		let mut cursor: Option<SmolStr> = None;
		loop {
			let url = self.objects_url().with_param("prefix", prefix.as_str());
			let url = match &cursor {
				Some(cursor) => url.with_param("cursor", cursor.as_str()),
				None => url,
			};
			let page = Request::get(url)
				.send()
				.await?
				.into_result()
				.await?
				.json::<Envelope<Vec<ExplorerObject>>>()
				.await?;
			for object in page.result.unwrap_or_default() {
				let key =
					object.key.strip_prefix(&prefix).ok_or_else(|| {
						bevyhow!("listed `{}` outside `{prefix}`", object.key)
					})?;
				objects.push((FwdPath::new(key)?, object.stat()));
			}
			cursor = page.result_info.and_then(|info| info.cursor);
			if cursor.is_none() {
				return objects.xok();
			}
		}
	}

	/// The object's metadata, `None` where there is none.
	async fn head(url: Url) -> Result<Option<BlobStat>> {
		let response = Request::get(url)
			.with_header_raw("cf-metadata-only", "true")
			.send()
			.await?;
		match response.status() {
			StatusCode::NOT_FOUND => Ok(None),
			_ => response
				.into_result()
				.await?
				.json::<Envelope<ExplorerObject>>()
				.await?
				.result
				.map(|object| object.stat())
				.xok(),
		}
	}
}

/// The api's answer, Cloudflare's v4 envelope.
#[derive(Deserialize)]
struct Envelope<T> {
	result: Option<T>,
	result_info: Option<ListInfo>,
}

/// A listing's continuation, absent on its last page.
#[derive(Deserialize)]
struct ListInfo {
	cursor: Option<SmolStr>,
}

/// One object as the api describes it.
#[derive(Deserialize)]
struct ExplorerObject {
	key: SmolStr,
	etag: SmolStr,
	size: u64,
}

impl ExplorerObject {
	fn stat(self) -> BlobStat {
		BlobStat {
			size: self.size,
			md5: Some(self.etag),
		}
	}
}

impl StoreBackend for R2LocalStore {
	fn id(&self) -> &'static str { "r2-local" }

	fn describe(&self) -> String { self.root_key().to_string() }

	fn region(&self) -> Option<String> { None }

	/// The dev server lists the bucket, which it binds before it is ready.
	fn store_exists(&self) -> SendBoxedFuture<Result<bool>> {
		let url = Self::buckets_url(&self.origin);
		let bucket = self.bucket.clone();
		Box::pin(async move {
			Request::get(url)
				.send()
				.await?
				.into_result()
				.await?
				.json::<Envelope<BucketList>>()
				.await?
				.result
				.is_some_and(|list| {
					list.buckets.iter().any(|found| found.name == bucket)
				})
				.xok()
		})
	}

	fn store_create(&self) -> SendBoxedFuture<Result> {
		let err = self.unmanaged();
		Box::pin(async move { Err(err) })
	}

	fn store_remove(&self) -> SendBoxedFuture<Result> {
		let err = self.unmanaged();
		Box::pin(async move { Err(err) })
	}
}

impl R2LocalStore {
	/// A local bucket is the Worker's binding: `wrangler dev` makes it.
	fn unmanaged(&self) -> BevyError {
		bevyhow!(
			"`{}` is bound by `wrangler dev`, which creates and keeps it",
			self.root_key()
		)
	}
}

/// The buckets a dev server binds.
#[derive(Deserialize)]
struct BucketList {
	buckets: Vec<BucketName>,
}

#[derive(Deserialize)]
struct BucketName {
	name: SmolStr,
}

impl BlobProvider for R2LocalStore {
	fn box_clone(&self) -> Box<dyn BlobProvider> { Box::new(self.clone()) }

	fn with_subfolder(&self, path: FwdPath) -> Box<dyn BlobProvider> {
		Box::new(Self {
			subfolder: Some(self.key(&path)),
			..self.clone()
		})
	}

	fn base(&self) -> Box<dyn BlobProvider> {
		Box::new(Self {
			subfolder: None,
			..self.clone()
		})
	}

	fn root_key(&self) -> SmolStr {
		format!("r2-local:{}@{}", self.bucket, self.origin).into()
	}

	fn subfolder(&self) -> FwdPath {
		self.subfolder.clone().unwrap_or_default()
	}

	fn insert(&self, path: &FwdPath, body: Bytes) -> SendBoxedFuture<Result> {
		let url = self.object_url(path);
		Box::pin(async move {
			Request::put(url)
				.with_body(body)
				.send()
				.await?
				.into_result()
				.await?;
			Ok(())
		})
	}

	fn list(&self) -> SendBoxedFuture<Result<Vec<FwdPath>>> {
		let this = self.clone();
		Box::pin(async move {
			this.list_objects()
				.await?
				.into_iter()
				.map(|(path, _)| path)
				.collect::<Vec<_>>()
				.xok()
		})
	}

	fn get(&self, path: &FwdPath) -> SendBoxedFuture<Result<Bytes>> {
		let url = self.object_url(path);
		Box::pin(async move {
			Request::get(url)
				.send()
				.await?
				.into_result()
				.await?
				.bytes()
				.await
		})
	}

	/// One `PUT`: the explorer api has no upload in parts.
	fn insert_from(
		&self,
		path: &FwdPath,
		source: BlobSource,
	) -> SendBoxedFuture<Result> {
		Self::FILES.insert_from(self, path, source)
	}

	fn get_range(
		&self,
		path: &FwdPath,
		range: Range<u64>,
	) -> SendBoxedFuture<Result<Bytes>> {
		Self::FILES.get_range(self, path, range)
	}

	fn exists(&self, path: &FwdPath) -> SendBoxedFuture<Result<bool>> {
		let url = self.object_url(path);
		Box::pin(async move { Self::head(url).await?.is_some().xok() })
	}

	/// Removing an absent object is no error, as on R2.
	fn remove(&self, path: &FwdPath) -> SendBoxedFuture<Result> {
		let url = self.object_url(path);
		Box::pin(async move {
			let response = Request::delete(url).send().await?;
			match response.status() {
				StatusCode::NOT_FOUND => Ok(()),
				_ => response.into_result().await.map(|_| ())?.xok(),
			}
		})
	}

	/// The object's metadata alone, never its bytes.
	fn stat(
		&self,
		path: &FwdPath,
	) -> SendBoxedFuture<Result<Option<BlobStat>>> {
		let url = self.object_url(path);
		Box::pin(Self::head(url))
	}

	/// The listing carries each object's size and etag.
	fn list_stats(&self) -> SendBoxedFuture<Result<Vec<(FwdPath, BlobStat)>>> {
		let this = self.clone();
		Box::pin(async move { this.list_objects().await })
	}

	/// None: a local bucket serves only through the Worker's binding.
	fn public_url(
		&self,
		_path: &FwdPath,
	) -> SendBoxedFuture<Result<Option<String>>> {
		Box::pin(async { Ok(None) })
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// A key's `/` is escaped into one segment, as the explorer api routes
	/// an object by one, and the subfolder prefixes it.
	#[beet_core::test]
	fn addresses_an_object() {
		let store = R2LocalStore::new(
			Url::parse("http://localhost:8787").unwrap(),
			"beetmania-site",
		);
		store
			.object_url(&fwd_path!("records/a/b.cbor"))
			.to_string()
			.xpect_eq(
				"http://localhost:8787/cdn-cgi/local/explorer/api/r2/buckets/beetmania-site/objects/records%2Fa%2Fb.cbor",
			);
		R2LocalStore {
			subfolder: Some(fwd_path!("blobs")),
			..store
		}
		.object_url(&fwd_path!("x"))
		.to_string()
		.xpect_ends_with("/objects/blobs%2Fx");
	}
}
