//! [`AtprotoSignIn`]: the sign in that makes an [`AtprotoSession`], and
//! [`PendingSignIn`], one waiting on its person's consent.
use crate::prelude::*;
use alloc::sync::Arc;
use beet_core::prelude::*;

/// One atproto OAuth sign in, as the spec's flow has it: the account
/// resolved to its PDS and that PDS to its authorization server, a fresh DPoP
/// key, a pushed authorization request with PKCE and state, the person's
/// consent in a browser, then the code redeemed and the answer checked
/// against the account asked for and the server that answered.
///
/// It is two halves, since the consent happens elsewhere:
/// [`begin`](Self::begin) answers a [`PendingSignIn`], which
/// [`finish`](PendingSignIn::finish)es with the address the consent landed
/// on, in another process where need be, ie the page a browser returns to.
/// At a terminal `login` runs both: a [`public`](Self::public) one listens on
/// a loopback redirect, and a [`confidential`](Self::confidential) one
/// redirects to its site, whose address the operator pastes.
#[derive(Clone)]
pub struct AtprotoSignIn {
	/// Whose sign in it is.
	subject: SignInSubject,
	/// The client `login` signs in as, where not a public one.
	#[cfg_attr(
		not(all(feature = "server", not(target_arch = "wasm32"))),
		expect(dead_code, reason = "only a terminal's `login` reads it")
	)]
	confidential: Option<OAuthConfidential>,
	scope: SmolStr,
	resolver: DidResolver,
	handles: HandleResolver,
	pds: Option<SmolStr>,
	fragment: bool,
	/// What its answer hands back, a random one where none was given.
	state: Option<OAuthState>,
	/// Which addresses it may be sent to, `None` for any a person's own
	/// device may.
	outbound: Option<Outbound>,
	present: LoginPresenter,
	clock: fn() -> Timestamp,
}

/// Whose sign in an [`AtprotoSignIn`] is.
#[derive(Debug, Clone)]
enum SignInSubject {
	/// An account that is, by its handle or did.
	Account(SmolStr),
	/// One made as it is signed in to, at the PDS or group host of this url.
	New(SmolStr),
}

/// How a login shows the person the authorization url, answering the
/// address the browser landed on where the redirect does not come back here.
type LoginPresenter = Arc<
	dyn 'static
		+ Send
		+ Sync
		+ Fn(String) -> SendBoxedFuture<Result<Option<String>>>,
>;

impl AtprotoSignIn {
	/// A person's sign in to `account` (a handle or a did) as an
	/// [`OAuthPublic`] client.
	pub fn public(account: impl Into<SmolStr>) -> Self {
		Self {
			subject: SignInSubject::Account(account.into()),
			confidential: None,
			scope: AtprotoOAuth::SCOPE.into(),
			resolver: default(),
			handles: default(),
			pds: None,
			fragment: false,
			state: None,
			outbound: None,
			present: Arc::new(|url| Box::pin(Self::open(url, false))),
			clock: Timestamp::now,
		}
	}

	/// A sign in to an account it makes on the way (`prompt=create`), at the
	/// PDS or the group host at `host`, whose pages ask what it is called: a
	/// group's founder signs in as the group they made.
	pub fn create(host: impl Into<SmolStr>) -> Self {
		Self {
			subject: SignInSubject::New(host.into()),
			..Self::public("")
		}
	}

	/// What `provider` says of the accounts it gives.
	///
	/// ## Errors
	/// Errors with a [`ProviderLack`] where it begins none for a person sent
	/// there by an app.
	pub async fn offer(provider: &str) -> Result<AccountOffer> {
		Self::offer_by(provider, None).await
	}

