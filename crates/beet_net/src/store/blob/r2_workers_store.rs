use crate::prelude::*;
use beet_core::prelude::*;
use bytes::Bytes;
use core::ops::Range;
use send_wrapper::SendWrapper;

/// A store provider backed by a Cloudflare R2 bucket through the Worker runtime's
/// R2 binding.
///
/// Unlike [`S3Store`], which reaches R2 over the S3-compatible HTTP API, this
/// reads through the in-isolate binding (`env.bucket(..)`), so no credentials or
/// network round-trip to the S3 endpoint are needed: the deployed Worker streams
/// the site straight from R2. The live [`worker::Bucket`] is resolved per call
/// from the ambient [`worker::Env`] stashed in [`WorkerEnv::set`] at the top of
/// the `fetch` handler, mirroring how [`IndexedDbStore`] resolves the ambient
/// IndexedDB from `window`.
///
/// Every async method runs inside a [`SendWrapper`] since the underlying
/// `worker::Bucket` JS handles are `!Send`; the Worker runtime is single-threaded
/// so this never actually crosses a thread.
///
/// ## Large files
/// A file is held whole to be written, up to 32 MiB, and a longer one refused
/// by name. It is read a part at a time.
#[derive(Debug, Clone, Component, Reflect)]
#[reflect(Component)]
#[component(on_insert = BlobStore::on_insert::<Self>)]
pub struct R2WorkersStore {
	/// The R2 binding name, as declared in `wrangler.toml`.
	binding: SmolStr,
	/// Optional subfolder prefix for all keys, absent from markup that
	/// names only the binding.
	#[reflect(default)]
	subfolder: Option<FwdPath>,
}

impl R2WorkersStore {
	/// A file is taken whole up to 32 MiB, a quarter of an isolate's memory.
	const FILES: WholeFiles = WholeFiles::up_to(32 * 1024 * 1024);

	/// Creates a new R2-binding-backed store provider for the given binding name.
	pub fn new(binding: impl Into<SmolStr>) -> Self {
		Self {
			binding: binding.into(),
			subfolder: None,
		}
	}

	/// The store an `r2://` [`StoreUri`] names, erroring on any other kind: the
	/// binding is the uri's name, a `path_prefix` roots the store inside the
	/// bucket.
	pub fn from_uri(uri: &StoreUri) -> Result<Self> {
		let StoreUri::R2 { name, path_prefix } = uri else {
			bevybail!("store `{uri}` is not an r2:// binding");
		};
		match path_prefix {
			Some(path_prefix) => {
				Self::new(name.clone()).with_subfolder(path_prefix.clone())
			}
			None => Self::new(name.clone()),
		}
		.xok()
	}

	/// Set the subfolder prefix for all keys.
	pub fn with_subfolder(mut self, subfolder: impl Into<FwdPath>) -> Self {
		self.subfolder = Some(subfolder.into());
		self
	}

	/// Prefix `path` with this store's subfolder, yielding the full object key.
	fn effective_key(&self, path: &FwdPath) -> String {
		match &self.subfolder {
			Some(sub) => format!("{}/{}", sub, path),
			None => path.to_string(),
		}
	}

	/// Resolve the live [`worker::Bucket`] from the ambient [`worker::Env`].
	fn bucket(&self) -> Result<worker::Bucket> {
		WorkerEnv::with(|env| {
			env.bucket(&self.binding)
				.map_err(|err| bevyhow!("R2 binding `{}`: {err}", self.binding))
		})
	}
}

impl StoreBackend for R2WorkersStore {
	fn id(&self) -> &'static str { "r2_workers" }

	fn describe(&self) -> String { self.root_key().to_string() }

	fn region(&self) -> Option<String> { None }

	fn store_exists(&self) -> SendBoxedFuture<Result<bool>> {
		// a binding either resolves or it does not; resolving is the existence check.
		let exists = self.bucket().is_ok();
		Box::pin(SendWrapper::new(async move { exists.xok() }))
	}

	fn store_create(&self) -> SendBoxedFuture<Result> {
		// R2 buckets are provisioned out-of-band (wrangler / dashboard); the binding
		// is the bucket, so creation is a no-op here.
		Box::pin(SendWrapper::new(async move { ().xok() }))
	}

	fn store_remove(&self) -> SendBoxedFuture<Result> {
		Box::pin(SendWrapper::new(async move {
			bevybail!("R2WorkersStore does not support removing the bucket")
		}))
	}
}

