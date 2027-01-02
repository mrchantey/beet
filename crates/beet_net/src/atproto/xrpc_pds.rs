//! A real PDS over xrpc.
use crate::prelude::*;
use alloc::sync::Arc;
use beet_core::prelude::*;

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
/// The protocol's `putRecord` may create or update, so a server refuses it to
/// a session granted one of them. So the record is looked for first, and the
/// one write it takes asked for, [`Precondition::Absent`] always a create.
///
/// A write over a version is a `putRecord` where the session is granted both,
/// the version its `swapRecord`, checked and written in one step in the public
/// repo. In a space it is sent with a `swapRecord` that
/// a beet host checks and the protocol's space methods have no word for. So
/// the record is read and compared first, and at a host that ignores the swap
/// one of the account's other writers may still come between: the log names
/// what a write replaced ([`Pds::list_repo_ops`]), which [`LayerSync`] reads
/// to give the other its change back.
///
/// ## Spaces
///
/// The account's own repo in a space is reached through its session. Another
/// member's repo is read through a space credential the space's authority
/// issues ([`SpaceAccess`], one per space shared by every scope of this
/// handle), every commit and record MAC verified ([`SpaceRepoReader`]), and
/// never written: it is its author's. Blobs live in one pool per account
/// whichever repo uploaded them ([`Pds::shares_blobs_with`]): a space record
/// makes an upload permanent and a public record referencing the same cid
/// makes it public, so a publish copies no bytes.
///
/// ## Blobs
///
/// An upload is read from its origin as it is sent and a fetch handed over as
/// it arrives, so neither is held, but in a browser, which sends a body whole
/// (up to 100 MiB). A credential refused is recovered and the upload sent
/// again from its start. The server's own limit is its `blobUploadLimit`
/// ([`Pds::check_blob_limit`]).
#[derive(Clone)]
pub struct XrpcPds {
	did: Did,
	scope: RepoScope,
	endpoint: Arc<RwLock<Option<SmolStr>>>,
	/// What the server says of its largest blob, once asked.
	blob_limit: Arc<RwLock<Option<Option<u64>>>>,
	resolver: DidResolver,
	auth: Option<Arc<dyn RequestAuth>>,
	/// The reader of another member's repo, when the scope's author is not
	/// this account.
	foreign: Option<SpaceRepoReader>,
	/// The scope its session was granted, `None` where it was granted
	/// whatever is asked of it.
	granted: Option<SmolStr>,
	/// How it sends where the person whose PDS it is chose that address and
	/// this process is not theirs.
	outbound: Option<Outbound>,
	/// Each space's credential, shared by every scope of this handle.
	spaces: Arc<RwLock<HashMap<SpaceRef, SpaceAccess>>>,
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
	/// The header naming the service a call is proxied to, its did and
	/// `#fragment`.
	pub const PROXY_HEADER: &'static str = "atproto-proxy";

	/// The public repo of `did`, its PDS resolved on first use, read only
	/// until it is given a credential.
	pub fn new(did: Did) -> Self {
		Self {
			did,
			scope: RepoScope::Public,
			endpoint: default(),
			blob_limit: default(),
			resolver: default(),
			auth: None,
			foreign: None,
			granted: None,
			outbound: None,
			spaces: default(),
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

	/// What it answers one call with, sent `outbound`.
	const BOUNDS: AnswerBounds = AnswerBounds {
		max_bytes: 32 << 20,
		timeout: Duration::from_secs(60),
	};

	/// Send as a server does to an address one of its users chose: to a public
	/// https host alone, following no redirect, each answer within a minute.
	pub(crate) fn with_outbound(mut self, outbound: Outbound) -> Self {
		self.outbound = Some(outbound);
		self
	}

	async fn send(&self, request: Request) -> Result<Response> {
		match &self.outbound {
			Some(outbound) => {
				outbound.send(request.with_bounds(Self::BOUNDS)).await
			}
			None => request.send().await,
		}
	}

	/// What resolves its dids.
	pub fn resolver(&self) -> &DidResolver { &self.resolver }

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
	/// The secret holding the test org's atproto OAuth session.
	pub const TEST_ORG_SECRET: &'static str = "BEETMANIA_BEET_ORG_OAUTH";

	/// The test org's writable repo, its session read from this machine's
	/// per-user store (`UserSecretStore`, where the example's
	/// `atproto/login beetmania.beet.org` keeps it) unless the environment
	/// holds it (a runner's), or `None` after a warning naming the missing
	/// secret, so a live write test skips on a machine never signed in.
	pub fn test_org() -> Option<Pds> { Self::test_org_repo().map(Pds::new) }

	/// [`test_org`](Self::test_org) as its xrpc repo.
	pub(crate) fn test_org_repo() -> Option<Self> {
		let secret = SecretRef::new(Self::TEST_ORG_SECRET);
		let store = match env_ext::var(Self::TEST_ORG_SECRET).is_ok() {
			true => SecretStore::new(EnvSecretStore).xsome(),
			false => Self::user_session(&secret),
		};
		let Some(store) = store else {
			warn!(
				"skipping a live atproto write: {} is in neither this \
				 machine's user store nor the environment, see the `atproto` \
				 module docs for the test org",
				Self::TEST_ORG_SECRET
			);
			return None;
		};
		let did = Did::parse(Self::TEST_ORG_DID).ok()?;
		let auth =
			AtprotoOAuth::new(did.clone(), StoredSecret::new(store, secret));
		Self::new(did).with_auth(Some(auth)).xsome()
	}

	/// This machine's per-user store where it keeps `secret`.
	fn user_session(secret: &SecretRef) -> Option<SecretStore> {
		cfg_if! {
			if #[cfg(all(feature = "vault", feature = "fs", not(target_arch = "wasm32")))] {
				let store = UserSecretStore::default();
				store
					.contains(secret)
					.unwrap_or(false)
					.then(|| SecretStore::new(store))
			} else {
				let _ = secret;
				None
			}
		}
	}

	/// The repo of `did`, as this machine is signed in to it: with the
	/// session its per-user store (`UserSecretStore`) keeps for `did`,
	/// whatever secret holds it, else anonymous.
	pub fn signed_in(did: Did) -> Self {
		cfg_if! {
			if #[cfg(all(feature = "vault", feature = "fs", not(target_arch = "wasm32")))] {
				Self::signed_in_from(did, UserSecretStore::default())
			} else {
				Self::new(did)
			}
		}
	}