	/// [`offer`](Self::offer), sent only where `outbound` allows.
	pub(crate) async fn offer_by(
		provider: &str,
		outbound: Option<Outbound>,
	) -> Result<AccountOffer> {
		let pds = ProviderLack::address(provider)?;
		if let Some(outbound) = outbound {
			outbound.check(&Url::parse(&pds)?)?;
		}
		Self::beginner(&pds, outbound).await?;
		let request = Request::get(format!(
			"{pds}/xrpc/com.atproto.server.describeServer"
		));
		let described = ProviderLack::send(request)
			.await?
			.into_result()
			.await?
			.json::<Value>()
			.await?;
		let asks = |name: &str| described[name].as_bool().unwrap_or_default();
		// a page follows these, so nothing but a page's address will do
		let link = |name: &str| {
			described["links"][name]
				.as_str()
				.ok()
				.filter(|url| url.starts_with("https://"))
				.map(SmolStr::new)
		};
		AccountOffer {
			provider: ProviderLack::host(&pds),
			invited: asks("inviteCodeRequired"),
			phone: asks("phoneVerificationRequired"),
			domains: described["availableUserDomains"]
				.as_list()
				.into_iter()
				.flatten()
				.filter_map(|domain| domain.as_str().ok().map(SmolStr::new))
				.collect(),
			terms: link("termsOfService"),
			privacy: link("privacyPolicy"),
		}
		.xok()
	}

	/// The authorization server of `pds`, which begins accounts.
	async fn beginner(
		pds: &str,
		outbound: Option<Outbound>,
	) -> Result<AuthorizationServer> {
		let server = AuthorizationServer::discover_by(pds, outbound).await?;
		match server.creates_accounts() {
			true => server.xok(),
			false => Err(ProviderLack::new(
				pds,
				"begins no account for someone sent by an app, so begin one \
				 on its own site and sign in with its handle",
			)
			.into()),
		}
	}

	/// The one interactive consent of `client`, an unattended deploy's
	/// [`OAuthConfidential`] client, for `account`.
	pub fn confidential(
		account: impl Into<SmolStr>,
		client: OAuthConfidential,
	) -> Self {
		Self {
			confidential: Some(client),
			present: Arc::new(|url| Box::pin(Self::open(url, true))),
			..Self::public(account)
		}
	}

	/// Ask for `scope` rather than [`AtprotoOAuth::SCOPE`].
	pub fn with_scope(mut self, scope: impl Into<SmolStr>) -> Self {
		self.scope = scope.into();
		self
	}

	/// Pin the account's PDS rather than resolving it, a test's stand-in.
	pub fn with_pds(mut self, pds: impl Into<SmolStr>) -> Self {
		self.pds = Some(pds.into());
		self
	}

	/// Ask for the answer in the redirect's fragment, which a browser sends
	/// to no host, where the server offers it.
	pub fn with_fragment(mut self) -> Self {
		self.fragment = true;
		self
	}

	/// Have the answer hand back `state` rather than one of its own.
	pub fn with_state(mut self, state: OAuthState) -> Self {
		self.state = Some(state);
		self
	}

	/// Be sent only where `outbound` allows, for a server signing in whoever
	/// asks.
	pub(crate) fn with_outbound(mut self, outbound: Outbound) -> Self {
		self.outbound = Some(outbound);
		self
	}

	/// Resolve dids through `resolver`.
	pub fn with_resolver(mut self, resolver: DidResolver) -> Self {
		self.resolver = resolver;
		self
	}

	/// Resolve handles through `handles`.
	pub fn with_handles(mut self, handles: HandleResolver) -> Self {
		self.handles = handles;
		self
	}

	/// Show the authorization url through `present` rather than the
	/// operator, a test's browser.
	pub fn with_presenter(
		mut self,
		present: impl 'static
		+ Send
		+ Sync
		+ Fn(String) -> SendBoxedFuture<Result<Option<String>>>,
	) -> Self {
		self.present = Arc::new(present);
		self
	}

	/// Read time from `clock`, a test's stand-in.
	pub fn with_clock(mut self, clock: fn() -> Timestamp) -> Self {
		self.clock = clock;
		self
	}

	/// The operator's view: the url opened, and for a redirect that lands
	/// elsewhere the address asked for.
	async fn open(url: String, paste: bool) -> Result<Option<String>> {
		let subject = "an atproto sign in";
		match paste {
			true => OAuthBrowser::open_and_paste(subject, &url).await?.xsome(),
			false => {
				OAuthBrowser::open(subject, &url).await?;
				None
			}
		}
		.xok()
	}

