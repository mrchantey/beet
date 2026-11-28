//! A real PDS over xrpc.
use crate::prelude::*;
use alloc::sync::Arc;
use beet_core::prelude::*;
use bytes::Bytes;

/// A [`PdsProvider`] over a real PDS, scoped as every [`Pds`] is: the
/// account's public repo through `com.atproto.repo.*`, or its own repo within
/// a space through `com.atproto.space.*`, so a caller cannot tell it from an
/// [`EmulatorPds`].
///
/// The PDS is resolved from the did's document on first use and remembered,
/// so constructing one costs nothing; [`with_endpoint`](Self::with_endpoint)
/// pins it instead. A public read needs no credential; a space read and any
/// write go through the [`RequestAuth`] it holds ([`AtprotoOAuth`]), an
/// error naming the missing `secret` without one, and a call the server
/// refuses is retried while the credential recovers (a fresh DPoP nonce, a
/// refreshed token).
///
/// ## Writes under a precondition
///
/// In the public repo a precondition is `putRecord`'s `swapRecord`, checked
/// and written in one step. A space write carries no swap, so
/// [`Precondition::Absent`] is `createRecord` (its `RecordAlreadyExists` the
/// [`RecordConflict`]) and [`Precondition::Matches`] reads the record,
/// compares its cid and puts: **not atomic** against a real PDS, the window
/// being the account's own concurrent writers, where [`EmulatorPds`] stays
/// atomic.
///
/// ## Spaces
///
/// Reaching another member's repo within a space takes a space credential
/// the space's authority issues, which this client does not hold, so
/// [`scoped`](PdsProvider::scoped) refuses one. Blobs live in one pool per
/// account whichever repo uploaded them ([`Pds::shares_blobs_with`]): a
/// space record makes an upload permanent and a public record referencing
/// the same cid makes it public, so a publish copies no bytes.
#[derive(Clone)]
pub struct XrpcPds {
	did: Did,
	scope: RepoScope,
	endpoint: Arc<RwLock<Option<SmolStr>>>,
	resolver: DidResolver,
	auth: Option<Arc<dyn RequestAuth>>,
}

impl core::fmt::Debug for XrpcPds {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.debug_struct("XrpcPds")
			.field("did", &self.did)
			.field("scope", &self.scope)
			.field("endpoint", &self.pinned())
			.field("authenticated", &self.auth.is_some())
			.finish()
	}
}

impl XrpcPds {
	/// The provider id.
	pub const ID: &'static str = "xrpc";
	/// The page size every listing asks for.
	const PAGE: &'static str = "100";
	/// How many times one call is retried while its credential recovers: a
	/// fresh nonce, then a refreshed token.
	const RECOVERIES: usize = 2;

	/// The public repo of `did`, its PDS resolved on first use, read only
	/// until it is given a credential.
	pub fn new(did: Did) -> Self {
		Self {
			did,
			scope: RepoScope::Public,
			endpoint: default(),
			resolver: default(),
			auth: None,
		}
	}

	/// Pin the PDS rather than resolving it, ie a self-hosted or local one.
	pub fn with_endpoint(self, endpoint: impl AsRef<str>) -> Self {
		*self
			.endpoint
			.write()
			.unwrap_or_else(bevy::platform::sync::PoisonError::into_inner) =
			Some(SmolStr::new(endpoint.as_ref().trim_end_matches('/')));
		self
	}

	/// Resolve dids through `resolver` rather than the public directory.
	pub fn with_resolver(mut self, resolver: DidResolver) -> Self {
		self.resolver = resolver;
		self
	}

	/// The test org a live write test writes to, `beetmania.beet.org`, the
	/// account the `beetmania` example publishes from; the runbook is in the
	/// `atproto` module docs.
	pub const TEST_ORG_HANDLE: &'static str = "beetmania.beet.org";
	/// The test org's did, stored rather than resolved so a test needs no
	/// lookup to decide whether to run.
	pub const TEST_ORG_DID: &'static str = "did:plc:7bxw2ljdoqcny4rio7oiqsru";
	/// The env var holding the test org's atproto OAuth session.
	pub const TEST_ORG_SECRET: &'static str = "BEETMANIA_BEET_ORG_OAUTH";
	/// The directory, from the workspace root, whose secrets document keeps
	/// the test org's session: the example's own, so the example and the
	/// live tests share one session and each rotation is rolled back there.
	pub const TEST_ORG_DOCUMENT: &'static str = "examples/beetmania";

