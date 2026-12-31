//! A [`PdsHost`] as an OAuth authorization server.
use super::hosted_group::GroupBook;
use super::pds_call::*;
use super::pds_host::*;
use crate::prelude::*;
use beet_core::prelude::*;
use sha2::Digest;

/// What an app asked to sign in as someone with, waiting for them to say
/// yes, kept in the host's partition.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
#[serde(rename_all = "camelCase")]
pub struct AppRequest {
	/// The address the app sends the person's browser with.
	pub uri: SmolStr,
	/// The app.
	pub client: SmolStr,
	/// What it calls itself, which nothing vouches for.
	pub name: Option<SmolStr>,
	/// What it asks for, each set of permissions written out.
	pub scope: String,
	/// The sets it asked for by name.
	#[serde(default)]
	pub sets: Vec<PublishedSet>,
	/// How it asks for the person to be met.
	#[serde(default)]
	pub prompt: Option<AppPrompt>,
	/// The account it expects, a did or a handle.
	pub hint: Option<SmolStr>,
	/// When it was asked.
	pub created: Timestamp,
	/// When it lapses.
	pub expiry: Timestamp,
	/// Where the person is sent back to.
	redirect: SmolStr,
	/// Whether they are sent back with the answer after a `#`.
	fragment: bool,
	/// The app's own mark on it, sent back unread.
	state: Option<SmolStr>,
	/// What proves the code reached whoever asked (PKCE).
	challenge: SmolStr,
	/// The key the tokens are to be bound to.
	thumbprint: Option<SmolStr>,
	/// The key the app proved who it is with.
	client_key: Option<SmolStr>,
}

/// How an app asks for a person to be met as it signs them in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AppPrompt {
	/// Signing in anew, whoever is signed in already.
	Login,
	/// Being asked again, whatever they said before.
	Consent,
	/// Choosing the account.
	SelectAccount,
	/// Beginning an account.
	Create,
}

impl AppPrompt {
	const ALL: [(&'static str, Self); 4] = [
		("login", Self::Login),
		("consent", Self::Consent),
		("select_account", Self::SelectAccount),
		("create", Self::Create),
	];

	/// The one `text` names, `None` for one this host does not have.
	fn parse(text: &str) -> Option<Self> {
		Self::ALL
			.iter()
			.find(|(name, _)| *name == text)
			.map(|(_, prompt)| *prompt)
	}
}

impl AppRequest {
	/// The app as a person knows it: the name it gives itself, and where it
	/// is, which nobody else can be.
	pub fn describe(&self) -> (SmolStr, SmolStr) {
		let place = Url::parse(&self.client)
			.ok()
			.and_then(|url| url.authority().map(SmolStr::from))
			.unwrap_or_else(|| self.client.clone());
		(
			self.name
				.as_ref()
				.map(|name| name.chars().take(60).collect::<String>().into())
				.unwrap_or_else(|| place.clone()),
			place,
		)
	}

	/// Where the app is served, its port with it: its client's address, or for
	/// one on the person's own machine, whose client is the same `localhost`
	/// as every other's, where it is sent back to.
	///
	/// ## Errors
	/// Errors where that is no url.
	pub fn address(&self) -> Result<Url> {
		Url::parse(match self.client.starts_with(OAuthPublic::ORIGIN) {
			true => &self.redirect,
			false => &self.client,
		})
	}

	/// How long the app has to send the person here.
	pub const LIFETIME: Duration = Duration::from_mins(5);
	/// How long they have once they are here, time enough to begin an
	/// account.
	pub const VISIT: Duration = Duration::from_hours(1);
	const SCHEME: &'static str = "urn:ietf:params:oauth:request_uri:";

