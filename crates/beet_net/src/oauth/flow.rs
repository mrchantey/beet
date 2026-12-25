use crate::prelude::*;
use beet_core::prelude::*;
use std::sync::Arc;

/// Every request an [`OAuthClient`] sends its server (RFC 6749): the sign in,
/// the trade, the refresh and the revoke, each through an [`ApiClient`], so a
/// refusal is an [`ApiError`] holding no code, token or secret.
///
/// A sign in only answers its [`OAuthSession`]: [`RolledSession::keep`] keeps
/// it.
#[derive(Clone)]
pub struct OAuthFlow {
	client: Arc<OAuthClient>,
	present: OAuthPresenter,
	transport: Option<ApiTransport>,
	clock: fn() -> Timestamp,
}

/// Shows a person an [`OAuthPrompt`], answering the address the browser landed
/// on for a [`OAuthPrompt::Paste`].
pub type OAuthPresenter = Arc<
	dyn Fn(OAuthPrompt) -> SendBoxedFuture<Result<Option<String>>>
		+ Send
		+ Sync,
>;

/// What a sign in asks of a person.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OAuthPrompt {
	/// Approve at this url, the redirect being received here.
	Browser {
		/// The authorize page.
		url: String,
	},
	/// Approve at this url, then paste the address the browser lands on.
	Paste {
		/// The authorize page.
		url: String,
	},
	/// Confirm this code at this url, from any machine.
	Device {
		/// The verification page.
		url: String,
		/// The code shown there.
		code: String,
	},
}

impl core::fmt::Debug for OAuthFlow {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.debug_struct("OAuthFlow")
			.field("client", &self.client)
			.finish_non_exhaustive()
	}
}

impl OAuthFlow {
	/// The product an error of the server's names.
	const PRODUCT: &'static str = "oauth";
	/// The device code grant's type (RFC 8628 §3.4).
	const DEVICE_GRANT: &'static str =
		"urn:ietf:params:oauth:grant-type:device_code";
	/// The codes that say a grant is over, and only a person can make another.
	const REFUSED: [&'static str; 4] = [
		"invalid_grant",
		"interaction_required",
		"login_required",
		"consent_required",
	];

	/// The requests of `client`.
	pub fn new(client: OAuthClient) -> Self {
		let host = client.token.host().unwrap_or("its server").to_string();
		Self {
			client: Arc::new(client),
			present: Arc::new(move |prompt| {
				let subject = format!("a sign in to {host}");
				Box::pin(async move { Self::show(&subject, prompt).await })
			}),
			transport: None,
			clock: Timestamp::now,
		}
	}

	/// Show prompts through `present` rather than the operator.
	pub fn with_presenter(mut self, present: OAuthPresenter) -> Self {
		self.present = present;
		self
	}

	/// Send through `transport` in place of the network, ie a mock.
	pub fn with_transport(mut self, transport: ApiTransport) -> Self {
		self.transport = Some(transport);
		self
	}

	/// Read time from `clock`, a test's stand-in.
	pub fn with_clock(mut self, clock: fn() -> Timestamp) -> Self {
		self.clock = clock;
		self
	}

	/// The client the requests are.
	pub fn client(&self) -> &OAuthClient { &self.client }

	pub(crate) fn now(&self) -> Timestamp { (self.clock)() }

	/// The operator's view of a prompt.
	async fn show(
		subject: &str,
		prompt: OAuthPrompt,
	) -> Result<Option<String>> {
		match prompt {
			OAuthPrompt::Browser { url } => {
				OAuthBrowser::open(subject, &url).await?;
				None
			}
			OAuthPrompt::Paste { url } => {
				OAuthBrowser::open_and_paste(subject, &url).await?.xsome()
			}
			OAuthPrompt::Device { url, code } => {
				OAuthBrowser::show_code(subject, &url, &code).await?;
				None
			}
		}
		.xok()
	}

	/// Sign in through the browser of this machine, the redirect received in
	/// `world`.
	#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
	pub async fn sign_in_loopback(
		&self,
		world: &AsyncWorld,
		scopes: &ScopeSet,
	) -> Result<OAuthSession> {
		let state = OAuthState::new()?;
		let pkce = self.client.pkce.pair()?;
		let receiver =
			LoopbackRedirect::open_shaped(world, &self.client.redirect).await?;
		let redirect_uri = receiver.redirect_uri();
		let url =
			self.authorize_url(&redirect_uri, scopes, &state, pkce.as_ref())?;
		(self.present)(OAuthPrompt::Browser { url }).await?;
		let code = receiver.wait(&state).await?;
		self.redeem_code(code, &redirect_uri, scopes, pkce.as_ref())
			.await
	}

	/// Sign in through a browser anywhere, the address it lands on pasted
	/// back.
	pub async fn sign_in_pasted(
		&self,
		scopes: &ScopeSet,
	) -> Result<OAuthSession> {
		let state = OAuthState::new()?;
		let pkce = self.client.pkce.pair()?;
		let redirect = &self.client.redirect;
		let redirect_uri =
			redirect.uri(redirect.port.unwrap_or(RedirectShape::PASTED_PORT));
		let url =
			self.authorize_url(&redirect_uri, scopes, &state, pkce.as_ref())?;
		let Some(landed) = (self.present)(OAuthPrompt::Paste { url }).await?
		else {
			bevybail!("the sign in answered no redirect to read the code from");
		};
		let code = AuthorizationCode::from_redirect(&landed, &state)?;
		self.redeem_code(code, &redirect_uri, scopes, pkce.as_ref())
			.await
	}