	/// The test org's writable repo, its session loaded (under `vault`)
	/// from [`TEST_ORG_DOCUMENT`](Self::TEST_ORG_DOCUMENT) unless the
	/// environment holds it, or `None` after a warning naming the missing
	/// secret, so a live write test skips on a checkout without it.
	pub fn test_org() -> Option<Pds> {
		#[cfg(feature = "vault")]
		if env_ext::var(Self::TEST_ORG_SECRET).is_err()
			&& let Some(root) = Secrets::nearest_dir()
			&& let Err(err) = Secrets::load_env_var_from(
				&root.join(Self::TEST_ORG_DOCUMENT),
				Self::TEST_ORG_SECRET,
			) {
			warn!("the test org's session did not load: {err}");
		}
		if env_ext::var(Self::TEST_ORG_SECRET).is_err() {
			warn!(
				"skipping a live atproto write: {} not set, see the `atproto` \
				 module docs for the test org",
				Self::TEST_ORG_SECRET
			);
			return None;
		}
		let did = Did::parse(Self::TEST_ORG_DID).ok()?;
		let auth = AtprotoOAuth::new(
			did.clone(),
			StoredSecret::new(
				SecretStore::new(EnvSecretStore),
				SecretRef::new(Self::TEST_ORG_SECRET),
			),
		);
		Pds::new(Self::new(did).with_auth(Some(auth))).xsome()
	}

	/// Write with `auth`; `None` keeps the repo read only.
	pub fn with_auth(mut self, auth: Option<impl RequestAuth>) -> Self {
		self.auth = auth.map(|auth| Arc::new(auth) as Arc<dyn RequestAuth>);
		self
	}

	fn pinned(&self) -> Option<SmolStr> {
		self.endpoint
			.read()
			.unwrap_or_else(bevy::platform::sync::PoisonError::into_inner)
			.clone()
	}

	/// The PDS this repo lives on, resolved from the did on first use.
	pub async fn endpoint(&self) -> Result<SmolStr> {
		if let Some(endpoint) = self.pinned() {
			return Ok(endpoint);
		}
		let endpoint =
			self.resolver.resolve(&self.did).await?.pds_endpoint()?;
		*self
			.endpoint
			.write()
			.unwrap_or_else(bevy::platform::sync::PoisonError::into_inner) =
			Some(endpoint.clone());
		endpoint.xok()
	}

	fn auth(&self) -> Result<&Arc<dyn RequestAuth>> {
		self.auth.as_ref().ok_or_else(|| {
			bevyhow!(
				"{} needs a credential: its `<AtprotoAccount/>` names no \
				 `secret`, the secret holding its atproto OAuth session \
				 (`beet atproto/login`)",
				self.describe()
			)
		})
	}

	/// The space this handle is scoped within, `None` for the public repo.
	fn space(&self) -> Option<&SpaceRef> { self.scope.space_ref() }

	/// Call `method`, a 2xx answer or its [`XrpcError`]. An `authorized`
	/// call that fails is retried while the credential recovers.
	async fn call(
		&self,
		method: &str,
		authorized: bool,
		build: impl Fn(String) -> Result<Request>,
	) -> Result<Response> {
		let url = format!("{}/xrpc/{method}", self.endpoint().await?);
		let mut recoveries = 0;
		loop {
			let mut request = build(url.clone())?;
			if authorized {
				request = self.auth()?.authorize(request).await?;
			}
			let response = request.send().await?;
			if response.status().is_ok() {
				return Ok(response);
			}
			let headers = response.headers().clone();
			let error = XrpcError::read(method, response).await;
			if authorized
				&& recoveries < Self::RECOVERIES
				&& self
					.auth()?
					.recover(&AuthFailure {
						status: error.status,
						code: error.error.clone(),
						message: error.message.clone(),
						headers,
					})
					.await?
			{
				recoveries += 1;
				continue;
			}
			return Err(error.into());
		}
	}