	/// Where the person is sent with `answer`.
	fn redirect(
		&self,
		issuer: &str,
		answer: &[(&str, &str)],
	) -> Result<String> {
		let mut params = vec![("iss", issuer)];
		params.extend(self.state.as_deref().map(|state| ("state", state)));
		params.extend(answer);
		let mark = match (self.fragment, self.redirect.contains('?')) {
			(true, _) => '#',
			(false, true) => '&',
			(false, false) => '?',
		};
		format!(
			"{}{mark}{}",
			self.redirect,
			serde_urlencoded::to_string(params)?
		)
		.xok()
	}
}

impl TableStoreRow for AppRequest {
	fn table_name() -> SmolStr { "pds_app_request".into() }
	fn key(&self) -> TableKey { self.uri.clone().into() }
}

/// What an app redeems for its tokens once the person said yes, in the
/// host's partition under its MAC.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
#[serde(rename_all = "camelCase")]
pub struct AppCode {
	/// Its MAC under the host's secret.
	pub mac: SmolStr,
	/// What was asked.
	pub request: AppRequest,
	/// Who said yes, and what they were signed in by, which must stand still
	/// as the code is redeemed.
	pub proven: ProvenSignIn,
	/// The sign in it was redeemed for: one redeemed again was stolen, so
	/// ends it.
	pub sign_in: Option<SmolStr>,
	/// When it lapses.
	pub expiry: Timestamp,
}

impl TableStoreRow for AppCode {
	fn table_name() -> SmolStr { "pds_app_code".into() }
	fn key(&self) -> TableKey { self.mac.clone().into() }
}

/// An app that said who it is.
struct AppClient {
	metadata: OAuthClientMetadata,
	/// The key it proved it with.
	key: Option<SmolStr>,
}

impl PdsHost {
	/// The path an app sends the person's browser to.
	pub const AUTHORIZE_PATH: &'static str = "/oauth/authorize";
	/// How long an app has to redeem a code.
	const CODE_LIFETIME: Duration = Duration::from_mins(1);

	/// Where the host's authorization server is, itself.
	pub(super) fn protected_resource(&self) -> Response {
		PdsAnswer::json(value!({
			"resource": (self.url()),
			"authorization_servers": [(self.url())],
			"scopes_supported": [],
			"bearer_methods_supported": ["header"],
			"resource_documentation": "https://atproto.com",
		}))
	}

	/// What the host's authorization server does.
	pub(super) fn authorization_server(&self) -> Response {
		let url = self.url();
		PdsAnswer::json(value!({
			"issuer": url,
			"authorization_endpoint": (format!("{url}{}", Self::AUTHORIZE_PATH)),
			"token_endpoint": (format!("{url}/oauth/token")),
			"revocation_endpoint": (format!("{url}/oauth/revoke")),
			"pushed_authorization_request_endpoint": (format!("{url}/oauth/par")),
			"require_pushed_authorization_requests": true,
			"scopes_supported": ["atproto", "transition:generic", "transition:chat.bsky", "transition:email"],
			"prompt_values_supported": (Value::List(
				AppPrompt::ALL
					.iter()
					.map(|(name, _)| Value::from(*name))
					.collect()
			)),
			"response_types_supported": ["code"],
			"response_modes_supported": ["query", "fragment"],
			"grant_types_supported": ["authorization_code", "refresh_token"],
			"code_challenge_methods_supported": ["S256"],
			"token_endpoint_auth_methods_supported": ["none", "private_key_jwt"],
			"token_endpoint_auth_signing_alg_values_supported": ["ES256"],
			"dpop_signing_alg_values_supported": ["ES256"],
			"authorization_response_iss_parameter_supported": true,
			"client_id_metadata_document_supported": true,
			"protected_resources": [url],
		}))
	}