	/// [`signed_in`](Self::signed_in) by a session `store` keeps.
	#[cfg(all(feature = "vault", feature = "fs", not(target_arch = "wasm32")))]
	pub(crate) fn signed_in_from(did: Did, store: UserSecretStore) -> Self {
		let held = store
			.find(|value| {
				json_ext::from_str::<AtprotoSession>(value)
					.is_ok_and(|session| session.did == did)
			})
			.unwrap_or_else(|err| {
				warn!("reading {did} anonymously: {err}");
				None
			});
		let auth = held.map(|secret| {
			AtprotoOAuth::new(
				did.clone(),
				StoredSecret::new(SecretStore::new(store), secret),
			)
		});
		Self::new(did).with_auth(auth)
	}

	/// Write with `auth`; `None` keeps the repo read only.
	pub fn with_auth(mut self, auth: Option<impl RequestAuth>) -> Self {
		self.auth = auth.map(|auth| Arc::new(auth) as Arc<dyn RequestAuth>);
		self
	}

	/// The scope the session it authenticates as was granted, so a call it
	/// may not send through the PDS is known before one is refused
	/// ([`Pds::proxies`]).
	pub fn with_granted(mut self, scope: impl Into<SmolStr>) -> Self {
		self.granted = Some(scope.into());
		self
	}