	/// The did of the existing `account`, the handle it was named by and its
	/// PDS.
	async fn identity(
		&self,
		account: &str,
	) -> Result<(Did, Option<SmolStr>, SmolStr)> {
		// a handle as people write it, ie pasted from a profile
		let account = account.trim().trim_start_matches('@');
		let (did, handle) = match account.starts_with("did:") {
			true => (Did::parse(account)?, None),
			false => {
				let handle = SmolStr::new(account.to_ascii_lowercase());
				// each place the handle itself names
				let lenders = HandleResolver::lenders(&handle)
					.into_iter()
					.map(|host| format!("https://{host}"))
					.collect::<Vec<_>>();
				OutboundHosts::allow_found(lenders.iter().map(String::as_str));
				(self.handles.resolve(&handle).await?, Some(handle))
			}
		};
		OutboundHosts::allow_account(&did);
		let pds = match &self.pds {
			Some(pds) => pds.clone(),
			None => {
				let document = self.resolver.resolve(&did).await?;
				if let Some(handle) = &handle {
					document.check_handle(handle)?;
				}
				document.pds_endpoint()?
			}
		};
		(did, handle, pds).xok()
	}

	/// Begin the sign in as `client`, whose consent redirects to
	/// `redirect_uri`: the account resolved, a fresh key made and the request
	/// pushed to its server, leaving the person to consent at the answer's
	/// [`url`](PendingSignIn::url).
	///
	/// ## Errors
	/// Errors where the account does not resolve or its server refuses, and
	/// for a new one where the host makes none this way.
	pub async fn begin(
		&self,
		client: AtprotoClient,
		redirect_uri: impl Into<SmolStr>,
	) -> Result<PendingSignIn> {
		let (did, handle, server) = match &self.subject {
			SignInSubject::Account(account) => {
				let (did, handle, pds) = self.identity(account).await?;
				let server =
					AuthorizationServer::discover_by(&pds, self.outbound)
						.await?;
				(Some(did), handle, server)
			}
			SignInSubject::New(host) => {
				OutboundHosts::allow_found([host.as_str()]);
				(None, None, Self::beginner(host, self.outbound).await?)
			}
		};
		let dpop_key = DpopKey::generate().await?;
		let pkce = Pkce::new()?;
		let state = match &self.state {
			Some(state) => state.clone(),
			None => OAuthState::new()?,
		};
		let redirect_uri = redirect_uri.into();
		let now = (self.clock)();
		let mut params = vec![
			("response_type", "code".to_string()),
			("code_challenge", pkce.challenge().to_string()),
			("code_challenge_method", Pkce::METHOD.to_string()),
			("state", state.as_str().to_string()),
			("redirect_uri", redirect_uri.to_string()),
			("scope", self.scope.to_string()),
		];
		params.push(match &did {
			Some(did) => (
				"login_hint",
				handle.clone().unwrap_or_else(|| did.as_str().into()).into(),
			),
			None => ("prompt", AuthorizationServer::CREATE.to_string()),
		});
		if self.fragment && server.answers_in_fragment() {
			params.push((
				"response_mode",
				AuthorizationServer::FRAGMENT.to_string(),
			));
		}
		params.extend(client.authentication(&server, now)?);
		let request_uri =
			server.push(&params, &dpop_key, &default(), now).await?;
		PendingSignIn {
			did,
			resolver: self.resolver.clone(),
			outbound: self.outbound,
			handle,
			server,
			client,
			redirect_uri,
			request_uri,
			pkce,
			state,
			dpop_key: dpop_key.kept(),
			begun: now,
		}
		.xok()
	}

	/// Sign in, the loopback receiver spawned in `world`.
	#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
	pub async fn login(&self, world: &AsyncWorld) -> Result<AtprotoSession> {
		let (pending, receiver) = match &self.confidential {
			Some(client) => {
				let redirect_uri = client.redirect_uri();
				let client = AtprotoClient::OauthConfidential(client.clone());
				(self.begin(client, redirect_uri).await?, None)
			}
			None => {
				let receiver = LoopbackRedirect::open(world).await?;
				let client =
					AtprotoClient::OauthPublic(OAuthPublic::new(&self.scope));
				let pending =
					self.begin(client, receiver.redirect_uri()).await?;
				(pending, Some(receiver))
			}
		};
		let landed = (self.present)(pending.url()).await?;
		match (receiver, landed) {
			(Some(receiver), _) => {
				let code = receiver.wait(pending.state()).await?;
				pending.redeem(code, (self.clock)()).await
			}
			(None, Some(landed)) => {
				pending.finish(&landed, (self.clock)()).await
			}
			(None, None) => {
				bevybail!(
					"the sign in answered no redirect to read the code from"
				)
			}
		}
	}
}