	/// The app `form` is from, proven where it says it can be.
	async fn app(&self, form: &HashMap<String, String>) -> Result<AppClient> {
		let refuse = |message: &str| -> BevyError {
			PdsRefusal::unauthorized("invalid_client", message).into()
		};
		let client_id = form
			.get("client_id")
			.ok_or_else(|| refuse("the call names no client"))?;
		let now = Timestamp::now();
		let held = lock(&self.memory.clients)
			.get(client_id.as_str())
			.filter(|(_, read)| now < *read + OAuthClientMetadata::AGE)
			.map(|(metadata, _)| metadata.clone());
		let metadata = match held {
			Some(metadata) => metadata,
			None => {
				let metadata =
					OAuthClientMetadata::read(client_id, &self.outbound())
						.await?;
				// one on its developer's machine says it all in its id, which
				// anyone may make up
				if !metadata.is_localhost() {
					self.know_client(metadata.clone(), now);
				}
				metadata
			}
		};
		let Some(keys) = &metadata.keys else {
			return AppClient {
				metadata,
				key: None,
			}
			.xok();
		};
		let assertion = form
			.get("client_assertion")
			.filter(|_| {
				form.get("client_assertion_type").map(String::as_str)
					== Some(OAuthConfidential::ASSERTION_TYPE)
			})
			.ok_or_else(|| refuse("the client did not prove who it is"))?;
		let id = Self::jwt_header(assertion)
			.and_then(|header| header["kid"].as_str().ok().map(SmolStr::new));
		let (jwk, claims) = keys
			.iter()
			.filter(|jwk| {
				id.is_none() || jwk["kid"].as_str().ok() == id.as_deref()
			})
			.find_map(|jwk| {
				Es256Key::verify_jwt(jwk, assertion)
					.ok()
					.map(|(_, claims)| (jwk, claims))
			})
			.ok_or_else(|| refuse("the client's assertion does not verify"))?;
		let claim = |name: &str| claims[name].as_str().ok();
		let exp = claims["exp"].as_u64().unwrap_or_default();
		let latest = SpaceToken::secs(now + Self::ASSERTION_AGE);
		if claim("iss") != Some(client_id)
			|| claim("sub") != Some(client_id)
			|| claim("aud") != Some(self.url())
			|| exp <= SpaceToken::secs(now)
			|| exp > latest
		{
			return Err(refuse("the client's assertion is not for this call"));
		}
		let first = claim("jti").is_some_and(|jti| {
			self.memory.first_use(
				&format!("{client_id} {jti}"),
				Timestamp::from_secs(exp as i64),
			)
		});
		if !first {
			return Err(refuse("the client's assertion was used before"));
		}
		let key = Es256Key::thumbprint_of(jwk);
		AppClient {
			metadata,
			key: Some(key),
		}
		.xok()
	}

	/// The longest an app's assertion may say it is good for.
	const ASSERTION_AGE: Duration = Duration::from_mins(5);

	/// Take `metadata` as read at `read`.
	pub(crate) fn know_client(
		&self,
		metadata: OAuthClientMetadata,
		read: Timestamp,
	) {
		let mut clients = lock(&self.memory.clients);
		if clients.len() >= HostMemory::MOST_READ {
			clients.clear();
		}
		clients.insert(metadata.client_id.clone(), (metadata, read));
	}