	/// Sign in with a code confirmed from any machine (RFC 8628).
	pub async fn sign_in_device(
		&self,
		scopes: &ScopeSet,
	) -> Result<OAuthSession> {
		self.sign_in_device_polled(scopes, DeviceGrant::new).await
	}

	/// [`sign_in_device`](Self::sign_in_device) polled as `grant` builds it.
	async fn sign_in_device_polled(
		&self,
		scopes: &ScopeSet,
		grant: impl FnOnce(Duration, Duration) -> DeviceGrant,
	) -> Result<OAuthSession> {
		let Some(device) = &self.client.device else {
			bevybail!("this server takes no device code");
		};
		let mut params = Vec::new();
		if !scopes.is_empty() {
			params.push(("scope", self.scope_text(scopes)));
		}
		let answer = self
			.send("ask for a device code", device, params, Resend::Safe)
			.await?
			.json::<Value>()?;
		let text = |name: &str| Self::text(&answer, name);
		let required = |name: &str| {
			text(name).ok_or_else(|| {
				bevyhow!("the device authorization answered no `{name}`")
			})
		};
		let device_code = required("device_code")?;
		(self.present)(OAuthPrompt::Device {
			// `verification_url` is what Google named it before the RFC
			url: text("verification_uri_complete")
				.or_else(|| text("verification_uri"))
				.map(Ok)
				.unwrap_or_else(|| required("verification_url"))?
				.into(),
			code: required("user_code")?.into(),
		})
		.await?;
		let secs = |name: &str, default: u64| {
			Self::seconds(&answer, name).unwrap_or(Duration::from_secs(default))
		};
		let answer = grant(secs("interval", 5), secs("expires_in", 600))
			.poll(|| {
				let device_code = device_code.to_string();
				async move {
					let polled = self
						.token("sign in", Resend::Safe, vec![
							("grant_type", Self::DEVICE_GRANT.into()),
							("device_code", device_code),
						])
						.await;
					match polled {
						Ok(answer) => DevicePoll::Granted(answer).xok(),
						Err(err) => match Self::code(&err) {
							Some("authorization_pending") => {
								DevicePoll::Pending.xok()
							}
							Some("slow_down") => DevicePoll::SlowDown.xok(),
							_ => Err(err),
						},
					}
				}
			})
			.await?;
		self.session(&answer, default(), None)
	}

	/// The client's own tokens for `scopes`, no person asked (RFC 6749 §4.4).
	pub async fn trade(&self, scopes: &ScopeSet) -> Result<OAuthSession> {
		let mut params = vec![("grant_type", "client_credentials".to_string())];
		if !scopes.is_empty() {
			params.push(("scope", self.scope_text(scopes)));
		}
		let answer =
			self.token("trade for tokens", Resend::Safe, params).await?;
		self.session(&answer, default(), None)
	}

	/// Redeem the refresh token of `session`, whose granted scopes, facts and
	/// refresh token are kept where the answer names no new ones. A lost
	/// answer is asked for again only while the token redeemed is still good
	/// ([`RefreshRule`]).
	pub async fn refresh(
		&self,
		session: &OAuthSession,
	) -> Result<OAuthSession> {
		let Some(refresh_token) = session.tokens.refresh_token() else {
			bevybail!("the session holds no refresh token: sign in again");
		};
		let resend = match self.client.refresh {
			RefreshRule::Rolls { grace } if grace.is_zero() => Resend::Once {
				look: "the refresh token may be spent, and the next request \
					says so by signing out",
			},
			RefreshRule::Rolls { grace } => Resend::Keyed {
				until: Timestamp::now() + grace,
			},
			RefreshRule::Reusable | RefreshRule::Absent => Resend::Safe,
		};
		let answer = self
			.token("refresh", resend, vec![
				("grant_type", "refresh_token".into()),
				("refresh_token", refresh_token.into()),
			])
			.await?;
		self.session(&answer, default(), Some(session))
	}

	/// End the grant of `session` at the server (RFC 7009), answering `false`
	/// where it has no way to.
	pub async fn revoke(&self, session: &OAuthSession) -> Result<bool> {
		let Some(revoke) = &self.client.revoke else {
			return false.xok();
		};
		let (token, hint) =
			match (self.client.dialect.revokes, session.tokens.refresh_token())
			{
				(RevokedToken::Refresh, Some(token)) => {
					(token, "refresh_token")
				}
				_ => (session.tokens.access_token(), "access_token"),
			};
		self.send(
			"revoke",
			revoke,
			vec![("token", token.into()), ("token_type_hint", hint.into())],
			Resend::Safe,
		)
		.await?;
		true.xok()
	}

	/// Whether `err` is the server refusing the grant itself, rather than the
	/// client, the request or the moment.
	pub(crate) fn is_refused(&self, err: &BevyError) -> bool {
		let Some(ApiError { failure, .. }) = err.downcast_ref() else {
			return false;
		};
		match failure.code.as_str() {
			"" => {
				matches!(
					failure.kind,
					ApiFailureKind::Invalid | ApiFailureKind::Unauthorized
				) && matches!(failure.status, 400 | 401)
			}
			code => Self::REFUSED
				.iter()
				.chain(self.client.dialect.refused)
				.any(|refused| *refused == code),
		}
	}

