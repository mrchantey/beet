//! A reader's credential for one space, and the requests it signs.
use crate::prelude::*;
use alloc::sync::Arc;
use beet_core::prelude::*;

/// A reader's access to one space through its authority (proposal 0016,
/// "Access control"): the space credential a read of any repo in the space
/// presents, minted by the space's host and held until shortly before it
/// lapses.
///
/// To mint one, the reader's own PDS issues a delegation token
/// (`getDelegationToken`, through the reader's session) saying the app acts
/// for the reader, and the space's host (the authority's PDS, found through
/// its did document) answers `authorizeSpaceSync` with a credential bound to
/// a P-256 key generated for it alone and discarded with it. A reader with
/// no session presents no delegation token, which only a space whose policy
/// reads publicly (a `publicRead` memberspace) accepts.
///
/// Every request it [`sign`](Self::sign)s carries the credential, its
/// audience (the repo's owner for a repo call, the authority for a host
/// call) and the RFC 9421 signature binding the two to the key
/// ([`CredentialSignature`]). A registration ([`register`](Self::register))
/// rides each authorization, so a syncer's notifications last as long as
/// its credential does. Clones share the credential.
#[derive(Clone)]
pub struct SpaceAccess {
	space: SpaceRef,
	/// The reader's public repo handle, whose session asks for delegation
	/// tokens; `None` reads anonymously.
	reader: Option<Arc<XrpcPds>>,
	/// The space's authority, whose PDS hosts the space.
	authority: KeptIdentity,
	registration: Arc<RwLock<Option<SyncRegistration>>>,
	held: Arc<async_lock::Mutex<Option<HeldCredential>>>,
	clock: fn() -> Timestamp,
}

/// A credential and the key it binds.
#[derive(Clone)]
struct HeldCredential {
	token: SpaceToken,
	key: Es256Key,
}

impl core::fmt::Debug for SpaceAccess {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.debug_struct("SpaceAccess")
			.field("space", &self.space)
			.field(
				"reader",
				&self.reader.as_ref().map(|reader| reader.did().clone()),
			)
			.finish_non_exhaustive()
	}
}

impl SpaceAccess {
	/// How long before a credential lapses it is replaced, in seconds.
	const REFRESH_WINDOW: u64 = 60;

	/// Anonymous access to `space`, resolving dids through `resolver`.
	pub fn new(space: SpaceRef, resolver: DidResolver) -> Self {
		Self {
			authority: KeptIdentity::new(space.authority.clone(), resolver),
			space,
			reader: None,
			registration: default(),
			held: default(),
			clock: Timestamp::now,
		}
	}

	/// Access for the account `reader` signs in as.
	pub fn with_reader(mut self, reader: XrpcPds) -> Self {
		self.reader = Some(Arc::new(reader));
		self
	}

	/// Read time from `clock`, a test's stand-in.
	pub fn with_clock(mut self, clock: fn() -> Timestamp) -> Self {
		self.clock = clock;
		self
	}

	/// The space.
	pub fn space(&self) -> &SpaceRef { &self.space }

	/// The resolver dids are resolved through.
	pub fn resolver(&self) -> &DidResolver { self.authority.resolver() }

	/// Pass `registration` with every authorization from now on, and
	/// authorize again so the host registers it now.
	pub async fn register(&self, registration: SyncRegistration) -> Result {
		*self
			.registration
			.write()
			.unwrap_or_else(bevy::platform::sync::PoisonError::into_inner) =
			Some(registration);
		self.reauthorize().await
	}

	/// The registration every authorization carries, if any.
	pub fn registration(&self) -> Option<SyncRegistration> {
		self.registration
			.read()
			.unwrap_or_else(bevy::platform::sync::PoisonError::into_inner)
			.clone()
	}

	/// The space's host, the authority's PDS.
	pub async fn host(&self) -> Result<SmolStr> { self.authority.host().await }

	/// Drop the held credential, so the next request mints a fresh one: a
	/// host refused it, or it was revoked.
	pub async fn invalidate(&self) { *self.held.lock().await = None; }

	/// Mint a fresh credential now, the registration with it.
	pub async fn reauthorize(&self) -> Result {
		let mut held = self.held.lock().await;
		*held = Some(self.authorize().await?);
		OK
	}

	/// The credential held, minted first when there is none or it lapses
	/// within [`REFRESH_WINDOW`](Self::REFRESH_WINDOW).
	async fn credential(&self) -> Result<HeldCredential> {
		let mut held = self.held.lock().await;
		let now = SpaceToken::secs((self.clock)());
		if let Some(current) = held.as_ref()
			&& current.token.exp()? > now + Self::REFRESH_WINDOW
		{
			return current.clone().xok();
		}
		let fresh = self.authorize().await?;
		*held = Some(fresh.clone());
		fresh.xok()
	}

	/// The id of the credential held, `None` before the first, how a test
	/// sees a refresh.
	pub async fn credential_id(&self) -> Option<SmolStr> {
		self.held
			.lock()
			.await
			.as_ref()
			.map(|held| SmolStr::new(held.token.jti()))
	}