	/// Keep what an app asks, answering the address to send the person with.
	pub(super) async fn push_request(
		&self,
		call: &PdsCall,
	) -> Result<Response> {
		let form = call.form()?;
		// a key named here must be the one the tokens are then asked with
		let thumbprint = match call.header("dpop") {
			Some(_) => Some(self.proof(call, None)?),
			None => form.get("dpop_jkt").map(SmolStr::new),
		};
		let app = self.app(&form).await?;
		let refuse = |message: String| -> BevyError {
			PdsRefusal::new("invalid_request", message).into()
		};
		let field = |name: &str| {
			form.get(name)
				.filter(|value| !value.is_empty())
				.map(SmolStr::new)
		};
		let redirect = match field("redirect_uri") {
			Some(uri) if app.metadata.redirects_to(&uri) => uri,
			Some(uri) => {
				return Err(refuse(format!(
					"the client never said it is sent back to `{uri}`"
				)));
			}
			None => return Err(refuse("`redirect_uri` is required".into())),
		};
		if field("response_type").is_some_and(|kind| kind != "code") {
			return Err(PdsRefusal::new(
				"unsupported_response_type",
				"a sign in is answered with a code",
			)
			.into());
		}
		let challenge = field("code_challenge")
			.filter(|_| {
				field("code_challenge_method").as_deref() == Some(Pkce::METHOD)
			})
			.ok_or_else(|| {
				refuse("the call must carry an S256 `code_challenge`".into())
			})?;
		let scope = field("scope").unwrap_or(AtprotoOAuth::ATPROTO.into());
		let refuse_scope = |message: String| -> BevyError {
			PdsRefusal::new("invalid_scope", message).into()
		};
		if !app.metadata.may_ask(&scope) {
			return Err(refuse_scope(
				"the client never said it asks for this scope".into(),
			));
		}
		let prompt = match field("prompt") {
			Some(text) => Some(AppPrompt::parse(&text).ok_or_else(|| {
				refuse(format!("this host has no `prompt` of `{text}`"))
			})?),
			None => None,
		};
		// asked before a set is read from whoever publishes it
		self.memory.ask()?;
		let (scope, sets) = self
			.expand_scope(&scope)
			.await
			.map_err(|err| refuse_scope(err.to_string()))?;
		// what an app may ask is the same of anyone
		ScopeGrants::parse(&scope, &self.did()?)
			.map_err(|err| refuse_scope(err.to_string()))?;
		let request = AppRequest {
			uri: format!(
				"{}{}",
				AppRequest::SCHEME,
				Es256Key::encode(&SecureRandom::new()?.bytes::<24>())
			)
			.into(),
			client: app.metadata.client_id,
			name: app.metadata.name,
			scope,
			sets,
			prompt,
			hint: field("login_hint"),
			created: Timestamp::now(),
			expiry: Timestamp::now() + AppRequest::LIFETIME,
			redirect,
			fragment: field("response_mode").as_deref() == Some("fragment"),
			state: field("state"),
			challenge,
			thumbprint,
			client_key: app.key,
		};
		let answer = value!({
			"request_uri": (request.uri.as_str()),
			"expires_in": (AppRequest::LIFETIME.as_secs()),
		});
		self.rows().table().put(request).await?;
		PdsAnswer::json(answer)
			.with_status(StatusCode::CREATED)
			.xok()
	}

	/// What the app asked at `uri`, still waiting for an answer.
	pub async fn app_request(&self, uri: &str) -> Result<AppRequest> {
		self.rows()
			.table::<AppRequest>()
			.get(uri)
			.await?
			.filter(|request| request.expiry > Timestamp::now())
			.ok_or_else(|| {
				PdsRefusal::new(
					"invalid_request",
					"the app's request has lapsed, sign in again from the app",
				)
				.into()
			})
	}

	/// [`app_request`](Self::app_request) for the `client` that sent a person
	/// here with it, who has from now to answer.
	pub async fn meet_app(
		&self,
		uri: &str,
		client: Option<&str>,
	) -> Result<AppRequest> {
		let mut request = self.app_request(uri).await?;
		if client.is_some_and(|client| client != request.client) {
			return Err(PdsRefusal::new(
				"invalid_request",
				"the request is another client's",
			)
			.into());
		}
		let expiry = request.created + AppRequest::VISIT;
		if request.expiry < expiry {
			request.expiry = expiry;
			self.rows().table().put(request.clone()).await?;
		}
		request.xok()
	}

	/// What `request` asks of `approver` as `account`: all of it as
	/// themself, and as a group they are in only what their roles there
	/// reach any of.
	///
	/// ## Errors
	/// Errors where a scope of it is none this host understands.
	pub async fn asked_of(
		&self,
		request: &AppRequest,
		account: &Did,
		approver: &str,
	) -> Result<String> {
		// each scope read as this account's
		ScopeGrants::parse(&request.scope, account)?;
		let member = Did::parse(approver).ok().filter(|did| did != account);
		match (
			member,
			GroupBook::read(&self.account(account).await?).await?,
		) {
			(Some(member), Some(book)) => {
				book.grants(&member).scopes.reached(&request.scope, account)
			}
			_ => request.scope.clone().xok(),
		}
	}