impl BlobProvider for R2WorkersStore {
	fn box_clone(&self) -> Box<dyn BlobProvider> { Box::new(self.clone()) }

	fn with_subfolder(&self, path: FwdPath) -> Box<dyn BlobProvider> {
		Box::new(R2WorkersStore {
			binding: self.binding.clone(),
			subfolder: Some(match &self.subfolder {
				Some(existing) => existing.join(&path),
				None => path,
			}),
		})
	}

	fn base(&self) -> Box<dyn BlobProvider> {
		Box::new(R2WorkersStore {
			subfolder: None,
			..self.clone()
		})
	}

	fn root_key(&self) -> SmolStr {
		format!("r2_workers:{}", self.binding).into()
	}

	fn subfolder(&self) -> FwdPath {
		self.subfolder.clone().unwrap_or_default()
	}

	fn insert(&self, path: &FwdPath, body: Bytes) -> SendBoxedFuture<Result> {
		let bucket = self.bucket();
		let key = self.effective_key(path);
		Box::pin(SendWrapper::new(async move {
			bucket?.put(key, body.to_vec()).execute().await?;
			().xok()
		}))
	}

	/// One put of the whole body.
	fn insert_from(
		&self,
		path: &FwdPath,
		source: BlobSource,
	) -> SendBoxedFuture<Result> {
		Self::FILES.insert_from(self, path, source)
	}

	/// The binding's ranged get, the rest of the object left in the bucket.
	fn get_range(
		&self,
		path: &FwdPath,
		range: Range<u64>,
	) -> SendBoxedFuture<Result<Bytes>> {
		let bucket = self.bucket();
		let key = self.effective_key(path);
		Box::pin(SendWrapper::new(async move {
			let bucket = bucket?;
			// R2 refuses a range outside the object, so its size cuts it
			let size = bucket
				.head(key.clone())
				.await?
				.ok_or_else(|| BlobStore::not_found(&key))?
				.size();
			let end = range.end.min(size);
			if range.start >= end {
				return Bytes::new().xok();
			}
			let object = bucket
				.get(&key)
				.range(worker::Range::OffsetWithLength {
					offset: range.start,
					length: end - range.start,
				})
				.execute()
				.await?
				.ok_or_else(|| BlobStore::not_found(&key))?;
			let body = object
				.body()
				.ok_or_else(|| bevyhow!("Object has no body: {key}"))?;
			Bytes::from(body.bytes().await?).xok()
		}))
	}

	fn exists(&self, path: &FwdPath) -> SendBoxedFuture<Result<bool>> {
		let bucket = self.bucket();
		let key = self.effective_key(path);
		Box::pin(SendWrapper::new(async move {
			bucket?.head(key).await?.is_some().xok()
		}))
	}

	/// The size R2 keeps beside the object, none of it read.
	fn size(&self, path: &FwdPath) -> SendBoxedFuture<Result<Option<u64>>> {
		let bucket = self.bucket();
		let key = self.effective_key(path);
		Box::pin(SendWrapper::new(async move {
			bucket?.head(key).await?.map(|object| object.size()).xok()
		}))
	}

	fn list(&self) -> SendBoxedFuture<Result<Vec<FwdPath>>> {
		let bucket = self.bucket();
		let prefix = self.subfolder.as_ref().map(|sub| format!("{sub}/"));
		Box::pin(SendWrapper::new(async move {
			let bucket = bucket?;
			let mut paths = Vec::new();
			let mut cursor = None;
			// page through every object, stripping the subfolder prefix off each key.
			loop {
				let mut req = bucket.list();
				if let Some(prefix) = &prefix {
					req = req.prefix(prefix.clone());
				}
				if let Some(cursor) = &cursor {
					req = req.cursor(cursor);
				}
				let objects = req.execute().await?;
				for path in objects.objects().into_iter().filter_map(|object| {
					let key = object.key();
					let rel = match &prefix {
						Some(prefix) => key.strip_prefix(prefix.as_str())?,
						None => &key,
					};
					Some(FwdPath::new(rel))
				}) {
					paths.push(path?);
				}
				match objects.truncated() {
					true => cursor = objects.cursor(),
					false => break,
				}
				if cursor.is_none() {
					break;
				}
			}
			paths.xok()
		}))
	}

	fn get(&self, path: &FwdPath) -> SendBoxedFuture<Result<Bytes>> {
		let bucket = self.bucket();
		let key = self.effective_key(path);
		Box::pin(SendWrapper::new(async move {
			let object = bucket?
				.get(&key)
				.execute()
				.await?
				.ok_or_else(|| BlobStore::not_found(&key))?;
			let body = object
				.body()
				.ok_or_else(|| bevyhow!("Object has no body: {key}"))?;
			Bytes::from(body.bytes().await?).xok()
		}))
	}