	/// Ask the space's host for a credential bound to a fresh key, its new
	/// one where the authority has moved.
	async fn authorize(&self) -> Result<HeldCredential> {
		loop {
			let host = self.host().await?;
			match self.authorize_at(&host).await {
				Err(err) if self.authority.has_moved(&host, &err).await => {}
				answer => return answer,
			}
		}
	}

	async fn authorize_at(&self, host: &str) -> Result<HeldCredential> {
		let key = Es256Key::generate()?;
		let bound = DidKey::of(&key);
		let mut body = value!({
			"space": (self.space.to_string()),
			"credentialKey": (bound.to_string()),
		});
		if let Some(token) = self.delegation_token().await? {
			body.insert("delegationToken", token.as_str())?;
		}
		if let Some(registration) = self.registration() {
			body.insert("notify", registration.to_value())?;
		}
		let method = "com.atproto.space.authorizeSpaceSync";
		let response =
			Request::post(format!("{host}{}", Nsid::xrpc_path(method)))
				.with_json_body(&body)?
				.send()
				.await?;
		if !response.status().is_ok() {
			let refusal = XrpcError::read(method, response).await;
			return Err(match refusal.error.as_str() {
				"SpaceNotFound" => refusal.with_message(
					"a space that does not let this reader in answers as one \
					 that is not there",
				),
				_ => refusal,
			}
			.into());
		}
		let answer = response.json::<AuthorizeAnswer>().await?;
		let token =
			SpaceToken::parse(SpaceTokenKind::Credential, &answer.credential)?;
		if token.bound()? != bound {
			bevybail!("the space's host bound the credential to another key");
		}
		if token.sub()? != self.space {
			bevybail!(
				"the space's host answered a credential for another space"
			);
		}
		HeldCredential { token, key }.xok()
	}

	/// A delegation token from the reader's PDS, `None` reading anonymously.
	async fn delegation_token(&self) -> Result<Option<SmolStr>> {
		let Some(reader) = &self.reader else {
			return Ok(None);
		};
		let space = self.space.to_string();
		reader
			.call("com.atproto.space.getDelegationToken", true, |url| {
				Request::get(url).with_param("space", &space).xok()
			})
			.await?
			.json::<DelegationAnswer>()
			.await?
			.token
			.xsome()
			.xok()
	}

	/// `request` presenting the credential to `audience`, signed by its key.
	pub async fn sign(
		&self,
		request: Request,
		audience: &Did,
	) -> Result<Request> {
		let held = self.credential().await?;
		let mut request = request;
		for (name, value) in CredentialSignature::headers(
			&held.token.jwt,
			audience.as_str(),
			&held.key,
		)? {
			request = request.with_header_raw(name, &value);
		}
		request.xok()
	}

	/// The space's writer set (`listWriters` at the space's host),
	/// cursored to exhaustion.
	pub async fn list_writers(&self) -> Result<Vec<WriterState>> {
		loop {
			let host = self.host().await?;
			match self.list_writers_at(&host).await {
				Err(err) if self.authority.has_moved(&host, &err).await => {}
				answer => return answer,
			}
		}
	}

	async fn list_writers_at(&self, host: &str) -> Result<Vec<WriterState>> {
		let method = "com.atproto.space.listWriters";
		let url = format!("{host}{}", Nsid::xrpc_path(method));
		let space = self.space.to_string();
		let mut writers = Vec::new();
		let mut cursor: Option<SmolStr> = None;
		loop {
			let page = self
				.send_signed(method, &self.space.authority, || {
					let request = Request::get(url.as_str())
						.with_param("space", &space)
						.with_param("limit", "100");
					match &cursor {
						Some(cursor) => request.with_param("cursor", cursor),
						None => request,
					}
					.xok()
				})
				.await?
				.json::<Value>()
				.await?;
			let repos = page["repos"].as_list()?;
			for repo in repos {
				// a removed repo has left the writer set
				if repo["$type"].as_str().ok()
					== Some(SpaceNotice::REPO_REMOVED)
				{
					continue;
				}
				writers.push(WriterState::from_value(repo)?);
			}
			cursor = page["cursor"].as_str().ok().map(SmolStr::new);
			if cursor.is_none() || repos.is_empty() {
				return writers.xok();
			}
		}
	}

	/// Send the request `build` makes, signed for `audience`, minting a
	/// fresh credential and sending once more when the host refuses the
	/// held one; a refusal is the call's [`XrpcError`].
	async fn send_signed(
		&self,
		method: &str,
		audience: &Did,
		build: impl Fn() -> Result<Request>,
	) -> Result<Response> {
		let mut response = self.sign(build()?, audience).await?.send().await?;
		if response.status() == StatusCode::UNAUTHORIZED {
			self.invalidate().await;
			response = self.sign(build()?, audience).await?.send().await?;
		}
		match response.status().is_ok() {
			true => response.xok(),
			false => Err(XrpcError::read(method, response).await.into()),
		}
	}
}

#[derive(Deserialize)]
struct AuthorizeAnswer {
	credential: SmolStr,
}

#[derive(Deserialize)]
struct DelegationAnswer {
	token: SmolStr,
}