	/// `scopes` as the server is asked for them.
	fn scope_text(&self, scopes: &ScopeSet) -> String {
		scopes.join(self.client.dialect.scope_separator)
	}

	/// The authorize page for `scopes`.
	fn authorize_url(
		&self,
		redirect_uri: &str,
		scopes: &ScopeSet,
		state: &OAuthState,
		pkce: Option<&Pkce>,
	) -> Result<String> {
		let Some(authorize) = &self.client.authorize else {
			bevybail!(
				"this client signs nobody in: it trades for its own tokens"
			);
		};
		let mut url = authorize
			.clone()
			.with_param("response_type", "code")
			.with_param(
				self.client.dialect.client_id,
				self.client.client_id.as_str(),
			)
			.with_param("redirect_uri", redirect_uri)
			.with_param("state", state.as_str());
		if !scopes.is_empty() {
			url = url.with_param("scope", self.scope_text(scopes));
		}
		if let Some(pkce) = pkce {
			url = url
				.with_param("code_challenge", pkce.challenge())
				.with_param("code_challenge_method", Pkce::METHOD);
		}
		self.client
			.authorize_params
			.iter()
			.fold(url, |url, (key, value)| {
				url.set_param(key.clone(), value.clone())
			})
			.to_string()
			.xok()
	}

	/// Redeem the `code` a redirect to `redirect_uri` carried, asked for with
	/// `scopes`.
	async fn redeem_code(
		&self,
		code: AuthorizationCode,
		redirect_uri: &str,
		scopes: &ScopeSet,
		pkce: Option<&Pkce>,
	) -> Result<OAuthSession> {
		let mut params = vec![
			("grant_type", "authorization_code".to_string()),
			("code", code.code.to_string()),
			("redirect_uri", redirect_uri.to_string()),
		];
		if let Some(pkce) = pkce {
			params.push(("code_verifier", pkce.verifier().to_string()));
		}
		if self.client.dialect.code_scopes {
			params.push(("scope", self.scope_text(scopes)));
		}
		let answer = self
			.token(
				"sign in",
				Resend::Once {
					look: "the code is spent, so sign in again",
				},
				params,
			)
			.await?;
		self.session(&answer, code.params, None)
	}

	/// The session a token `answer` opens or, over `previous`, refreshes,
	/// `callback` being what its redirect carried.
	fn session(
		&self,
		answer: &Value,
		callback: BTreeMap<SmolStr, SmolStr>,
		previous: Option<&OAuthSession>,
	) -> Result<OAuthSession> {
		let Some(access_token) = Self::text(answer, "access_token") else {
			bevybail!("the token endpoint answered no access token");
		};
		let refresh_token = Self::text(answer, "refresh_token")
			.filter(|_| self.client.refresh != RefreshRule::Absent);
		let expires_in = Self::seconds(answer, "expires_in");
		let now = self.now();
		let granted = match answer.get("scope") {
			Some(Value::Str(scopes)) => ScopeSet::parse(scopes).xsome(),
			Some(Value::List(scopes)) => scopes
				.iter()
				.filter_map(|scope| scope.as_str().ok())
				.collect::<ScopeSet>()
				.xsome(),
			_ => None,
		};
		let mut facts = previous
			.map(|session| session.facts.clone())
			.unwrap_or_default();
		facts.extend(self.client.facts.iter().filter_map(|name| {
			let value = match answer.get(name) {
				None | Some(Value::Null) => callback.get(name)?.clone(),
				Some(Value::Str(text)) => text.clone(),
				Some(value) => value.to_json_string().into(),
			};
			(name.clone(), value).xsome()
		}));
		OAuthSession {
			client_id: self.client.client_id.clone(),
			tokens: match previous {
				Some(previous) => previous.tokens.refreshed(
					access_token,
					refresh_token,
					expires_in,
					now,
				),
				None => OAuthTokens::signed_in(
					access_token,
					refresh_token,
					expires_in,
					now,
				),
			},
			granted: granted.or_else(|| {
				previous.and_then(|session| session.granted.clone())
			}),
			facts,
		}
		.xok()
	}