/// A sign in waiting on the person's consent, everything its answer is
/// redeemed with: the state it must hand back, the code verifier and the key
/// its session is bound to. As secret as a session where it carries its key,
/// so it is kept in a [`SecretStore`] and never printed.
#[derive(Clone, Serialize, Deserialize)]
pub struct PendingSignIn {
	/// The account asked for, `None` for one the consent makes.
	did: Option<Did>,
	/// Resolves an account the consent made.
	#[serde(default)]
	resolver: DidResolver,
	/// Where a server signing in whoever is connected to it may be sent.
	#[serde(default)]
	outbound: Option<Outbound>,
	handle: Option<SmolStr>,
	server: AuthorizationServer,
	client: AtprotoClient,
	redirect_uri: SmolStr,
	request_uri: SmolStr,
	pkce: Pkce,
	state: OAuthState,
	dpop_key: KeptDpopKey,
	begun: Timestamp,
}

impl core::fmt::Debug for PendingSignIn {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.debug_struct("PendingSignIn")
			.field("did", &self.did)
			.field("begun", &self.begun)
			.finish_non_exhaustive()
	}
}

impl PendingSignIn {
	/// Where the person consents.
	pub fn url(&self) -> String {
		self.server
			.authorize_url(&self.client.client_id(), &self.request_uri)
	}

	/// The value its answer hands back.
	pub fn state(&self) -> &OAuthState { &self.state }

	/// When it began.
	pub fn begun(&self) -> Timestamp { self.begun }

	/// The session `landed`, the address the consent redirected to, is good
	/// for at `now`.
	///
	/// ## Errors
	/// Errors where the person or the server refused, where the answer is
	/// another sign in's or another server's, and where the session is not
	/// the account's asked for.
	pub async fn finish(
		self,
		landed: &str,
		now: Timestamp,
	) -> Result<AtprotoSession> {
		let code = AuthorizationCode::from_redirect(landed, &self.state)?;
		self.redeem(code, now).await
	}

	/// The session `code` is good for at `now`.
	pub(super) async fn redeem(
		self,
		code: AuthorizationCode,
		now: Timestamp,
	) -> Result<AtprotoSession> {
		if code.issuer.as_deref() != Some(self.server.issuer.as_str()) {
			bevybail!(
				"the redirect was issued by {}, not the {} asked",
				code.issuer.as_deref().unwrap_or("no server"),
				self.server.issuer
			);
		}
		let mut params = vec![
			("grant_type", "authorization_code".to_string()),
			("code", code.code.to_string()),
			("redirect_uri", self.redirect_uri.to_string()),
			("code_verifier", self.pkce.verifier().to_string()),
		];
		params.extend(self.client.authentication(&self.server, now)?);
		let dpop_key = self.dpop_key.open().await?;
		let answer = self
			.server
			.send_form::<TokenResponse>(
				&self.server.token_endpoint,
				&params,
				&dpop_key,
				&default(),
				now,
			)
			.await?;
		let handle = match &self.did {
			Some(did) => {
				answer.check(did)?;
				self.handle.clone()
			}
			None => {
				answer.check(&answer.sub)?;
				self.made(&answer.sub).await?
			}
		};
		AtprotoSession::new(self.client, self.server, &dpop_key, answer, now)
			.with_handle(handle)
			.xok()
	}

	/// The handle of `did`, the account the server says it made: a server
	/// answers for the accounts it hosts alone, so the did's own document
	/// must lead back to it.
	async fn made(&self, did: &Did) -> Result<Option<SmolStr>> {
		let document = self.resolver.resolve(did).await?;
		let issuer = AuthorizationServer::discover_by(
			&document.pds_endpoint()?,
			self.outbound,
		)
		.await?
		.issuer;
		if issuer != self.server.issuer {
			bevybail!(
				"{} signed in {did}, which signs in at {issuer}",
				self.server.issuer
			);
		}
		document.handle().map(SmolStr::new).xok()
	}

	/// Let go of a sign in never finished, and the key made for it.
	pub async fn abandon(&self) -> Result { self.dpop_key.forget().await }
}