	/// Whether this session may call the service `aud`, `method` of it where
	/// it names one.
	fn is_granted(&self, aud: &str, method: Option<&str>) -> bool {
		self.is_session()
			&& self.granted.as_deref().is_none_or(|granted| {
				AtprotoOAuth::grants_rpc(granted, aud, method)
			})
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
		if let Some(outbound) = &self.outbound {
			outbound.check(&Url::parse(&endpoint)?)?;
		}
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

	/// The credential this handle reads `space` through, made on first use
	/// and shared by every scope of the handle: its session asks for each
	/// delegation token.
	pub fn space_access(&self, space: &SpaceRef) -> SpaceAccess {
		let mut spaces = self
			.spaces
			.write()
			.unwrap_or_else(bevy::platform::sync::PoisonError::into_inner);
		spaces
			.entry(space.clone())
			.or_insert_with(|| {
				let reader = Self {
					scope: RepoScope::Public,
					foreign: None,
					granted: None,
					..self.clone()
				};
				let access =
					SpaceAccess::new(space.clone(), self.resolver.clone());
				match reader.auth.is_some() {
					true => access.with_reader(reader),
					false => access,
				}
			})
			.clone()
	}

	/// Refuse to `act` on another member's repo, which is its author's.
	fn own(&self, act: &str) -> Result {
		match &self.foreign {
			Some(foreign) => bevybail!(
				"{} cannot {act}: {}'s repo in `{}` is its author's to write",
				self.describe(),
				foreign.author(),
				foreign.access().space()
			),
			None => OK,
		}
	}

	/// `err`, a refusal of the account's own naming the permission the call
	/// needed: `value` of `param` on `collections` of this handle's repo.
	/// Any other error is left as it is.
	fn lacks(
		&self,
		err: BevyError,
		param: &str,
		value: &str,
		collections: &[Nsid],
	) -> BevyError {
		let Some(refusal) = err.downcast_ref::<XrpcError>() else {
			return err;
		};
		let names = |prefix: &str| {
			collections
				.iter()
				.map(|collection| format!("{prefix}{collection}"))
				.collect::<Vec<_>>()
		};
		let permission = match self.space() {
			None => names("repo:")
				.iter()
				.map(|repo| format!("{repo}?{param}={value}"))
				.collect::<Vec<_>>()
				.join(" "),
			Some(space)
				if space.r#type == SpaceRef::INBOX
					&& space.authority != self.did
					&& (refusal.is_forbidden()
						|| refusal.error == "SpaceNotFound") =>
			{
				return refusal
					.clone()
					.with_message(format!(
						"{} has no inbox invitations reach: looking at their \
						 own (`beet groups/invites`) makes one",
						space.authority
					))
					.into();
			}
			// a member's own repo, which their roles' part in the space lets
			// them write
			Some(space)
				if space.authority != self.did && refusal.is_forbidden() =>
			{
				return refusal
					.clone()
					.with_message(format!(
						"no role {} holds there writes `{space}`: an admin \
						 gives one that does (`beet roles/grant --write`)",
						self.did
					))
					.into();
			}
			Some(space) => {
				let mut params = names("collection=");
				params.push(format!("{param}={value}"));
				format!("space:{}?{}", space.r#type, params.join("&"))
			}
		};
		refusal.clone().needing(&permission).into()
	}

	/// [`lacks`](Self::lacks) of an upload of `blob`: a member of a group
	/// uploads what their roles let them write a record of.
	fn lacks_upload(&self, err: BevyError, blob: &BlobRef) -> BevyError {
		match err.downcast_ref::<XrpcError>() {
			Some(refusal)
				if refusal.is_forbidden() && self.space().is_some() =>
			{
				self.lacks(err, "action", "create", &[])
			}
			Some(refusal) => refusal
				.clone()
				.needing(&format!("blob:{}", blob.mime_type))
				.into(),
			None => err,
		}
	}

	/// Call `method`, a 2xx answer or its [`XrpcError`]. An `authorized`
	/// call that fails is retried while the credential recovers.
	pub(crate) async fn call(
		&self,
		method: &str,
		authorized: bool,
		build: impl Fn(String) -> Result<Request>,
	) -> Result<Response> {
		self.call_with(method, authorized, |url| {
			core::future::ready(build(url))
		})
		.await
	}

	/// [`call`](Self::call) with a request that takes work to build, ie one
	/// opening the file it sends, built again for each attempt.
	async fn call_with<Fut>(
		&self,
		method: &str,
		authorized: bool,
		build: impl Fn(String) -> Fut,
	) -> Result<Response>
	where
		Fut: Future<Output = Result<Request>>,
	{
		let url =
			format!("{}{}", self.endpoint().await?, Nsid::xrpc_path(method));
		let mut recoveries = 0;
		loop {
			let mut request = build(url.clone()).await?;
			if authorized {
				request = self.auth()?.authorize(request).await?;
			}
			let response = self.send(request).await?;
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

	/// Send `request` to this PDS, or through it (`atproto-proxy`) to the
	/// service `aud` names, retrying while the credential recovers and
	/// answering every other response as it was sent.
	async fn send_call(
		&self,
		aud: Option<&str>,
		request: Request,
	) -> Result<Response> {
		let Some(lxm) = request.url().path().last().cloned() else {
			bevybail!("a call names its xrpc method");
		};
		let query = request.parts().query_string();
		let method = *request.method();
		let content_type = request
			.headers()
			.first_raw("content-type")
			.map(ToString::to_string);
		let body = request.body.into_bytes().await?;
		let mut url =
			format!("{}{}", self.endpoint().await?, Nsid::xrpc_path(lxm));
		if !query.is_empty() {
			url = format!("{url}?{query}");
		}
		let mut recoveries = 0;
		loop {
			let mut request = Request::new(method, url.as_str());
			if let Some(aud) = aud {
				request = request.with_header_raw(Self::PROXY_HEADER, aud);
			}
			if let Some(content_type) = &content_type {
				request = request
					.with_header_raw("content-type", content_type)
					.with_body(body.clone());
			}
			let response =
				self.send(self.auth()?.authorize(request).await?).await?;
			if response.status().is_ok() {
				return Ok(response);
			}
			let (parts, body) = response.into_parts();
			let bytes = body.into_bytes().await?;
			let error = json_ext::from_str::<XrpcErrorBody>(
				core::str::from_utf8(&bytes).unwrap_or_default(),
			)
			.ok();
			if recoveries < Self::RECOVERIES
				&& self
					.auth()?
					.recover(&AuthFailure {
						status: parts.status,
						code: error
							.as_ref()
							.map(|error| error.error.clone())
							.unwrap_or_default(),
						message: error
							.and_then(|error| error.message)
							.unwrap_or_default(),
						headers: parts.headers.clone(),
					})
					.await?
			{
				recoveries += 1;
				continue;
			}
			return Response::from_parts(parts, bytes).xok();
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
		let Precondition::Matches(cid) = &precondition else {
			return self.put_found(collection, record, precondition).await;
		};
		if self.space().is_some() {
			self.check(&collection, record.rkey(), &precondition)
				.await?;
		}
		let mut body = self.write_body(&collection, &record)?;
		body.insert("swapRecord", cid.as_str())?;
		let method = self.method(
			"com.atproto.repo.putRecord",
			"com.atproto.space.putRecord",
		);
		match self.procedure(method, body).await {
			Ok(response) => response.json::<StrongRef>().await,
			Err(err) if XrpcError::is(&err, "InvalidSwap") => {
				Err(RecordConflict {
					uri: self.uri(&collection, record.rkey()),
					found: self
						.get(collection, record.rkey().clone())
						.await?
						.map(|entry| entry.cid),
					expected: precondition,
				}
				.into())
			}
			// it may update and not create
			Err(err) if XrpcError::is_ungranted(&err) => {
				self.put_found(collection, record, precondition).await
			}
			Err(err) => Err(self.lacks(err, "action", "update", &[collection])),
		}
	}

	/// One write of the one kind it takes over what is there now, a create or
	/// an update, so a session is asked for no more than that. Another writer
	/// coming between is a [`RecordConflict`].
	async fn put_found(
		&self,
		collection: Nsid,
		record: Rkeyed<AtprotoValue>,
		precondition: Precondition,
	) -> Result<StrongRef> {
		let rkey = record.rkey().clone();
		let find = async || {
			self.get(collection.clone(), rkey.clone())
				.await?
				.map(|entry| entry.cid)
				.xok::<BevyError>()
		};
		let uri = self.uri(&collection, &rkey);
		let is_held = match &precondition {
			// the create itself is refused where it is held
			Precondition::Absent => false,
			// the write itself says what an account that can't be read may not do
			Precondition::Any => {
				find().await.is_ok_and(|found| found.is_some())
			}
			Precondition::Matches(_) => {
				RecordConflict::check(
					&precondition,
					&uri,
					find().await?.as_ref(),
				)?;
				true
			}
		};
		let (action, write) = match is_held {
			true => ("update", RecordWrite::Update {
				collection: collection.clone(),
				record,
			}),
			false => ("create", RecordWrite::Create {
				collection: collection.clone(),
				record,
			}),
		};
		let err = match self.apply(vec![write]).await {
			Ok(written) => {
				return written.into_iter().next().flatten().ok_or_else(|| {
					bevyhow!("the server names no record written at {uri}")
				});
			}
			Err(err) => err,
		};
		// what a server calls a create of a record that is held, or an update
		// of none, is its own
		match find().await {
			Ok(found) if found.is_some() != is_held => Err(RecordConflict {
				uri,
				expected: precondition,
				found,
			}
			.into()),
			_ => Err(self.lacks(err, "action", action, &[collection])),
		}
	}

	/// Refuse where `precondition` does not hold of the record at `rkey` as
	/// it reads now, for a write whose host may not check it.
	async fn check(
		&self,
		collection: &Nsid,
		rkey: &Rkey,
		precondition: &Precondition,
	) -> Result {
		let found = self.get(collection.clone(), rkey.clone()).await?;
		RecordConflict::check(
			precondition,
			&self.uri(collection, rkey),
			found.map(|entry| entry.cid).as_ref(),
		)
	}

	fn uri(&self, collection: &Nsid, rkey: &Rkey) -> AtUri {
		AtUri::scoped(
			self.did.clone(),
			self.scope.clone(),
			collection.clone(),
			rkey.clone(),
		)
	}

	async fn delete(
		&self,
		collection: Nsid,
		rkey: Rkey,
		precondition: Precondition,
	) -> Result {
		let mut body = value!({
			"collection": (collection.as_str()),
			"rkey": (rkey.as_str()),
		});
		if self.space().is_none() {
			body.insert("repo", self.did.as_str())?;
		}
		match &precondition {
			Precondition::Any => {}
			// nothing to delete, or not the nothing it was to be
			Precondition::Absent => {
				return self.check(&collection, &rkey, &precondition).await;
			}
			Precondition::Matches(cid) => {
				if self.space().is_some() {
					self.check(&collection, &rkey, &precondition).await?;
				}
				body.insert("swapRecord", cid.as_str())?;
			}
		}
		let method = self.method(
			"com.atproto.repo.deleteRecord",
			"com.atproto.space.deleteRecord",
		);
		match self.procedure(method, body).await {
			Err(err) if XrpcError::is(&err, "InvalidSwap") => {
				Err(RecordConflict {
					uri: self.uri(&collection, &rkey),
					found: self
						.get(collection, rkey)
						.await?
						.map(|entry| entry.cid),
					expected: precondition,
				}
				.into())
			}
			deleted => deleted.map(|_| ()),
		}
	}

	/// Every page of a listing of `P`, cursored to exhaustion.
	async fn paged<P: ListPage>(
		&self,
		method: &str,
		params: &[(&str, &str)],
	) -> Result<Vec<P::Item>> {
		Self::every_page(|cursor| async move {
			let mut page = params.to_vec();
			page.push(("limit", Self::PAGE));
			if let Some(cursor) = &cursor {
				page.push(("cursor", cursor.as_str()));
			}
			self.query(method, &page)
				.await?
				.json::<P>()
				.await?
				.split()
				.xok()
		})
		.await
	}

	/// Every item of a listing, `page` answering those from a cursor on and
	/// the next one.
	pub(super) async fn every_page<T, Fut>(
		page: impl Fn(Option<SmolStr>) -> Fut,
	) -> Result<Vec<T>>
	where
		Fut: Future<Output = Result<(Vec<T>, Option<SmolStr>)>>,
	{
		let mut items = Vec::new();
		let mut cursor = None;
		loop {
			let (listed, next) = page(cursor).await?;
			let is_last = listed.is_empty() || next.is_none();
			items.extend(listed);
			cursor = next;
			if is_last {
				return items.xok();
			}
		}
	}

	/// The did the host at `url` says it is.
	pub(super) async fn host_did(url: &str) -> Result<Did> {
		#[derive(Deserialize)]
		struct Described {
			did: Did,
		}
		const METHOD: &str = "com.atproto.server.describeServer";
		let url = url.trim_end_matches('/');
		let response =
			Request::get(format!("{url}/xrpc/{METHOD}")).send().await?;
		match response.status().is_ok() {
			true => response.json::<Described>().await?.did.xok(),
			false => Err(XrpcError::read(METHOD, response).await.into()),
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
					.map(|record| {
						RecordEntry {
							uri: self.uri(&record.collection, &record.rkey),
							cid: record.cid,
							value: record.value.ok_or_else(|| {
								bevyhow!(
									"a space's listing answered a record without its value"
								)
							})?,
						}
						.xok()
					})
					.collect::<Result<Vec<_>>>()?;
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

	/// The blob `cid` as it arrives, `None` for the protocol's
	/// `BlobNotFound`.
	async fn blob(&self, cid: &Cid) -> Result<Option<Response>> {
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
			Ok(response) => Some(response),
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

	/// The blob `cid` of whichever repo the scope is, as it arrives.
	async fn fetch(&self, cid: &Cid) -> Result<Option<Response>> {
		match &self.foreign {
			Some(foreign) => foreign.open_blob(cid).await,
			None => self.blob(cid).await,
		}
	}

	/// Send `blob` from `origin`, opened again for each attempt.
	async fn upload(
		&self,
		origin: BlobOrigin,
		blob: BlobRef,
	) -> Result<BlobRef> {
		// a credential refused would cost a long body twice, so a bodiless
		// call recovers it first; where that fails the upload says why
		if blob.size > Body::MAX_BUFFER_SIZE as u64 {
			self.call("com.atproto.server.getSession", true, |url| {
				Request::get(url).xok()
			})
			.await
			.ok();
		}
		let sent = self
			.call_with("com.atproto.repo.uploadBlob", true, |url| {
				let origin = origin.clone();
				let blob = blob.clone();
				async move {
					let body =
						Self::upload_body(origin.open(&blob.cid).await?, &blob)
							.await?;
					let request = match &body {
						Body::Bytes(_) => Request::post(url),
						// the protocol asks for a length
						Body::Stream(_) => {
							Request::post(url)
								.with_header::<header::ContentLength>(blob.size)
						}
					};
					request
						.with_body(body)
						.with_content_type(blob.mime_type)
						.xok()
				}
			})
			.await
			.map_err(|err| self.lacks_upload(err, &blob))?
			.json::<UploadBlobResponse>()
			.await?
			.blob;
		if sent.cid != blob.cid {
			bevybail!(
				"{} stored blob {} as {}: it was altered on the way",
				self.describe(),
				blob.cid,
				sent.cid
			);
		}
		sent.xok()
	}

	/// `content` as the body of an upload, streamed where the client sends
	/// one, a browser's being held whole.
	async fn upload_body(content: BlobContent, blob: &BlobRef) -> Result<Body> {
		cfg_if! {
			if #[cfg(target_arch = "wasm32")] {
				const FILES: WholeFiles = WholeFiles::up_to(100 * 1024 * 1024);
				FILES.check("a browser upload", blob.cid.as_str(), blob.size)?;
				Body::Bytes(content.into_bytes().await?).xok()
			} else {
				let _ = blob;
				content.into_body().xok()
			}
		}
	}

	/// The `blobUploadLimit` the server describes itself with, asked once. A
	/// server that answers no description states none.
	async fn describe_blob_limit(&self) -> Result<Option<u64>> {
		let held = *self
			.blob_limit
			.read()
			.unwrap_or_else(bevy::platform::sync::PoisonError::into_inner);
		if let Some(limit) = held {
			return limit.xok();
		}
		let described = self
			.call("com.atproto.server.describeServer", false, |url| {
				Request::get(url).xok()
			})
			.await;
		let limit = match described {
			Ok(response) => {
				response.json::<DescribeServer>().await?.blob_upload_limit
			}
			Err(err) if err.downcast_ref::<XrpcError>().is_some() => None,
			Err(err) => return Err(err),
		};
		*self
			.blob_limit
			.write()
			.unwrap_or_else(bevy::platform::sync::PoisonError::into_inner) = Some(limit);
		limit.xok()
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

	/// The spaces of `type` the account wrote in, its own alone where
	/// `authority` names it.
	async fn spaces(
		&self,
		r#type: Nsid,
		authority: Option<&Did>,
	) -> Result<Vec<SpaceRef>> {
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
					let mut request = Request::get(url)
						.with_param("spaceType", r#type.as_str())
						.with_param("limit", Self::PAGE);
					if let Some(authority) = authority {
						request =
							request.with_param("spaceDid", authority.as_str());
					}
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

/// The sync calls over the account's own repo in a space, through its
/// session: an account reading its own repo asks for no MAC.
impl XrpcPds {
	/// The credential the space this handle is scoped within is read
	/// through, for the host calls a session cannot make.
	fn writers_access(&self) -> Result<SpaceAccess> {
		match &self.foreign {
			Some(foreign) => foreign.access().clone().xok(),
			None => match self.space() {
				Some(space) => self.space_access(space).xok(),
				None => bevybail!(
					"{} is scoped to the public repo",
					self.describe()
				),
			},
		}
	}

	/// `body`'s commit, refused unless it is this repo's.
	fn own_commit(&self, body: &Value) -> Result<SpaceCommit> {
		let Some(space) = self.space() else {
			bevybail!("{} is scoped to the public repo", self.describe());
		};
		let commit = SpaceCommit::from_value(&body["commit"])?;
		commit.check(&self.did, space)?;
		commit.xok()
	}

	async fn commit(&self) -> Result<Option<SpaceCommit>> {
		match self.query("com.atproto.space.getLatestCommit", &[]).await {
			Ok(response) => {
				self.own_commit(&response.json::<Value>().await?)?.xsome()
			}
			Err(err) if XrpcError::is(&err, "RepoNotFound") => None,
			Err(err) => return Err(err),
		}
		.xok()
	}

	async fn ops(&self, since: Option<Tid>) -> Result<RepoOps> {
		let since = since.map(|since| since.to_string());
		let mut ops = Vec::new();
		let mut cursor: Option<SmolStr> = None;
		loop {
			let mut params = vec![("limit", Self::PAGE)];
			if let Some(since) = &since {
				params.push(("since", since.as_str()));
			}
			if let Some(cursor) = &cursor {
				params.push(("cursor", cursor.as_str()));
			}
			let page = self
				.query("com.atproto.space.listRepoOps", &params)
				.await?
				.json::<Value>()
				.await?;
			let commit = self.own_commit(&page)?;
			let listed = page["ops"]
				.as_list()?
				.iter()
				.map(|op| op.clone().into_serde::<RepoOp>())
				.collect::<Result<Vec<_>>>()?;
			let done = listed.is_empty();
			ops.extend(listed);
			cursor = page["cursor"].as_str().ok().map(SmolStr::new);
			if cursor.is_none() || done {
				return RepoOps { ops, commit }.xok();
			}
		}
	}

	async fn refs(&self) -> Result<Vec<StrongRef>> {
		let mut refs =
			self.paged::<SpaceRecordsPage>("com.atproto.space.listRecords", &[
				("excludeValues", "true"),
			])
			.await?
			.into_iter()
			.map(|record| {
				StrongRef::new(
					self.uri(&record.collection, &record.rkey),
					record.cid,
				)
			})
			.collect::<Vec<_>>();
		refs.sort_by_key(|reference| {
			RepoArchive::path(reference.uri.collection(), reference.uri.rkey())
		});
		refs.xok()
	}

	async fn archive(
		&self,
	) -> Result<Option<(SpaceCommit, Vec<ArchiveRecord>)>> {
		let Some(space) = self.space().cloned() else {
			bevybail!("{} is scoped to the public repo", self.describe());
		};
		match self.query("com.atproto.space.getRepo", &[]).await {
			Ok(response) => {
				RepoArchive::read(&response.bytes().await?, &self.did, &space)?
					.xsome()
			}
			Err(err) if XrpcError::is(&err, "RepoNotFound") => None,
			Err(err) => return Err(err),
		}
		.xok()
	}
}

impl PdsProvider for XrpcPds {
	fn box_clone(&self) -> Box<dyn PdsProvider> { Box::new(self.clone()) }

	fn id(&self) -> &'static str { Self::ID }

	fn describe(&self) -> String {
		match (self.space(), &self.foreign) {
			(Some(space), Some(foreign)) => format!(
				"{} {} reading {}'s repo in {space}",
				Self::ID,
				self.did,
				foreign.author()
			),
			(Some(space), None) => {
				format!("{} {} in {space}", Self::ID, self.did)
			}
			(None, _) => format!("{} {}", Self::ID, self.did),
		}
	}

	fn did(&self) -> &Did { &self.did }

	fn keeps_spaces(&self) -> bool {
		self.granted
			.as_deref()
			.is_none_or(|granted| AtprotoOAuth::is_of_spaces(granted))
	}

	/// Only a signed-in account's own repo proxies, never a read-only one
	/// or another member's.
	fn proxies(&self, aud: &str) -> bool { self.is_granted(aud, None) }

	fn proxies_call(&self, aud: &str, method: &str) -> bool {
		self.is_granted(aud, Some(method))
	}

	fn is_session(&self) -> bool {
		self.auth.is_some() && self.foreign.is_none()
	}

	fn assert_service(&self, aud: SmolStr) -> SendBoxedFuture<Result> {
		let resolver = self.resolver.clone();
		Box::pin(async move {
			let (did, name) = aud.split_once('#').unwrap_or((aud.as_str(), ""));
			let document = resolver.resolve(&Did::parse(did)?).await?;
			if document.service_named(name).is_none() {
				bevybail!("{did} answers as no `#{name}`");
			}
			OK
		})
	}

	fn proxy(
		&self,
		aud: SmolStr,
		request: Request,
	) -> SendBoxedFuture<Result<Response>> {
		let this = self.clone();
		Box::pin(async move { this.send_call(Some(&aud), request).await })
	}

	fn xrpc(&self, request: Request) -> SendBoxedFuture<Result<Response>> {
		let this = self.clone();
		Box::pin(async move { this.send_call(None, request).await })
	}

	fn scope(&self) -> &RepoScope { &self.scope }

	fn scoped(&self, scope: RepoScope) -> Result<Box<dyn PdsProvider>> {
		let foreign = match &scope {
			RepoScope::Space { space, author } if author != &self.did => Some(
				SpaceRepoReader::new(self.space_access(space), author.clone()),
			),
			_ => None,
		};
		let scoped: Box<dyn PdsProvider> = Box::new(Self {
			scope,
			foreign,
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
		Box::pin(async move {
			match &this.foreign {
				Some(foreign) => foreign.get_record(&collection, &rkey).await,
				None => this.get(collection, rkey).await,
			}
		})
	}

	fn put_record(
		&self,
		collection: Nsid,
		record: Rkeyed<AtprotoValue>,
		precondition: Precondition,
	) -> SendBoxedFuture<Result<StrongRef>> {
		let this = self.clone();
		Box::pin(async move {
			this.own("write a record")?;
			this.put(collection, record, precondition).await
		})
	}

	fn delete_record(
		&self,
		collection: Nsid,
		rkey: Rkey,
		precondition: Precondition,
	) -> SendBoxedFuture<Result> {
		let this = self.clone();
		Box::pin(async move {
			this.own("delete a record")?;
			let deleted = collection.clone();
			this.delete(collection, rkey, precondition)
				.await
				.map_err(|err| this.lacks(err, "action", "delete", &[deleted]))
		})
	}

	fn list_records(
		&self,
		collection: Nsid,
	) -> SendBoxedFuture<Result<Vec<RecordEntry>>> {
		let this = self.clone();
		Box::pin(async move {
			match &this.foreign {
				Some(foreign) => foreign.list_records(&collection).await,
				None => this.list(collection).await,
			}
		})
	}

	fn upload_blob(
		&self,
		origin: BlobOrigin,
		blob: BlobRef,
	) -> SendBoxedFuture<Result<BlobRef>> {
		let this = self.clone();
		Box::pin(async move {
			this.own("upload a blob")?;
			this.upload(origin, blob).await
		})
	}

	fn open_blob(
		&self,
		cid: Cid,
	) -> SendBoxedFuture<Result<Option<BlobContent>>> {
		let this = self.clone();
		Box::pin(async move {
			this.fetch(&cid)
				.await?
				.map(|response| BlobContent::Body(response.body))
				.xok()
		})
	}

	/// The blob asked for and its answer's body left unread, the protocol
	/// having no lighter way to ask for one.
	fn has_blob(&self, blob: BlobRef) -> SendBoxedFuture<Result<bool>> {
		let this = self.clone();
		Box::pin(async move { this.fetch(&blob.cid).await?.is_some().xok() })
	}

	fn blob_limit(&self) -> SendBoxedFuture<Result<Option<u64>>> {
		let this = self.clone();
		Box::pin(async move { this.describe_blob_limit().await })
	}

	fn list_blobs(&self) -> SendBoxedFuture<Result<Vec<Cid>>> {
		let this = self.clone();
		Box::pin(async move {
			match &this.foreign {
				Some(foreign) => foreign.list_blobs().await,
				None => this.blobs().await,
			}
		})
	}

	/// One pool per account on its PDS, whichever repo uploads: the
	/// author's, for another member's repo.
	fn blob_pool(&self) -> Option<SmolStr> {
		let owner = self
			.foreign
			.as_ref()
			.map_or(&self.did, SpaceRepoReader::author);
		Some(format!("{} {owner}", Self::ID).into())
	}

	fn apply_writes(
		&self,
		writes: Vec<RecordWrite>,
	) -> SendBoxedFuture<Result<Vec<Option<StrongRef>>>> {
		let this = self.clone();
		Box::pin(async move {
			this.own("apply writes")?;
			let mut written = Vec::new();
			for write in &writes {
				if !written.contains(write.collection()) {
					written.push(write.collection().clone());
				}
			}
			this.apply(writes)
				.await
				.map_err(|err| this.lacks(err, "action", "create", &written))
		})
	}

	fn clear_records(&self) -> SendBoxedFuture<Result> {
		let this = self.clone();
		Box::pin(async move {
			this.own("clear its records")?;
			this.clear().await
		})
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
		Box::pin(async move {
			this.create(policy)
				.await
				.map_err(|err| this.lacks(err, "manage", "create", &[]))
		})
	}

	fn update_space(&self, policy: SpacePolicy) -> SendBoxedFuture<Result> {
		let this = self.clone();
		Box::pin(async move {
			this.space_call(
				"com.atproto.space.updateSpace",
				value!({ "policy": (policy.value().clone().into_wire()) }),
			)
			.await
			.map_err(|err| this.lacks(err, "manage", "update", &[]))?;
			OK
		})
	}

	fn delete_space(&self) -> SendBoxedFuture<Result> {
		let this = self.clone();
		Box::pin(async move {
			this.space_call("com.atproto.space.deleteSpace", value!({}))
				.await
				.map_err(|err| this.lacks(err, "manage", "delete", &[]))?;
			OK
		})
	}

	fn put_members(
		&self,
		members: Vec<SpaceMember>,
	) -> SendBoxedFuture<Result> {
		let this = self.clone();
		Box::pin(async move {
			this.space_call(
				"com.atproto.memberspace.putMembers",
				value!({ "members": (Value::from_serde(&members)?) }),
			)
			.await?;
			OK
		})
	}

	fn remove_members(&self, members: Vec<Did>) -> SendBoxedFuture<Result> {
		let this = self.clone();
		Box::pin(async move {
			this.space_call(
				"com.atproto.memberspace.removeMembers",
				value!({ "dids": (Value::from_serde(&members)?) }),
			)
			.await?;
			OK
		})
	}

	fn list_members(&self) -> SendBoxedFuture<Result<Vec<SpaceMember>>> {
		let this = self.clone();
		Box::pin(async move {
			let Some(space) = this.space().map(ToString::to_string) else {
				bevybail!("{} is scoped to the public repo", this.describe());
			};
			#[derive(Deserialize)]
			struct Members {
				members: Vec<SpaceMember>,
			}
			this.call("com.atproto.memberspace.listMembers", true, |url| {
				Request::get(url).with_param("space", &space).xok()
			})
			.await?
			.json::<Members>()
			.await?
			.members
			.xok()
		})
	}

	fn list_spaces(
		&self,
		r#type: Nsid,
	) -> SendBoxedFuture<Result<Vec<SpaceRef>>> {
		let this = self.clone();
		Box::pin(async move { this.spaces(r#type, Some(&this.did)).await })
	}

	fn written_spaces(
		&self,
		r#type: Nsid,
	) -> SendBoxedFuture<Result<Vec<SpaceRef>>> {
		let this = self.clone();
		Box::pin(async move {
			this.spaces(r#type, None)
				.await?
				.into_iter()
				.filter(|space| space.authority != this.did)
				.collect::<Vec<_>>()
				.xok()
		})
	}

	fn remove_writer(&self, repo: Did) -> SendBoxedFuture<Result> {
		let this = self.clone();
		Box::pin(async move {
			this.space_call(
				"com.atproto.space.removeWriter",
				value!({ "repo": (repo.as_str()) }),
			)
			.await
			.map_err(|err| this.lacks(err, "manage", "update", &[]))?;
			OK
		})
	}

	fn latest_commit(&self) -> SendBoxedFuture<Result<Option<SpaceCommit>>> {
		let this = self.clone();
		Box::pin(async move {
			match &this.foreign {
				Some(foreign) => foreign.latest_commit().await,
				None => this.commit().await,
			}
		})
	}

	fn list_repo_ops(
		&self,
		since: Option<Tid>,
	) -> SendBoxedFuture<Result<RepoOps>> {
		let this = self.clone();
		Box::pin(async move {
			match &this.foreign {
				Some(foreign) => foreign.list_repo_ops(since).await,
				None => this.ops(since).await,
			}
		})
	}

	fn get_repo(
		&self,
	) -> SendBoxedFuture<Result<Option<(SpaceCommit, Vec<ArchiveRecord>)>>> {
		let this = self.clone();
		Box::pin(async move {
			match &this.foreign {
				Some(foreign) => foreign.get_repo().await,
				None => this.archive().await,
			}
		})
	}

	fn list_refs(&self) -> SendBoxedFuture<Result<Vec<StrongRef>>> {
		let this = self.clone();
		Box::pin(async move {
			match &this.foreign {
				Some(foreign) => foreign.list_refs().await,
				None => this.refs().await,
			}
		})
	}

	fn list_writers(&self) -> SendBoxedFuture<Result<Vec<WriterState>>> {
		let this = self.clone();
		Box::pin(async move { this.writers_access()?.list_writers().await })
	}

	fn register_sync(
		&self,
		registration: SyncRegistration,
	) -> SendBoxedFuture<Result> {
		let this = self.clone();
		Box::pin(
			async move { this.writers_access()?.register(registration).await },
		)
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
		.with_sign_in()
	}

	/// The errors a server names a call by when its session was never
	/// granted it: the reference PDS, a group's host, and OAuth's own.
	const UNGRANTED: [&'static str; 3] =
		["ScopeMissing", "ScopeMissingError", "insufficient_scope"];

	/// Say what grants a call the session was not signed in for: a session
	/// holds what its login asked for, so one kept from before a runtime
	/// asked for more signs in once more.
	fn with_sign_in(mut self) -> Self {
		if Self::UNGRANTED.contains(&self.error.as_str()) {
			self.message = format!(
				"{} (this session was not granted it: sign in again with \
				 `beet atproto/login`)",
				self.message
			);
		}
		self
	}

	/// The errors a server names a call by when the account may not make it
	/// whatever its session was granted: a group's member whose roles hold
	/// no permission of it, or an account a space's policy lets in to less.
	const FORBIDDEN: [&'static str; 2] = ["Forbidden", "NotAuthorized"];

	/// Whether the account itself may not make the call, rather than its
	/// session.
	pub fn is_forbidden(&self) -> bool {
		Self::FORBIDDEN.contains(&self.error.as_str())
	}

	/// Whether `err` is a server refusing a call its session was never
	/// granted.
	pub fn is_ungranted(err: &BevyError) -> bool {
		err.downcast_ref::<Self>()
			.is_some_and(|err| Self::UNGRANTED.contains(&err.error.as_str()))
	}

	/// Whether the server refuses the record written as it is, which says
	/// nothing of any other.
	pub fn is_of_record(&self) -> bool {
		["InvalidRequest", "InvalidRecord"].contains(&self.error.as_str())
			|| self.status == StatusCode::CONTENT_TOO_LARGE
	}

	/// This refusal, `message` said after the server's own.
	pub(super) fn with_message(
		mut self,
		message: impl core::fmt::Display,
	) -> Self {
		self.message = format!("{} ({message})", self.message);
		self
	}

	/// This refusal naming the `permission` the call needed, and who gives
	/// it: a sign in where the session lacks it, and where the account does,
	/// whoever gives its roles.
	fn needing(self, permission: &str) -> Self {
		if Self::UNGRANTED.contains(&self.error.as_str()) {
			return self.with_message(format!("it needs `{permission}`"));
		}
		if self.is_forbidden() {
			return self.with_message(format!(
				"it needs `{permission}`, which none of the roles this \
				 session acts by holds: an admin gives it with \
				 `beet roles/set`"
			));
		}
		self
	}

	/// Whether a server asked for a file says it has none, rather than that
	/// it could not answer. Not every one names that as the protocol does.
	pub(super) fn is_of_lost_file(&self) -> bool {
		self.error == "BlobNotFound"
			|| (self.status == StatusCode::NOT_FOUND
				&& !["", "RepoNotFound"].contains(&self.error.as_str()))
			|| self.message.to_lowercase().contains("blob not found")
	}

	/// Whether `err` is a server saying it has no such method.
	pub fn is_lacking(err: &BevyError) -> bool {
		err.downcast_ref::<Self>().is_some_and(|error| {
			error.status == StatusCode::NOT_IMPLEMENTED
				|| error.error == "MethodNotImplemented"
		})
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
	#[serde(default)]
	value: Option<AtprotoValue>,
}

#[derive(Deserialize)]
struct ListBlobsPage {
	#[serde(default)]
	cursor: Option<SmolStr>,
	cids: Vec<Cid>,
}

/// `describeServer`'s answer, its blob limit alone read.
#[derive(Deserialize)]
struct DescribeServer {
	#[serde(default, rename = "blobUploadLimit")]
	blob_upload_limit: Option<u64>,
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