	/// Ask the token endpoint for `params`, answering its json.
	async fn token(
		&self,
		action: &str,
		resend: Resend,
		params: Vec<(&'static str, String)>,
	) -> Result<Value> {
		self.send(action, &self.client.token, params, resend)
			.await?
			.json::<Value>()
	}

	/// POST `params` to `url` as the client, none of them quoted by an error.
	async fn send(
		&self,
		action: &str,
		url: &Url,
		mut params: Vec<(&'static str, String)>,
		resend: Resend,
	) -> Result<ApiResponse> {
		let mut secrets = params
			.iter()
			.filter(|(name, _)| {
				!["grant_type", "scope", "redirect_uri", "token_type_hint"]
					.contains(name)
			})
			.map(|(_, value)| SmolStr::from(value.as_str()))
			.collect::<Vec<_>>();
		let mut request =
			Request::post(Url::default()).with_accept(MediaType::Json);

		// who asks
		let id_name = self.client.dialect.client_id;
		let client_id = self.client.client_id.to_string();
		match &self.client.client_auth {
			ClientAuth::Public
				if self.client.dialect.revokes_by_basic
					&& self.client.revoke.as_ref() == Some(url) =>
			{
				request = Self::basic(request, &client_id, "")?;
			}
			ClientAuth::Public => params.push((id_name, client_id)),
			ClientAuth::Body(secret) => {
				let secret = Self::client_secret(secret).await?;
				secrets.push(secret.as_str().into());
				params.push((id_name, client_id));
				params.push(("client_secret", secret));
			}
			ClientAuth::Basic(secret) => {
				let secret = Self::client_secret(secret).await?;
				secrets.push(secret.as_str().into());
				request = Self::basic(request, &client_id, &secret)?;
				if self.client.dialect.names_basic {
					params.push((id_name, client_id));
				}
				secrets.extend(
					request
						.headers()
						.first_raw("authorization")
						.and_then(|value| value.rsplit(' ').next())
						.map(SmolStr::new),
				);
			}
		}

		// what is asked
		let in_address = match self.client.token == *url {
			true => self.client.dialect.token_params,
			false => &[],
		};
		let (asked, params): (Vec<_>, Vec<_>) = params
			.into_iter()
			.partition(|(name, _)| in_address.contains(name));
		request = asked.into_iter().fold(request, |request, (name, value)| {
			request.with_param(name, &value)
		});
		let request = match self.client.json_body {
			true => {
				let mut body = Map::default();
				for (name, value) in params {
					body.insert(name, value);
				}
				request
					.with_body(Value::Map(body).to_json_string())
					.with_content_type(MediaType::Json)
			}
			false => request
				.with_body(serde_urlencoded::to_string(&params)?)
				.with_content_type(MediaType::FormUrlEncoded),
		};
		let client = ApiClient::new(
			Self::PRODUCT,
			url.clone(),
			Arc::new(NoAuth),
			OAuthReader,
		)
		.with_secrets(secrets);
		match &self.transport {
			Some(transport) => client.with_transport(transport.clone()),
			None => client,
		}
		.send(
			&format!("{action} at {}", url.host().unwrap_or("its server")),
			request,
			resend,
		)
		.await
	}

	/// `request` under HTTP Basic, each half form encoded (RFC 6749 §2.3.1).
	fn basic(
		request: Request,
		client_id: &str,
		secret: &str,
	) -> Result<Request> {
		let pair = [client_id, secret]
			.iter()
			.map(|half| {
				serde_urlencoded::to_string([("", half)])
					.unwrap_or_default()
					.trim_start_matches('=')
					.to_string()
			})
			.collect::<Vec<_>>()
			.join(":");
		KeyPlacement::BasicPair.place(request, &pair)
	}

	async fn client_secret(secret: &StoredSecret) -> Result<String> {
		match secret.get().await? {
			Some(value) => value.expose().trim().to_string().xok(),
			None => {
				bevybail!("{} holds no client secret", secret.describe())
			}
		}
	}

	/// The code of the refusal `err` is.
	fn code(err: &BevyError) -> Option<&str> {
		err.downcast_ref::<ApiError>()
			.map(|err| err.failure.code.as_str())
	}

	/// The text `answer` holds at `name`, none where it is empty.
	fn text(answer: &Value, name: &str) -> Option<SmolStr> {
		match answer.get(name) {
			Some(Value::Str(text)) if !text.is_empty() => text.clone().xsome(),
			_ => None,
		}
	}

	/// The seconds `answer` holds at `name`, some servers writing them as
	/// text.
	fn seconds(answer: &Value, name: &str) -> Option<Duration> {
		match answer.get(name)? {
			Value::Str(text) => text.trim().parse::<f64>().ok(),
			value => value.as_f64().ok(),
		}
		.and_then(|secs| Duration::try_from_secs_f64(secs).ok())
	}
}

/// Reads an OAuth refusal (RFC 6749 §5.2): the `error` of the body, whatever
/// the status, some servers refusing with a `200`.
struct OAuthReader;

impl ReplyReader for OAuthReader {
	fn read(
		&self,
		action: &str,
		status: StatusCode,
		headers: &HeaderMap,
		body: &[u8],
	) -> Option<ApiFailure> {
		let by_status = StatusReader.read(action, status, headers, body);
		let body = core::str::from_utf8(body)
			.ok()
			.and_then(|text| Value::parse_json(text).ok())
			.unwrap_or_default();
		let Some(code) = OAuthFlow::text(&body, "error") else {
			return by_status;
		};
		let kind = match (code.as_str(), &by_status) {
			// no body speaks for a server that is down or asks for a wait
			(_, Some(failure))
				if matches!(
					failure.kind,
					ApiFailureKind::Unavailable | ApiFailureKind::Throttled
				) && code != "slow_down" =>
			{
				failure.kind
			}
			("invalid_client" | "unauthorized_client", _) => {
				ApiFailureKind::Unauthorized
			}
			("access_denied", _) => ApiFailureKind::Forbidden,
			("invalid_scope", _) => ApiFailureKind::MissingScope,
			("temporarily_unavailable", _) => ApiFailureKind::Unavailable,
			_ => ApiFailureKind::Invalid,
		};
		ApiFailure {
			code,
			retry_at: by_status.and_then(|failure| failure.retry_at),
			..ApiFailure::new(
				kind,
				OAuthFlow::text(&body, "error_description").unwrap_or_default(),
			)
		}
		.xsome()
	}
}

#[cfg(test)]
mod test {
	use super::*;
	use std::sync::Mutex;

	/// A server answering each request with the next of `answers`, keeping
	/// every body it was sent.
	#[derive(Clone)]
	struct Server {
		answers: Arc<Mutex<Vec<(u16, &'static str)>>>,
		seen: Arc<Mutex<Vec<(HeaderMap, String)>>>,
		/// The address of each.
		addresses: Arc<Mutex<Vec<Url>>>,
	}

	impl Server {
		fn new(answers: impl IntoIterator<Item = (u16, &'static str)>) -> Self {
			let mut answers = answers.into_iter().collect::<Vec<_>>();
			answers.reverse();
			Self {
				answers: Arc::new(Mutex::new(answers)),
				seen: default(),
				addresses: default(),
			}
		}

		fn flow(&self, client: OAuthClient) -> OAuthFlow {
			let this = self.clone();
			OAuthFlow::new(client).with_transport(Arc::new(move |request| {
				let this = this.clone();
				Box::pin(async move {
					let headers = request.headers().clone();
					this.addresses.lock().unwrap().push(request.url().clone());
					let body = request.body.into_string().await?;
					// a real server takes a moment, so a race has one to lose
					let wait = time_ext::sleep_millis(5);
					// a js timer is polled only on the thread that made it
					#[cfg(target_arch = "wasm32")]
					let wait = send_wrapper::SendWrapper::new(wait);
					wait.await;
					this.seen.lock().unwrap().push((headers, body));
					let (status, body) =
						this.answers.lock().unwrap().pop().unwrap();
					match status {
						0 => bevybail!("connection reset by peer"),
						status => Response::with_json_str(body)
							.with_status(StatusCode::new(status))
							.xok(),
					}
				})
			}))
		}

		fn calls(&self) -> usize { self.seen.lock().unwrap().len() }

		fn form(&self, index: usize) -> BTreeMap<String, String> {
			serde_urlencoded::from_str(&self.seen.lock().unwrap()[index].1)
				.unwrap()
		}
	}

	fn stored(label: &'static str, value: &str) -> StoredSecret {
		let label = SecretRef::new(label);
		StoredSecret::new(
			SecretStore::new(
				MemorySecretStore::default()
					.with_value(&label, &SecretValue::new(value)),
			),
			label,
		)
	}

	fn client() -> OAuthClient {
		let url = |path: &str| {
			Url::parse(format!("https://login.beet.example/{path}")).unwrap()
		};
		OAuthClient {
			client_id: "beetmania".into(),
			client_auth: ClientAuth::Public,
			authorize: Some(url("authorize")),
			token: url("token"),
			revoke: Some(url("revoke")),
			device: Some(url("device")),
			refresh: RefreshRule::Rolls {
				grace: Duration::ZERO,
			},
			idle: None,
			pkce: PkceUse::S256,
			redirect: default(),
			authorize_params: vec![("access_type".into(), "offline".into())],
			json_body: false,
			placement: KeyPlacement::Bearer,
			facts: vec!["realmId".into(), "team".into()],
			dialect: default(),
		}
	}

	/// A flow whose person approves, landing on the address asked for with
	/// `extra` on its query.
	fn approving(flow: OAuthFlow, extra: &'static str) -> OAuthFlow {
		flow.with_presenter(Arc::new(move |prompt| {
			Box::pin(async move {
				let (OAuthPrompt::Paste { url } | OAuthPrompt::Browser { url }) =
					&prompt
				else {
					bevybail!("asked for {prompt:?}");
				};
				let asked = Url::from(url);
				let param = |name: &str| asked.get_param(name).unwrap();
				param("client_id").xpect_eq("beetmania");
				param("scope").xpect_eq("read write");
				param("access_type").xpect_eq("offline");
				param("code_challenge_method").xpect_eq("S256");
				format!(
					"{}?code=code-secret&state={}{extra}",
					param("redirect_uri"),
					param("state")
				)
				.xsome()
				.xok()
			})
		}))
	}

	fn scopes() -> ScopeSet { ScopeSet::parse("write read") }

	fn session(access: &str, refresh: &str, expires_in: u64) -> OAuthSession {
		OAuthSession {
			client_id: "beetmania".into(),
			tokens: OAuthTokens::signed_in(
				access,
				Some(refresh.into()),
				Duration::from_secs(expires_in),
				Timestamp::now(),
			),
			granted: Some(scopes()),
			facts: [("realmId".into(), "42".into())].into_iter().collect(),
		}
	}

	async fn token_of(auth: &impl RequestAuth) -> Result<String> {
		auth.authorize(Request::get("/"))
			.await?
			.headers()
			.first_raw("authorization")
			.unwrap()
			.to_string()
			.xok()
	}

	fn refused() -> AuthFailure {
		AuthFailure {
			status: StatusCode::UNAUTHORIZED,
			code: default(),
			message: default(),
			headers: default(),
		}
	}

	const ROLLED: (u16, &str) = (
		200,
		r#"{"access_token": "access-2", "refresh_token": "refresh-2", "expires_in": "3600"}"#,
	);

	/// A pasted redirect is redeemed once, its callback's and the token
	/// answer's facts kept.
	#[beet_core::test]
	async fn signs_in_by_a_pasted_redirect() {
		let server = Server::new([(
			200,
			r#"{"access_token": "access-1", "refresh_token": "refresh-1",
				"expires_in": 3600, "scope": "read,write",
				"team": {"id": "T1"}, "other": 1}"#,
		)]);
		let session = approving(server.flow(client()), "&realmId=42&junk=1")
			.sign_in_pasted(&scopes())
			.await
			.unwrap();
		session.client_id.as_str().xpect_eq("beetmania");
		session.tokens.access_token().xpect_eq("access-1");
		session.granted.xpect_eq(Some(scopes()));
		session.facts.xpect_eq(
			[
				("realmId".into(), "42".into()),
				("team".into(), r#"{"id":"T1"}"#.into()),
			]
			.into_iter()
			.collect(),
		);
		let form = server.form(0);
		form["grant_type"].as_str().xpect_eq("authorization_code");
		form["code"].as_str().xpect_eq("code-secret");
		form["client_id"].as_str().xpect_eq("beetmania");
		form["code_verifier"].len().xpect_eq(43);
		form["redirect_uri"]
			.as_str()
			.xpect_eq("http://127.0.0.1:8742/oauth/callback");
	}

	/// The same over a receiver on this machine.
	#[cfg(all(
		feature = "server",
		feature = "ureq",
		not(target_arch = "wasm32")
	))]
	#[beet_core::test]
	async fn signs_in_by_loopback() {
		let server = Server::new([ROLLED]);
		let flow = approving(server.flow(client()), "&realmId=42");
		let present = flow.present.clone();
		let flow = flow.with_presenter(Arc::new(move |prompt| {
			let landed = present(prompt);
			Box::pin(async move {
				Request::get(landed.await?.unwrap()).send().await?;
				None.xok()
			})
		}));
		let session = flow
			.sign_in_loopback(&crate::oauth::threaded_world(), &scopes())
			.await
			.unwrap();
		session.facts["realmId"].as_str().xpect_eq("42");
		// the server did not say
		session.granted.xpect_none();
	}

	/// A device code is polled for until it is approved.
	#[beet_core::test]
	async fn signs_in_by_device_code() {
		let server = Server::new([
			(
				200,
				r#"{"device_code": "device-secret", "user_code": "BEET",
					"verification_uri": "https://login.beet.example/code",
					"expires_in": 600, "interval": 5}"#,
			),
			(400, r#"{"error": "authorization_pending"}"#),
			// GitHub's, a refusal that is a `200`
			(200, r#"{"error": "slow_down"}"#),
			ROLLED,
		]);
		server
			.flow(client())
			.with_presenter(Arc::new(|prompt| {
				prompt.xpect_eq(OAuthPrompt::Device {
					url: "https://login.beet.example/code".into(),
					code: "BEET".into(),
				});
				Box::pin(async { None.xok() })
			}))
			.sign_in_device_polled(&scopes(), |interval, expires_in| {
				(interval, expires_in).xpect_eq((
					Duration::from_secs(5),
					Duration::from_secs(600),
				));
				DeviceGrant::new(Duration::ZERO, expires_in)
					.with_slow_down_step(Duration::ZERO)
			})
			.await
			.unwrap()
			.tokens
			.access_token()
			.xpect_eq("access-2");
		server.form(3)["device_code"]
			.as_str()
			.xpect_eq("device-secret");
	}

	/// A client proves itself in the body, as Basic or in json, and its trade
	/// is made once for every clone.
	#[beet_core::test]
	async fn trades_as_its_client() {
		let secret = || stored("CLIENT_SECRET", "s+cret/1\n");
		let server = Server::new([ROLLED, ROLLED, ROLLED]);
		let auth = TradedSession::new(
			server.flow(OAuthClient {
				client_auth: ClientAuth::Body(secret()),
				..client()
			}),
			scopes(),
		);
		token_of(&auth).await.unwrap().xpect_eq("Bearer access-2");
		token_of(&auth.clone()).await.unwrap();
		// refused as the trade lands is one sent before it
		auth.recover(&refused()).await.unwrap().xpect_true();
		server.calls().xpect_eq(1);
		let form = server.form(0);
		form["grant_type"].as_str().xpect_eq("client_credentials");
		form["scope"].as_str().xpect_eq("read write");
		form["client_secret"].as_str().xpect_eq("s+cret/1");

		server
			.flow(OAuthClient {
				client_auth: ClientAuth::Basic(secret()),
				..client()
			})
			.trade(&default())
			.await
			.unwrap();
		// `beetmania:s%2Bcret%2F1`
		server.seen.lock().unwrap()[1]
			.0
			.first_raw("authorization")
			.xpect_eq(Some("Basic YmVldG1hbmlhOnMlMkJjcmV0JTJGMQ=="));
		server.form(1).contains_key("client_secret").xpect_false();

		server
			.flow(OAuthClient {
				client_auth: ClientAuth::Body(secret()),
				json_body: true,
				..client()
			})
			.trade(&default())
			.await
			.unwrap();
		Value::parse_json(&server.seen.lock().unwrap()[2].1).unwrap()
			["client_secret"]
			.as_str()
			.unwrap()
			.xpect_eq("s+cret/1");
	}

	/// Two holders of one stored session, each a process of its own as far as
	/// the other can tell, redeem its refresh token once between them.
	#[beet_core::test]
	async fn redeems_once_between_holders() {
		let secret = stored("SESSION", "");
		let server = Server::new([ROLLED]);
		let first = RolledSession::new(server.flow(client()), secret.clone());
		let second = RolledSession::new(server.flow(client()), secret);
		first
			.keep(session("access-1", "refresh-1", 0))
			.await
			.unwrap();
		let (one, two) =
			futures_lite::future::zip(token_of(&first), token_of(&second))
				.await;
		one.unwrap().xpect_eq("Bearer access-2");
		two.unwrap().xpect_eq("Bearer access-2");
		server.calls().xpect_eq(1);
		server.form(0)["refresh_token"]
			.as_str()
			.xpect_eq("refresh-1");
		// written whole, what the answer left out kept
		let kept = second.session().await.unwrap().unwrap();
		kept.tokens.refresh_token().xpect_eq(Some("refresh-2"));
		kept.granted.xpect_eq(Some(scopes()));
		kept.facts["realmId"].as_str().xpect_eq("42");
	}

	/// Calls refused together refresh once.
	#[beet_core::test]
	async fn recovers_once_for_calls_together() {
		let server = Server::new([ROLLED]);
		let auth =
			RolledSession::new(server.flow(client()), stored("SESSION", ""));
		auth.keep(session("access-1", "refresh-1", 3600))
			.await
			.unwrap();
		token_of(&auth).await.unwrap().xpect_eq("Bearer access-1");
		let failure = refused();
		let (one, two) = futures_lite::future::zip(
			auth.recover(&failure),
			auth.recover(&failure),
		)
		.await;
		(one.unwrap(), two.unwrap()).xpect_eq((true, true));
		token_of(&auth).await.unwrap().xpect_eq("Bearer access-2");
		server.calls().xpect_eq(1);
	}

	/// A refused refresh is signed out, asked once whatever is called after,
	/// until another sign in is kept.
	#[beet_core::test]
	async fn signs_out_what_is_refused() {
		let secret = stored("SESSION", "");
		let server = Server::new([(
			400,
			r#"{"error": "invalid_grant", "error_description": "refresh-1 is spent"}"#,
		)]);
		let auth = RolledSession::new(server.flow(client()), secret.clone());
		auth.keep(session("access-1", "refresh-1", 0))
			.await
			.unwrap();
		for _ in 0..2 {
			let err = token_of(&auth).await.unwrap_err();
			OAuthSessionError::is_signed_out(&err).xpect_true();
			err.to_string().xpect_contains("memory#SESSION");
		}
		server.calls().xpect_eq(1);
		auth.session().await.unwrap().xpect_none();
		// another process signs in
		RolledSession::new(server.flow(client()), secret)
			.keep(session("access-3", "refresh-3", 3600))
			.await
			.unwrap();
		token_of(&auth).await.unwrap().xpect_eq("Bearer access-3");
	}

	/// A refresh that failed for any other reason keeps the session, a lost
	/// answer being asked for again only while the token is still good.
	#[beet_core::test]
	async fn keeps_what_is_not_refused() {
		let invalid_client = (401, r#"{"error": "invalid_client"}"#);
		let server = Server::new([(0, ""), (503, ""), invalid_client, ROLLED]);
		let auth =
			RolledSession::new(server.flow(client()), stored("SESSION", ""));
		auth.keep(session("access-1", "refresh-1", 0))
			.await
			.unwrap();
		for kind in [
			ApiFailureKind::OutcomeUnknown,
			ApiFailureKind::OutcomeUnknown,
			ApiFailureKind::Unauthorized,
		] {
			token_of(&auth)
				.await
				.unwrap_err()
				.downcast_ref::<ApiError>()
				.unwrap()
				.failure
				.kind
				.xpect_eq(kind);
		}
		token_of(&auth).await.unwrap().xpect_eq("Bearer access-2");

		let server = Server::new([(0, ""), ROLLED]);
		server
			.flow(OAuthClient {
				refresh: RefreshRule::Rolls {
					grace: Duration::from_secs(60),
				},
				..client()
			})
			.refresh(&session("access-1", "refresh-1", 0))
			.await
			.unwrap();
		server.calls().xpect_eq(2);
	}

	/// Another client's session is refused, and a sign out ends the grant and
	/// forgets it.
	#[beet_core::test]
	async fn refuses_and_signs_out() {
		let secret = stored("SESSION", "");
		let server = Server::new([(200, "")]);
		let auth = RolledSession::new(server.flow(client()), secret.clone());
		auth.keep(session("access-1", "refresh-1", 3600))
			.await
			.unwrap();
		RolledSession::new(
			server.flow(OAuthClient {
				client_id: "another".into(),
				..client()
			}),
			secret,
		)
		.session()
		.await
		.unwrap_err()
		.to_string()
		.xpect_contains("`beetmania`, not `another`");
		auth.sign_out().await.unwrap().xpect_true();
		server.form(0)["token"].as_str().xpect_eq("refresh-1");
		auth.session().await.unwrap().xpect_none();
	}

	/// A server with words of its own is spoken to in them, and one that ends a
	/// grant by its access token is given one that is still good.
	#[beet_core::test]
	async fn speaks_a_dialect() {
		let server = Server::new([ROLLED, ROLLED, (200, "")]);
		let flow = server
			.flow(OAuthClient {
				dialect: OAuthDialect {
					client_id: "client_key",
					scope_separator: ",",
					revokes: RevokedToken::Access,
					code_scopes: true,
					..default()
				},
				..client()
			})
			.with_presenter(Arc::new(|prompt| {
				Box::pin(async move {
					let OAuthPrompt::Paste { url } = &prompt else {
						bevybail!("asked for {prompt:?}");
					};
					let asked = Url::from(url);
					let param = |name: &str| asked.get_param(name);
					param("client_key").xpect_eq(Some("beetmania"));
					param("client_id").xpect_none();
					param("scope").xpect_eq(Some("read,write"));
					format!(
						"{}?code=code-secret&state={}",
						param("redirect_uri").unwrap(),
						param("state").unwrap()
					)
					.xsome()
					.xok()
				})
			}));
		flow.sign_in_pasted(&scopes()).await.unwrap();
		server.form(0)["client_key"].as_str().xpect_eq("beetmania");
		server.form(0).contains_key("client_id").xpect_false();
		server.form(0)["scope"].as_str().xpect_eq("read,write");

		let auth = RolledSession::new(flow, stored("SESSION", ""));
		auth.keep(session("access-1", "refresh-1", 0))
			.await
			.unwrap();
		auth.sign_out().await.unwrap().xpect_true();
		server.form(2)["token"].as_str().xpect_eq("access-2");
	}

	/// A client under HTTP Basic says its id in the body only where its server
	/// wants it there too.
	#[beet_core::test]
	async fn names_a_basic_client() {
		for names_basic in [false, true] {
			let server = Server::new([ROLLED]);
			server
				.flow(OAuthClient {
					client_auth: ClientAuth::Basic(stored("CLIENT", "shh")),
					dialect: OAuthDialect {
						names_basic,
						..default()
					},
					..client()
				})
				.refresh(&session("access-1", "refresh-1", 0))
				.await
				.unwrap();
			let form = server.form(0);
			form.contains_key("client_id").xpect_eq(names_basic);
			form.contains_key("client_secret").xpect_false();
		}
	}

	/// A server ends a grant in words of its own, and a public client's by its
	/// id under HTTP Basic.
	#[beet_core::test]
	async fn ends_a_grant_in_a_dialect() {
		let refused = (400, r#"{"error": "invalid_request"}"#);
		let ended = |dialect: OAuthDialect| async move {
			let server = Server::new([refused]);
			let auth = RolledSession::new(
				server.flow(OAuthClient {
					dialect,
					..client()
				}),
				stored("SESSION", ""),
			);
			auth.keep(session("access-1", "refresh-1", 0))
				.await
				.unwrap();
			let err = token_of(&auth).await.unwrap_err();
			OAuthSessionError::is_signed_out(&err)
		};
		ended(default()).await.xpect_false();
		ended(OAuthDialect {
			refused: &["invalid_request"],
			..default()
		})
		.await
		.xpect_true();

		let server = Server::new([(200, "")]);
		server
			.flow(OAuthClient {
				client_auth: ClientAuth::Public,
				dialect: OAuthDialect {
					revokes_by_basic: true,
					..default()
				},
				..client()
			})
			.revoke(&session("access-1", "refresh-1", 0))
			.await
			.unwrap()
			.xpect_true();
		server.form(0).contains_key("client_id").xpect_false();
		// `beetmania:`
		server.seen.lock().unwrap()[0]
			.0
			.first_raw("authorization")
			.unwrap()
			.xpect_eq("Basic YmVldG1hbmlhOg==");
	}

	/// A token's request says in its address what its server reads there, its
	/// secrets kept to the body.
	#[beet_core::test]
	async fn asks_in_the_address() {
		let server = Server::new([ROLLED]);
		server
			.flow(OAuthClient {
				client_auth: ClientAuth::Body(stored("SECRET", "hunter2")),
				dialect: OAuthDialect {
					token_params: &["grant_type", "refresh_token"],
					..default()
				},
				..client()
			})
			.refresh(&session("access-1", "refresh-1", 0))
			.await
			.unwrap();
		let address = server.addresses.lock().unwrap()[0].clone();
		address
			.get_param("grant_type")
			.xpect_eq(Some("refresh_token"));
		address
			.get_param("refresh_token")
			.xpect_eq(Some("refresh-1"));
		server
			.form(0)
			.into_keys()
			.collect::<Vec<_>>()
			.xpect_eq(vec!["client_id".to_string(), "client_secret".into()]);
	}

	/// No error, nor anything printed, holds a code, a token or a secret.
	#[beet_core::test]
	async fn never_quotes_a_credential() {
		let echo = r#"{"error": "invalid_client", "error_description":
			"no refresh-1 code-secret client-hunter2 Y2xpZW50LWh1bnRlcjI"}"#;
		for client_auth in [
			ClientAuth::Body(stored("CLIENT_SECRET", "client-hunter2")),
			ClientAuth::Basic(stored("CLIENT_SECRET", "client-hunter2")),
		] {
			let server = Server::new([(400, echo), (400, echo)]);
			let flow = approving(
				server.flow(OAuthClient {
					client_auth,
					..client()
				}),
				"",
			);
			let held = session("access-1", "refresh-1", 0);
			let refresh = flow.refresh(&held).await.unwrap_err();
			let sign_in = flow.sign_in_pasted(&scopes()).await.unwrap_err();
			for (text, credential) in [
				(refresh.to_string(), "refresh-1"),
				(sign_in.to_string(), "code-secret"),
				(format!("{flow:?} {held:?}"), "refresh-1"),
			] {
				text.as_str()
					.xnot()
					.xpect_contains(credential)
					.xnot()
					.xpect_contains("hunter2");
			}
			refresh.to_string().xpect_contains("invalid_client");
		}
		// a secret that is no session is not quoted either
		RolledSession::new(
			Server::new([]).flow(client()),
			stored("SESSION", "\"hunter2\""),
		)
		.session()
		.await
		.unwrap_err()
		.to_string()
		.xnot()
		.xpect_contains("hunter2");
	}
}