	fn remove(&self, path: &FwdPath) -> SendBoxedFuture<Result> {
		let bucket = self.bucket();
		let key = self.effective_key(path);
		Box::pin(SendWrapper::new(async move {
			bucket?.delete(key).await?;
			().xok()
		}))
	}

	fn conditional_writes(&self) -> bool { true }

	/// The etag the binding's `head` answers, the object left in the bucket.
	fn version(
		&self,
		path: &FwdPath,
	) -> SendBoxedFuture<Result<Option<BlobVersion>>> {
		let bucket = self.bucket();
		let key = self.effective_key(path);
		Box::pin(SendWrapper::new(async move {
			bucket?
				.head(key)
				.await?
				.map(|object| BlobVersion::new(object.etag()))
				.xok()
		}))
	}

	/// The object and its etag, the version the binding's conditional put
	/// compares.
	fn get_versioned(
		&self,
		path: &FwdPath,
	) -> SendBoxedFuture<Result<Option<(Bytes, BlobVersion)>>> {
		let bucket = self.bucket();
		let key = self.effective_key(path);
		Box::pin(SendWrapper::new(async move {
			let Some(object) = bucket?.get(&key).execute().await? else {
				return None.xok();
			};
			let version = BlobVersion::new(object.etag());
			let body = object
				.body()
				.ok_or_else(|| bevyhow!("Object has no body: {key}"))?;
			Some((Bytes::from(body.bytes().await?), version)).xok()
		}))
	}

	/// The binding's put with `onlyIf`: `etagMatches` for a version and
	/// `etagDoesNotMatch: "*"` for absence, R2 answering no object when the
	/// condition fails.
	fn insert_if(
		&self,
		path: &FwdPath,
		body: Bytes,
		condition: BlobCondition,
	) -> SendBoxedFuture<Result<BlobVersion>> {
		let bucket = self.bucket();
		let key = self.effective_key(path);
		let path = path.clone();
		Box::pin(SendWrapper::new(async move {
			let bucket = bucket?;
			let put = bucket.put(key, body.to_vec());
			let put = match condition {
				BlobCondition::Any => put,
				BlobCondition::Absent => put.only_if(worker::Conditional {
					etag_does_not_match: Some("*".into()),
					..Default::default()
				}),
				BlobCondition::Matches(version) => {
					put.only_if(worker::Conditional {
						etag_matches: Some(version.as_str().into()),
						..Default::default()
					})
				}
			};
			match put.execute().await? {
				Some(object) => BlobVersion::new(object.etag()).xok(),
				None => Err(BlobConflict::error(&path)),
			}
		}))
	}

	/// The binding has no conditional delete, so a version is compared on a
	/// `head` and then deleted: a write landing between the two is removed
	/// with it, the one conditional write this store cannot make atomic.
	fn remove_if(
		&self,
		path: &FwdPath,
		condition: BlobCondition,
	) -> SendBoxedFuture<Result> {
		let bucket = self.bucket();
		let key = self.effective_key(path);
		let path = path.clone();
		Box::pin(SendWrapper::new(async move {
			let bucket = bucket?;
			let found = bucket
				.head(key.clone())
				.await?
				.map(|object| BlobVersion::new(object.etag()));
			BlobConflict::check(&condition, &path, found.as_ref())?;
			if found.is_some() {
				bucket.delete(key).await?;
			}
			Ok(())
		}))
	}

	fn public_url(
		&self,
		_path: &FwdPath,
	) -> SendBoxedFuture<Result<Option<String>>> {
		// no public URL: the Worker streams the object through the binding rather
		// than handing out a bucket URL.
		Box::pin(SendWrapper::new(async move { None.xok() }))
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// Markup naming only the binding builds the store.
	///
	/// REGRESSION: without a default for `subfolder`, reflection could not build
	/// `<R2WorkersStore binding="ARCHIVE"/>` and the Worker panicked loading
	/// any document declaring one.
	#[beet_core::test]
	fn builds_from_the_binding_alone() {
		let mut dynamic = bevy::reflect::structs::DynamicStruct::default();
		dynamic.insert("binding", SmolStr::from("ARCHIVE"));
		R2WorkersStore::from_reflect(&dynamic)
			.unwrap()
			.root_key()
			.xpect_eq("r2_workers:ARCHIVE");
	}
}