	/// Let the app that asked at `uri` in as the account of whoever `proven`
	/// is, who has said so, answering where to send them.
	pub async fn approve_app(
		&self,
		uri: &str,
		proven: &ProvenSignIn,
	) -> Result<String> {
		let mut request = self.take_request(uri).await?;
		self.listing(&proven.did).await?;
		request.scope = self
			.asked_of(&request, &proven.did, &proven.approver)
			.await?;
		let code = Es256Key::encode(&SecureRandom::new()?.bytes::<32>());
		let redirect = request.redirect(self.url(), &[("code", &code)])?;
		self.rows()
			.table()
			.put(AppCode {
				mac: self.code_mac(&code),
				request,
				proven: proven.clone(),
				sign_in: None,
				expiry: Timestamp::now() + Self::CODE_LIFETIME,
			})
			.await?;
		redirect.xok()
	}

	/// Turn the app that asked at `uri` away, answering where to send the
	/// person.
	pub async fn refuse_app(&self, uri: &str) -> Result<String> {
		self.take_request(uri).await?.redirect(self.url(), &[
			("error", "access_denied"),
			("error_description", "you chose not to allow it"),
		])
	}

	async fn take_request(&self, uri: &str) -> Result<AppRequest> {
		let request = self.app_request(uri).await?;
		self.rows().table::<AppRequest>().remove(uri).await?;
		request.xok()
	}

	fn code_mac(&self, code: &str) -> SmolStr {
		Es256Key::encode(
			&self
				.options()
				.secret
				.mac(HostSecretUse::Password, code.as_bytes()),
		)
		.into()
	}

	/// Redeem a code or a refresh token for the next pair.
	pub(super) async fn token(&self, call: &PdsCall) -> Result<Response> {
		let thumbprint = self.proof(call, None)?;
		let form = call.form()?;
		let app = self.app(&form).await?;
		let field =
			|name: &str| form.get(name).map(String::as_str).unwrap_or_default();
		let (did, sign_in) = match field("grant_type") {
			"authorization_code" => {
				self.redeem_code(
					&app,
					thumbprint,
					field("code"),
					field("code_verifier"),
					field("redirect_uri"),
				)
				.await?
			}
			"refresh_token" => {
				self.redeem_refresh(&app, &thumbprint, field("refresh_token"))
					.await?
			}
			other => {
				return Err(PdsRefusal::new(
					"unsupported_grant_type",
					format!("`{other}` is no grant this host takes"),
				)
				.into());
			}
		};
		let SignInMeans::App { scope, .. } = &sign_in.means else {
			bevybail!("a redeemed sign in is an app's");
		};
		let (access, refresh) =
			sign_in.tokens(&did, &self.options().secret, Timestamp::now());
		PdsAnswer::json(value!({
			"access_token": access,
			"token_type": "DPoP",
			"expires_in": (SessionToken::ACCESS.as_secs()),
			"refresh_token": refresh,
			"scope": (scope.as_str()),
			"sub": (did.as_str()),
		}))
		.with_header("cache-control", "no-store")
		.xok()
	}

	fn invalid_grant(message: &str) -> BevyError {
		PdsRefusal::new("invalid_grant", message).into()
	}

