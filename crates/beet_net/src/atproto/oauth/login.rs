//! [`AtprotoSignIn`]: the sign in that makes an [`AtprotoSession`].
use crate::prelude::*;
use alloc::sync::Arc;
use beet_core::prelude::*;

/// One atproto OAuth sign in, as the spec's flow has it: the account
/// resolved to its PDS and that PDS to its authorization server, a fresh DPoP
/// key, a pushed authorization request with PKCE and state, the person's
/// consent in a browser, then the code redeemed and the answer checked
/// against the account asked for and the server that answered.
///
/// A [`public`](Self::public) login listens on a [`LoopbackRedirect`]; a
/// [`confidential`](Self::confidential) one redirects to its site, and the
/// operator pastes the address the browser landed on.
#[derive(Clone)]
pub struct AtprotoSignIn {
	account: SmolStr,
	confidential: Option<OAuthConfidential>,
	scope: SmolStr,
	resolver: DidResolver,
	handles: HandleResolver,
	pds: Option<SmolStr>,
	present: LoginPresenter,
	clock: fn() -> Timestamp,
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
			account: account.into(),
			confidential: None,
			scope: AtprotoOAuth::SCOPE.into(),
			resolver: default(),
			handles: default(),
			pds: None,
			present: Arc::new(|url| Box::pin(Self::open(url, false))),
			clock: Timestamp::now,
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
		OAuthBrowser::open("an atproto sign in", &url).await?;
		if !paste {
			return Ok(None);
		}
		OperatorPrompt::ask(
			OperatorAsk::secret_line(
				"an atproto sign in",
				"once approved, paste the address the browser landed on:",
			)
			.with_instead("run the login in a terminal"),
		)
		.await?
		.xsome()
		.xok()
	}

	/// The account's did and PDS.
	async fn identity(&self) -> Result<(Did, SmolStr)> {
		let did = match self.account.starts_with("did:") {
			true => Did::parse(&self.account)?,
			false => self.handles.resolve(&self.account).await?,
		};
		let pds = match &self.pds {
			Some(pds) => pds.clone(),
			None => self.resolver.resolve(&did).await?.pds_endpoint()?,
		};
		(did, pds).xok()
	}

	/// Sign in, the loopback receiver spawned in `world`.
	pub async fn login(&self, world: &AsyncWorld) -> Result<AtprotoSession> {
		let (did, pds) = self.identity().await?;
		let server = AuthorizationServer::discover(&pds).await?;
		let dpop_key = Es256Key::generate()?;
		let nonce = DpopNonce::default();
		let pkce = Pkce::new()?;
		let state = OAuthState::new()?;
		let (client, redirect_uri, receiver) = match &self.confidential {
			Some(client) => (
				AtprotoClient::OauthConfidential(client.clone()),
				client.redirect_uri(),
				None,
			),
			None => {
				let receiver = LoopbackRedirect::open(world).await?;
				(
					AtprotoClient::OauthPublic(OAuthPublic::new(&self.scope)),
					receiver.redirect_uri(),
					Some(receiver),
				)
			}
		};
		let now = (self.clock)();
		let mut params = vec![
			("response_type", "code".to_string()),
			("code_challenge", pkce.challenge().to_string()),
			("code_challenge_method", Pkce::METHOD.to_string()),
			("state", state.as_str().to_string()),
			("redirect_uri", redirect_uri.clone()),
			("scope", self.scope.to_string()),
			("login_hint", self.account.to_string()),
		];
		params.extend(client.authentication(&server, now)?);
		let request_uri = server
			.push(&Self::borrowed(&params), &dpop_key, &nonce, now)
			.await?;
		let landed = (self.present)(
			server.authorize_url(&client.client_id(), &request_uri),
		)
		.await?;
		let code = match (receiver, landed) {
			(Some(receiver), _) => receiver.wait(&state).await?,
			(None, Some(landed)) => {
				AuthorizationCode::from_redirect(&landed, &state)?
			}
			(None, None) => {
				bevybail!(
					"the sign in answered no redirect to read the code from"
				)
			}
		};
		if code.issuer.as_deref() != Some(server.issuer.as_str()) {
			bevybail!(
				"the redirect was issued by {}, not the {} asked",
				code.issuer.as_deref().unwrap_or("no server"),
				server.issuer
			);
		}
		let now = (self.clock)();
		let mut params = vec![
			("grant_type", "authorization_code".to_string()),
			("code", code.code.to_string()),
			("redirect_uri", redirect_uri),
			("code_verifier", pkce.verifier().to_string()),
		];
		params.extend(client.authentication(&server, now)?);
		let answer = server
			.send_form::<TokenResponse>(
				&server.token_endpoint,
				&Self::borrowed(&params),
				&dpop_key,
				&nonce,
				now,
			)
			.await?;
		answer.check(&did)?;
		AtprotoSession::new(client, server, &dpop_key, answer, now).xok()
	}

	fn borrowed<'a>(
		params: &'a [(&'a str, String)],
	) -> Vec<(&'a str, &'a str)> {
		params
			.iter()
			.map(|(key, value)| (*key, value.as_str()))
			.collect()
	}
}