	/// A query `method` with `params`, the space's two first in a space.
	async fn query(
		&self,
		method: &str,
		params: &[(&str, &str)],
	) -> Result<Response> {
		let space = self.space().map(ToString::to_string);
		self.call(method, space.is_some(), |url| {
			let mut request = Request::get(url);
			if let Some(space) = &space {
				request = request
					.with_param("space", space)
					.with_param("repo", self.did.as_str());
			}
			for (key, value) in params {
				request = request.with_param(*key, *value);
			}
			request.xok()
		})
		.await
	}

	/// A procedure `method` with the json `body`, which in a space gains
	/// the space and the repo.
	async fn procedure(&self, method: &str, body: Value) -> Result<Response> {
		let mut body = body;
		if let Some(space) = self.space() {
			body.insert("space", space.to_string())?;
			body.insert("repo", self.did.as_str())?;
		}
		self.call(method, true, |url| {
			Request::post(url).with_json_body(&body)?.xok()
		})
		.await
	}

	/// `method` in this scope's namespace, ie `getRecord` as
	/// `com.atproto.space.getRecord` in a space.
	fn method(
		&self,
		public: &'static str,
		space: &'static str,
	) -> &'static str {
		match self.space() {
			Some(_) => space,
			None => public,
		}
	}

	async fn get(
		&self,
		collection: Nsid,
		rkey: Rkey,
	) -> Result<Option<RecordEntry>> {
		let params =
			[("collection", collection.as_str()), ("rkey", rkey.as_str())];
		let response = match self.space() {
			Some(_) => self.query("com.atproto.space.getRecord", &params).await,
			None => {
				let mut params = params.to_vec();
				params.insert(0, ("repo", self.did.as_str()));
				self.query("com.atproto.repo.getRecord", &params).await
			}
		};
		match response {
			Ok(response) => response.json::<RecordEntry>().await?.xmap(Some),
			Err(err) if XrpcError::is(&err, "RecordNotFound") => None,
			Err(err) => return Err(err),
		}
		.xok()
	}

	/// The body of a single record write: its address and the record.
	fn write_body(
		&self,
		collection: &Nsid,
		record: &Rkeyed<AtprotoValue>,
	) -> Result<Value> {
		let mut body = value!({
			"collection": (collection.as_str()),
			"rkey": (record.rkey().as_str()),
			"record": ((**record).clone().into_wire()),
		});
		if self.space().is_none() {
			body.insert("repo", self.did.as_str())?;
		}
		body.xok()
	}

	/// One write under `precondition`, see the type docs for how each maps.
	async fn put(
		&self,
		collection: Nsid,
		record: Rkeyed<AtprotoValue>,
		precondition: Precondition,
	) -> Result<StrongRef> {
		let mut body = self.write_body(&collection, &record)?;
		let (method, conflict) = match (self.space(), &precondition) {
			(None, Precondition::Any) => ("com.atproto.repo.putRecord", None),
			(None, Precondition::Absent) => {
				body.insert("swapRecord", Value::Null)?;
				("com.atproto.repo.putRecord", Some("InvalidSwap"))
			}
			(None, Precondition::Matches(cid)) => {
				body.insert("swapRecord", cid.as_str())?;
				("com.atproto.repo.putRecord", Some("InvalidSwap"))
			}
			(Some(_), Precondition::Any) => {
				("com.atproto.space.putRecord", None)
			}
			(Some(_), Precondition::Absent) => (
				"com.atproto.space.createRecord",
				Some("RecordAlreadyExists"),
			),
			(Some(_), Precondition::Matches(_)) => {
				// no swap in a space: read, compare, then put
				let found = self
					.get(collection.clone(), record.rkey().clone())
					.await?
					.map(|entry| entry.cid);
				RecordConflict::check(
					&precondition,
					&self.uri(&collection, record.rkey()),
					found.as_ref(),
				)?;
				("com.atproto.space.putRecord", None)
			}
		};
		match self.procedure(method, body).await {
			Ok(response) => response.json::<StrongRef>().await,
			Err(err)
				if conflict.is_some_and(|name| XrpcError::is(&err, name)) =>
			{
				Err(RecordConflict {
					uri: self.uri(&collection, record.rkey()),
					expected: precondition,
					found: self
						.get(collection.clone(), record.rkey().clone())
						.await?
						.map(|entry| entry.cid),
				}
				.into())
			}
			Err(err) => Err(err),
		}
	}

	fn uri(&self, collection: &Nsid, rkey: &Rkey) -> AtUri {
		AtUri::scoped(
			self.did.clone(),
			self.scope.clone(),
			collection.clone(),
			rkey.clone(),
		)
	}

	async fn delete(&self, collection: Nsid, rkey: Rkey) -> Result {
		let mut body = value!({
			"collection": (collection.as_str()),
			"rkey": (rkey.as_str()),
		});
		if self.space().is_none() {
			body.insert("repo", self.did.as_str())?;
		}
		self.procedure(
			self.method(
				"com.atproto.repo.deleteRecord",
				"com.atproto.space.deleteRecord",
			),
			body,
		)
		.await?;
		OK
	}

	/// Every page of a listing of `P`, cursored to exhaustion.
	async fn paged<P: ListPage>(
		&self,
		method: &str,
		params: &[(&str, &str)],
	) -> Result<Vec<P::Item>> {
		let mut items = Vec::new();
		let mut cursor: Option<SmolStr> = None;
		loop {
			let mut page = params.to_vec();
			page.push(("limit", Self::PAGE));
			if let Some(cursor) = &cursor {
				page.push(("cursor", cursor.as_str()));
			}
			let (listed, next) =
				self.query(method, &page).await?.json::<P>().await?.split();
			let done = listed.is_empty() || next.is_none();
			items.extend(listed);
			cursor = next;
			if done {
				return items.xok();
			}
		}
	}

	async fn list(&self, collection: Nsid) -> Result<Vec<RecordEntry>> {
		match self.space() {
			// a space lists descending by uri, its records keyed rather
			// than addressed
			Some(_) => {
				let mut records = self
					.paged::<SpaceRecordsPage>(
						"com.atproto.space.listRecords",
						&[("collection", collection.as_str())],
					)
					.await?
					.into_iter()
					.map(|record| RecordEntry {
						uri: self.uri(&record.collection, &record.rkey),
						cid: record.cid,
						value: record.value,
					})
					.collect::<Vec<_>>();
				records.sort_by(|left, right| left.rkey().cmp(right.rkey()));
				records.xok()
			}
			None => {
				self.paged::<ListRecordsPage>(
					"com.atproto.repo.listRecords",
					&[
						("repo", self.did.as_str()),
						("collection", collection.as_str()),
						// oldest first, the rkey order the emulator lists in
						("reverse", "true"),
					],
				)
				.await
			}
		}
	}

	/// The blob `cid`, `None` for the protocol's `BlobNotFound`.
	async fn blob(&self, cid: Cid) -> Result<Option<Bytes>> {
		let response = match self.space() {
			Some(_) => {
				self.query("com.atproto.space.getBlob", &[(
					"cid",
					cid.as_str(),
				)])
				.await
			}
			None => {
				self.query("com.atproto.sync.getBlob", &[
					("did", self.did.as_str()),
					("cid", cid.as_str()),
				])
				.await
			}
		};
		match response {
			Ok(response) => response.bytes().await?.xmap(Some),
			Err(err) if XrpcError::is(&err, "BlobNotFound") => None,
			Err(err) => return Err(err),
		}
		.xok()
	}

	async fn blobs(&self) -> Result<Vec<Cid>> {
		let mut cids = match self.space() {
			Some(_) => {
				self.paged::<ListBlobsPage>("com.atproto.space.listBlobs", &[])
					.await?
			}
			None => {
				self.paged::<ListBlobsPage>("com.atproto.sync.listBlobs", &[(
					"did",
					self.did.as_str(),
				)])
				.await?
			}
		};
		cids.sort();
		cids.xok()
	}

	async fn upload(
		&self,
		bytes: Bytes,
		mime_type: MediaType,
	) -> Result<BlobRef> {
		self.call("com.atproto.repo.uploadBlob", true, |url| {
			Request::post(url)
				.with_body(bytes.clone())
				.with_content_type(mime_type.clone())
				.xok()
		})
		.await?
		.json::<UploadBlobResponse>()
		.await?
		.blob
		.xok()
	}

	async fn apply(
		&self,
		writes: Vec<RecordWrite>,
	) -> Result<Vec<Option<StrongRef>>> {
		let method = self.method(
			"com.atproto.repo.applyWrites",
			"com.atproto.space.applyWrites",
		);
		let writes = writes
			.iter()
			.map(|write| {
				let (kind, value) = match write {
					RecordWrite::Create { record, .. } => {
						("create", Some(&**record))
					}
					RecordWrite::Update { record, .. } => {
						("update", Some(&**record))
					}
					RecordWrite::Delete { .. } => ("delete", None),
				};
				let mut item = value!({
					"$type": (format!("{method}#{kind}")),
					"collection": (write.collection().as_str()),
					"rkey": (write.rkey().as_str()),
				});
				if let Some(value) = value {
					item.insert("value", value.clone().into_wire())?;
				}
				item.xok()
			})
			.collect::<Result<Vec<_>>>()?;
		let mut body = value!({ "writes": (Value::List(writes)) });
		if self.space().is_none() {
			body.insert("repo", self.did.as_str())?;
		}
		self.procedure(method, body)
			.await?
			.json::<ApplyWritesResponse>()
			.await?
			.results
			.into_iter()
			.map(|result| match (result.uri, result.cid) {
				(Some(uri), Some(cid)) => Some(StrongRef::new(uri, cid)),
				_ => None,
			})
			.collect::<Vec<_>>()
			.xok()
	}

	async fn clear(&self) -> Result {
		self.procedure("com.atproto.space.clearRecords", value!({}))
			.await?;
		OK
	}

	/// A space call naming the space alone, never the repo.
	async fn space_call(
		&self,
		method: &str,
		mut body: Value,
	) -> Result<Response> {
		let Some(space) = self.space() else {
			bevybail!("{} is scoped to the public repo", self.describe());
		};
		body.insert("space", space.to_string())?;
		self.call(method, true, |url| {
			Request::post(url).with_json_body(&body)?.xok()
		})
		.await
	}

	async fn space_policy(&self) -> Result<Option<SpacePolicy>> {
		let Some(space) = self.space().map(ToString::to_string) else {
			bevybail!("{} is scoped to the public repo", self.describe());
		};
		match self
			.call("com.atproto.space.getSpace", true, |url| {
				Request::get(url).with_param("space", &space).xok()
			})
			.await
		{
			Ok(response) => {
				SpacePolicy::new(response.json::<SpaceView>().await?.policy)?
					.xsome()
			}
			Err(err) if XrpcError::is(&err, "SpaceNotFound") => None,
			Err(err) => return Err(err),
		}
		.xok()
	}

	async fn create(&self, policy: SpacePolicy) -> Result<bool> {
		let Some(space) = self.space() else {
			bevybail!("{} is scoped to the public repo", self.describe());
		};
		match self
			.call("com.atproto.space.createSpace", true, |url| {
				Request::post(url)
					.with_json_body(&value!({
						"spaceType": (space.r#type.as_str()),
						"skey": (space.key.as_str()),
						"policy": (policy.value().clone().into_wire()),
					}))?
					.xok()
			})
			.await
		{
			Ok(_) => Ok(true),
			Err(err) if XrpcError::is(&err, "SpaceAlreadyExists") => Ok(false),
			Err(err) => Err(err),
		}
	}

	async fn spaces(&self, r#type: Nsid) -> Result<Vec<SpaceRef>> {
		let call = Self {
			scope: RepoScope::Public,
			..self.clone()
		};
		// an account's own listing needs its session, so authorized
		let mut spaces = Vec::new();
		let mut cursor: Option<SmolStr> = None;
		loop {
			let page = call
				.call("com.atproto.space.listSpaces", true, |url| {
					let request = Request::get(url)
						.with_param("spaceDid", self.did.as_str())
						.with_param("spaceType", r#type.as_str())
						.with_param("limit", Self::PAGE);
					match &cursor {
						Some(cursor) => request.with_param("cursor", cursor),
						None => request,
					}
					.xok()
				})
				.await?
				.json::<ListSpacesPage>()
				.await?;
			let done = page.spaces.is_empty() || page.cursor.is_none();
			spaces.extend(page.spaces.into_iter().map(|view| view.space));
			cursor = page.cursor;
			if done {
				spaces.sort();
				return spaces.xok();
			}
		}
	}
}

impl PdsProvider for XrpcPds {
	fn box_clone(&self) -> Box<dyn PdsProvider> { Box::new(self.clone()) }

	fn id(&self) -> &'static str { Self::ID }

	fn describe(&self) -> String {
		match self.space() {
			Some(space) => format!("{} {} in {space}", Self::ID, self.did),
			None => format!("{} {}", Self::ID, self.did),
		}
	}

	fn did(&self) -> &Did { &self.did }

	fn scope(&self) -> &RepoScope { &self.scope }

	fn scoped(&self, scope: RepoScope) -> Result<Box<dyn PdsProvider>> {
		if let RepoScope::Space { space, author } = &scope
			&& author != &self.did
		{
			bevybail!(
				"{} cannot read {author}'s repo in `{space}`: another member's \
				 repo takes a space credential its authority issues, which \
				 this client does not hold",
				self.describe()
			);
		}
		let scoped: Box<dyn PdsProvider> = Box::new(Self {
			scope,
			..self.clone()
		});
		scoped.xok()
	}

	fn get_record(
		&self,
		collection: Nsid,
		rkey: Rkey,
	) -> SendBoxedFuture<Result<Option<RecordEntry>>> {
		let this = self.clone();
		Box::pin(async move { this.get(collection, rkey).await })
	}

	fn put_record(
		&self,
		collection: Nsid,
		record: Rkeyed<AtprotoValue>,
		precondition: Precondition,
	) -> SendBoxedFuture<Result<StrongRef>> {
		let this = self.clone();
		Box::pin(
			async move { this.put(collection, record, precondition).await },
		)
	}

	fn delete_record(
		&self,
		collection: Nsid,
		rkey: Rkey,
	) -> SendBoxedFuture<Result> {
		let this = self.clone();
		Box::pin(async move { this.delete(collection, rkey).await })
	}

	fn list_records(
		&self,
		collection: Nsid,
	) -> SendBoxedFuture<Result<Vec<RecordEntry>>> {
		let this = self.clone();
		Box::pin(async move { this.list(collection).await })
	}

	fn upload_blob(
		&self,
		bytes: Bytes,
		mime_type: MediaType,
	) -> SendBoxedFuture<Result<BlobRef>> {
		let this = self.clone();
		Box::pin(async move { this.upload(bytes, mime_type).await })
	}

	fn get_blob(&self, cid: Cid) -> SendBoxedFuture<Result<Option<Bytes>>> {
		let this = self.clone();
		Box::pin(async move { this.blob(cid).await })
	}

	fn list_blobs(&self) -> SendBoxedFuture<Result<Vec<Cid>>> {
		let this = self.clone();
		Box::pin(async move { this.blobs().await })
	}

	/// One pool per account on its PDS, whichever repo uploads.
	fn blob_pool(&self) -> Option<SmolStr> {
		Some(format!("{} {}", Self::ID, self.did).into())
	}

	fn apply_writes(
		&self,
		writes: Vec<RecordWrite>,
	) -> SendBoxedFuture<Result<Vec<Option<StrongRef>>>> {
		let this = self.clone();
		Box::pin(async move { this.apply(writes).await })
	}

	fn clear_records(&self) -> SendBoxedFuture<Result> {
		let this = self.clone();
		Box::pin(async move { this.clear().await })
	}

	fn get_space(&self) -> SendBoxedFuture<Result<Option<SpacePolicy>>> {
		let this = self.clone();
		Box::pin(async move { this.space_policy().await })
	}

	fn create_space(
		&self,
		policy: SpacePolicy,
	) -> SendBoxedFuture<Result<bool>> {
		let this = self.clone();
		Box::pin(async move { this.create(policy).await })
	}

	fn update_space(&self, policy: SpacePolicy) -> SendBoxedFuture<Result> {
		let this = self.clone();
		Box::pin(async move {
			this.space_call(
				"com.atproto.space.updateSpace",
				value!({ "policy": (policy.value().clone().into_wire()) }),
			)
			.await?;
			OK
		})
	}

	fn delete_space(&self) -> SendBoxedFuture<Result> {
		let this = self.clone();
		Box::pin(async move {
			this.space_call("com.atproto.space.deleteSpace", value!({}))
				.await?;
			OK
		})
	}

	fn list_spaces(
		&self,
		r#type: Nsid,
	) -> SendBoxedFuture<Result<Vec<SpaceRef>>> {
		let this = self.clone();
		Box::pin(async move { this.spaces(r#type).await })
	}
}

/// An xrpc call the server refused: the method, the status, and the
/// protocol's `{error, message}` body.
#[derive(Debug, Clone, thiserror::Error)]
#[error("{method} answered {status} {error}: {message}")]
pub struct XrpcError {
	/// The xrpc method called, ie `com.atproto.repo.putRecord`.
	pub method: SmolStr,
	/// The http status.
	pub status: StatusCode,
	/// The protocol's error name, ie `ExpiredToken`, `RecordNotFound`.
	pub error: SmolStr,
	/// The server's explanation.
	pub message: String,
}

impl XrpcError {
	/// Read the refusal `response` carries; a body that is not the
	/// protocol's error shape keeps its text as the message.
	pub async fn read(method: &str, response: Response) -> Self {
		let status = response.status();
		let text = response.text().await.unwrap_or_default();
		let body = json_ext::from_str::<XrpcErrorBody>(&text).ok();
		Self {
			method: method.into(),
			status,
			error: body
				.as_ref()
				.map(|body| body.error.clone())
				.unwrap_or_default(),
			message: body.and_then(|body| body.message).unwrap_or(text),
		}
	}

	/// Whether `err` is an xrpc refusal named `name`.
	pub fn is(err: &BevyError, name: &str) -> bool {
		err.downcast_ref::<Self>()
			.is_some_and(|error| error.error == name)
	}
}

#[derive(Deserialize)]
struct XrpcErrorBody {
	#[serde(default)]
	error: SmolStr,
	#[serde(default)]
	message: Option<String>,
}

/// One page of a listing: its items and the cursor to the next.
trait ListPage: DeserializeOwned {
	type Item;
	fn split(self) -> (Vec<Self::Item>, Option<SmolStr>);
}

impl ListPage for ListRecordsPage {
	type Item = RecordEntry;
	fn split(self) -> (Vec<RecordEntry>, Option<SmolStr>) {
		(self.records, self.cursor)
	}
}

impl ListPage for SpaceRecordsPage {
	type Item = SpaceRecord;
	fn split(self) -> (Vec<SpaceRecord>, Option<SmolStr>) {
		(self.records, self.cursor)
	}
}

impl ListPage for ListBlobsPage {
	type Item = Cid;
	fn split(self) -> (Vec<Cid>, Option<SmolStr>) { (self.cids, self.cursor) }
}

#[derive(Deserialize)]
struct ListRecordsPage {
	#[serde(default)]
	cursor: Option<SmolStr>,
	records: Vec<RecordEntry>,
}

/// A space's `listRecords` page, its records keyed rather than addressed.
#[derive(Deserialize)]
struct SpaceRecordsPage {
	#[serde(default)]
	cursor: Option<SmolStr>,
	records: Vec<SpaceRecord>,
}

#[derive(Deserialize)]
struct SpaceRecord {
	collection: Nsid,
	rkey: Rkey,
	cid: Cid,
	value: AtprotoValue,
}

#[derive(Deserialize)]
struct ListBlobsPage {
	#[serde(default)]
	cursor: Option<SmolStr>,
	cids: Vec<Cid>,
}

#[derive(Deserialize)]
struct UploadBlobResponse {
	blob: BlobRef,
}

#[derive(Deserialize)]
struct ApplyWritesResponse {
	#[serde(default)]
	results: Vec<WriteResult>,
}

#[derive(Deserialize)]
struct WriteResult {
	#[serde(default)]
	uri: Option<AtUri>,
	#[serde(default)]
	cid: Option<Cid>,
}

/// `getSpace`'s answer, the policy alone read.
#[derive(Deserialize)]
struct SpaceView {
	policy: AtprotoValue,
}

#[derive(Deserialize)]
struct ListSpacesPage {
	#[serde(default)]
	cursor: Option<SmolStr>,
	spaces: Vec<SpaceListing>,
}

#[derive(Deserialize)]
struct SpaceListing {
	space: SpaceRef,
}