	async fn redeem_code(
		&self,
		app: &AppClient,
		thumbprint: SmolStr,
		code: &str,
		verifier: &str,
		redirect: &str,
	) -> Result<(Did, HostedSignIn)> {
		let table = self.rows().table::<AppCode>();
		let Some((mut row, cid)) =
			table.get_with_cid(self.code_mac(code).as_str()).await?
		else {
			return Err(Self::invalid_grant("the code is unknown"));
		};
		if let Some(sign_in) = &row.sign_in {
			self.end_sign_in(&row.proven.did, sign_in).await?;
			return Err(Self::invalid_grant(
				"the code was redeemed before, so its sign in has ended",
			));
		}
		let request = &row.request;
		let now = Timestamp::now();
		if row.expiry <= now
			|| request.client != app.metadata.client_id
			|| request.client_key != app.key
			|| request.redirect != redirect
			|| request
				.thumbprint
				.as_ref()
				.is_some_and(|named| named != &thumbprint)
			|| Es256Key::encode(&sha2::Sha256::digest(verifier.as_bytes()))
				!= request.challenge
		{
			return Err(Self::invalid_grant(
				"the code has lapsed, or was given for another client, \
				 redirect, key or verifier",
			));
		}
		let sign_in = HostedSignIn::new(
			SignInMeans::App {
				client: request.client.clone(),
				scope: request.scope.clone(),
				thumbprint,
				client_key: app.key.clone(),
			},
			&row.proven,
			now,
		)?;
		// spent before the sign in is made, so only one redeemer makes one
		row.sign_in = Some(sign_in.id.clone());
		// kept until whoever stole it would have tried
		row.expiry = now + AppRequest::LIFETIME;
		let proven = row.proven.clone();
		match table.put_if(row, Precondition::Matches(cid)).await {
			Err(err) if TableError::is_conflict(&err) => {
				return Err(Self::invalid_grant("the code is being redeemed"));
			}
			other => other?,
		};
		self.keep_sign_in(&proven.did, &sign_in, &proven.proof)
			.await
			.map_err(|err| match PdsRefusal::of(&err) {
				Some(_) => Self::invalid_grant(
					"whoever let the app in has been signed out since",
				),
				None => err,
			})?;
		(proven.did, sign_in).xok()
	}

	async fn redeem_refresh(
		&self,
		app: &AppClient,
		thumbprint: &SmolStr,
		token: &str,
	) -> Result<(Did, HostedSignIn)> {
		let token = SessionToken::read(token, &self.options().secret)
			.filter(|token| token.refresh.is_some())
			.ok_or_else(|| {
				Self::invalid_grant("the refresh token is none of this host's")
			})?;
		let account = self.account(&token.did).await?;
		let table = account.rows().table::<HostedSignIn>();
		let now = Timestamp::now();
		let Some((sign_in, cid)) = table
			.get_with_cid(token.sign_in.as_str())
			.await?
			.filter(|(sign_in, _)| sign_in.expiry > now)
		else {
			return Err(Self::invalid_grant("the sign in has ended"));
		};
		match &sign_in.means {
			SignInMeans::App {
				client,
				thumbprint: bound,
				client_key,
				..
			} if client == &app.metadata.client_id
				&& client_key == &app.key
				&& bound == thumbprint => {}
			_ => {
				return Err(Self::invalid_grant(
					"the refresh token is another client's",
				));
			}
		}
		if token.refresh.as_ref() != Some(&sign_in.refresh) {
			// one spent already was copied by someone: neither keeps it
			table.remove(token.sign_in.as_str()).await?;
			return Err(Self::invalid_grant(
				"the refresh token was used before, so its sign in has ended",
			));
		}
		let next = sign_in.refreshed(now)?;
		match table.put_if(next.clone(), Precondition::Matches(cid)).await {
			Err(err) if TableError::is_conflict(&err) => {
				Err(Self::invalid_grant("the refresh token is being used"))
			}
			other => {
				other?;
				(token.did, next).xok()
			}
		}
	}

	/// End the sign in a token is of, whatever was presented answered alike.
	pub(super) async fn revoke(&self, call: &PdsCall) -> Result<Response> {
		let form = call.form()?;
		if let Some(token) = form
			.get("token")
			.and_then(|token| SessionToken::read(token, &self.options().secret))
			&& let Ok(account) = self.account(&token.did).await
		{
			account
				.rows()
				.table::<HostedSignIn>()
				.remove(token.sign_in.as_str())
				.await?;
		}
		PdsAnswer::done().xok()
	}
}
