//! The authorization server a PDS names, and the requests a client sends it.
use crate::prelude::*;
use alloc::sync::Arc;
use beet_core::prelude::*;

/// An atproto authorization server, as its metadata document
/// (`/.well-known/oauth-authorization-server`) describes it: the endpoints a
/// login and a refresh reach. Found from a PDS through its protected
/// resource metadata ([`discover`](Self::discover)).
///
/// Every request it sends carries a DPoP proof and is retried once on a
/// `use_dpop_nonce` refusal with the nonce the server answered, which is
/// tracked per server ([`DpopNonce`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuthorizationServer {
	/// The server's identifier, which a redirect's `iss` must equal.
	pub issuer: SmolStr,
	/// Where the person approves the request.
	pub authorization_endpoint: SmolStr,
	/// Where a code or a refresh token is redeemed.
	pub token_endpoint: SmolStr,
	/// Where an authorization request is pushed (PAR, RFC 9126).
	pub pushed_authorization_request_endpoint: SmolStr,
	/// Where a session is ended (RFC 7009), `None` where the server names
	/// none.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub revocation_endpoint: Option<SmolStr>,
	/// How the server may answer a redirect, empty where it does not say.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub response_modes_supported: Vec<SmolStr>,
	/// What a client may ask the server to show the person, ie `create`,
	/// empty where it does not say.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub prompt_values_supported: Vec<SmolStr>,
}

/// The token endpoint's answer.
#[derive(Debug, Clone, Deserialize)]
pub struct TokenResponse {
	/// The DPoP-bound access token.
	pub access_token: SmolStr,
	/// Always `DPoP`.
	#[serde(default)]
	pub token_type: SmolStr,
	/// Seconds until the access token lapses.
	#[serde(default)]
	pub expires_in: Option<u64>,
	/// The single use refresh token that replaces the one redeemed.
	#[serde(default)]
	pub refresh_token: Option<SmolStr>,
	/// The scope granted, which may be narrower than the one asked.
	#[serde(default)]
	pub scope: SmolStr,
	/// The account the session is for.
	pub sub: Did,
}

impl TokenResponse {
	/// How long an access token lives when the server says nothing.
	const DEFAULT_LIFETIME: Duration = Duration::from_secs(5 * 60);

	/// How long the access token lives.
	pub fn lifetime(&self) -> Duration {
		self.expires_in
			.map(Duration::from_secs)
			.unwrap_or(Self::DEFAULT_LIFETIME)
	}

	/// Refuse a session for another account than `did`, or one granted
	/// without the `atproto` scope, as the spec requires of every client.
	pub fn check(&self, did: &Did) -> Result {
		if &self.sub != did {
			bevybail!(
				"the authorization server signed in {}, not the {did} asked for",
				self.sub
			);
		}
		if !self
			.scope
			.split(' ')
			.any(|scope| scope == AtprotoOAuth::ATPROTO)
		{
			bevybail!(
				"the session was granted `{}`, which lacks the required `atproto`",
				self.scope
			);
		}
		OK
	}
}

/// A form the authorization server refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{url} answered {status} {code}: {message}")]
pub struct TokenRefusal {
	/// The endpoint asked.
	pub url: SmolStr,
	/// Its status.
	pub status: StatusCode,
	/// The OAuth error it names, ie `invalid_grant`.
	pub code: SmolStr,
	/// What it says of it.
	pub message: SmolStr,
}

impl TokenRefusal {
	/// The error of a grant that is over: a refresh token spent, revoked or
	/// older than the server keeps one.
	pub const INVALID_GRANT: &'static str = "invalid_grant";
	/// The error of a client whose metadata the server could not read, which
	/// it asks the client's own site for before anything else, so nothing of
	/// the form was spent.
	pub const INVALID_CLIENT_METADATA: &'static str = "invalid_client_metadata";

	/// Whether `err` is a refusal of the scope asked for.
	pub fn is_of_scope(err: &BevyError) -> bool {
		err.downcast_ref::<Self>()
			.is_some_and(|refusal| refusal.code == "invalid_scope")
	}

	/// Whether `err` is a refusal of a grant that is over, which only a sign
	/// in mends.
	pub fn is_over(err: &BevyError) -> bool {
		err.downcast_ref::<Self>()
			.is_some_and(|refusal| refusal.code == Self::INVALID_GRANT)
	}
}

/// The latest DPoP nonce one server answered, shared by every clone: a
/// server's nonce rotates, so each answer replaces the last.
#[derive(Debug, Clone, Default)]
pub struct DpopNonce(Arc<RwLock<Option<SmolStr>>>);

impl DpopNonce {
	/// The header a server answers a nonce in.
	pub const HEADER: &'static str = "dpop-nonce";
	/// The error a server refuses a proof with when it wants a new nonce.
	pub const USE_NONCE: &'static str = "use_dpop_nonce";

	/// The nonce last answered.
	pub fn get(&self) -> Option<SmolStr> {
		self.0
			.read()
			.unwrap_or_else(bevy::platform::sync::PoisonError::into_inner)
			.clone()
	}

	/// Keep the nonce `headers` carry, answering whether there was one.
	pub fn update(&self, headers: &HeaderMap) -> bool {
		let Some(nonce) = headers.first_raw(Self::HEADER) else {
			return false;
		};
		*self
			.0
			.write()
			.unwrap_or_else(bevy::platform::sync::PoisonError::into_inner) =
			Some(nonce.into());
		true
	}
}

impl AuthorizationServer {
	/// What the server answers a form with, a minute to do it in: a refresh
	/// token or a code is spent once redeemed whether or not its answer is
	/// heard, so giving up early costs the session.
	const FORM_BOUNDS: AnswerBounds = AnswerBounds {
		timeout: Duration::from_secs(60),
		..Outbound::BOUNDS
	};

	/// The authorization server of the PDS at `pds`: its protected resource
	/// metadata names the server, whose metadata names the endpoints, and
	/// whose `issuer` must be the url it was fetched from. The two are often
	/// one host and need not be, a provider of many PDSs signing in at one
	/// address for them all.
	///
	/// ## Errors
	/// Errors with a [`ProviderLack`] where either lacks what a sign in needs.
	pub async fn discover(pds: &str) -> Result<Self> {
		Self::discover_by(pds, None).await
	}

	/// [`discover`](Self::discover) for a server signing in whoever asks,
	/// which `outbound` keeps to addresses it may be sent to.
	pub(crate) async fn discover_by(
		pds: &str,
		outbound: Option<Outbound>,
	) -> Result<Self> {
		let check_address = |provider: &str, url: &str| {
			Self::check_address(provider, url)?;
			match outbound {
				Some(outbound) => outbound.check(&Url::parse(url)?),
				None => OK,
			}
		};
		let pds = pds.trim_end_matches('/');
		check_address(pds, pds)?;
		let resource = Self::document(
			format!("{pds}/.well-known/oauth-protected-resource"),
			"offers no OAuth sign in",
		)
		.await?
		.into_serde::<ProtectedResource>()?;
		let Some(issuer) = resource.authorization_servers.first() else {
			return Err(ProviderLack::new(
				pds,
				"names no authorization server to sign in at",
			)
			.into());
		};
		let issuer = issuer.trim_end_matches('/');
		check_address(pds, issuer)?;
		OutboundHosts::allow_found([issuer]);
		let metadata = Self::document(
			format!("{issuer}/.well-known/oauth-authorization-server"),
			"describes no OAuth sign in",
		)
		.await?;
		if let Some(lack) = Self::lacks(&metadata) {
			return Err(ProviderLack::new(issuer, lack).into());
		}
		let server = metadata.into_serde::<Self>()?;
		if server.issuer.trim_end_matches('/') != issuer {
			bevybail!(
				"the authorization server at {issuer} names itself {}",
				server.issuer
			);
		}
		for url in [
			&server.authorization_endpoint,
			&server.token_endpoint,
			&server.pushed_authorization_request_endpoint,
		]
		.into_iter()
		.chain(&server.revocation_endpoint)
		{
			check_address(issuer, url)?;
		}
		server.allow_endpoints();
		server.xok()
	}

	/// Let its endpoints through where this process is held to any hosts
	/// ([`OutboundHosts`]).
	pub(super) fn allow_endpoints(&self) {
		OutboundHosts::allow_found(
			[
				&self.issuer,
				&self.token_endpoint,
				&self.pushed_authorization_request_endpoint,
			]
			.into_iter()
			.chain(&self.revocation_endpoint)
			.map(SmolStr::as_str),
		);
	}

	/// Refuse `url`, an address `provider` gives, unless it is https or this
	/// machine's: a page navigates to one of them, where a `javascript:` url
	/// would run as the page, and the rest are sent codes and tokens.
	fn check_address(provider: &str, url: &str) -> Result {
		let is_safe = Url::parse(url).is_ok_and(|url| match url.scheme() {
			Scheme::Https => url.host().is_some_and(|host| !host.is_empty()),
			Scheme::Http => url.is_loopback(),
			_ => false,
		});
		if !is_safe {
			return Err(ProviderLack::new(
				provider,
				format!("gives `{url}` as an address, which is not https"),
			)
			.into());
		}
		OK
	}

	/// The json document at `url`, a provider serving none lacking `lack`.
	async fn document(url: String, lack: &'static str) -> Result<Value> {
		let request = Request::get(url.as_str())
			.with_header_raw("accept", "application/json");
		let response = ProviderLack::send(Outbound::bounded(request)).await?;
		if response.status() == StatusCode::NOT_FOUND {
			return Err(ProviderLack::new(&url, lack).into());
		}
		response.into_result().await?.json::<Value>().await
	}

	/// What the server `metadata` describes lacks of what atproto's profile
	/// asks of every one, `None` where nothing: an endpoint it must name, or
	/// a list it gives that leaves out what the flow uses.
	fn lacks(metadata: &Value) -> Option<String> {
		let endpoints = [
			("issuer", "name of its own"),
			("authorization_endpoint", "page to approve a sign in on"),
			("token_endpoint", "token endpoint"),
			(
				"pushed_authorization_request_endpoint",
				"pushed authorization requests",
			),
		]
		.into_iter()
		.filter(|(name, _)| metadata[*name].as_str().is_err())
		.map(|(_, lack)| lack.to_string());
		let lists = [
			("scopes_supported", AtprotoOAuth::ATPROTO),
			("dpop_signing_alg_values_supported", "ES256"),
			("code_challenge_methods_supported", Pkce::METHOD),
		]
		.into_iter()
		.filter(|(name, needed)| {
			metadata[*name].as_list().is_ok_and(|listed| {
				!listed
					.iter()
					.any(|entry| entry.as_str().ok() == Some(needed))
			})
		})
		.map(|(name, needed)| format!("`{needed}` among its `{name}`"));
		let lacks = endpoints.chain(lists).collect::<Vec<_>>();
		(!lacks.is_empty())
			.then(|| format!("offers no {}", lacks.join(", no ")))
	}

	/// Whether a redirect may answer in its url's fragment, which a browser
	/// sends to no host, so a code never reaches a static site's logs.
	pub fn answers_in_fragment(&self) -> bool {
		self.response_modes_supported
			.iter()
			.any(|mode| mode == Self::FRAGMENT)
	}

	/// Whether a sign in may make the account it signs in to.
	pub fn creates_accounts(&self) -> bool {
		self.prompt_values_supported
			.iter()
			.any(|prompt| prompt == Self::CREATE)
	}

	/// The `prompt` asking for a new account, which atproto takes from
	/// OpenID's.
	pub const CREATE: &'static str = "create";

	/// The `response_mode` answering in the redirect's fragment.
	pub const FRAGMENT: &'static str = "fragment";

	/// POST the form `params` to `url` with a DPoP proof signed by `key`,
	/// retried once on a fresh nonce, answering the json body.
	///
	/// ## Errors
	/// Errors with a [`TokenRefusal`] where the server refuses, a
	/// [`ProviderLack`] where it answers no page.
	pub async fn send_form<T: DeserializeOwned>(
		&self,
		url: &str,
		params: &[(&str, String)],
		key: &DpopKey,
		nonce: &DpopNonce,
		now: Timestamp,
	) -> Result<T> {
		self.post_form(url, params, key, nonce, now)
			.await?
			.json::<T>()
			.await
	}

	/// End the session `refresh_token` keeps, where the server takes it.
	pub async fn revoke(
		&self,
		client: &AtprotoClient,
		refresh_token: &str,
		key: &DpopKey,
		now: Timestamp,
	) -> Result {
		let Some(url) = &self.revocation_endpoint else {
			return OK;
		};
		let mut params = vec![("token", refresh_token.to_string())];
		params.extend(client.authentication(self, now)?);
		self.post_form(url, &params, key, &default(), now).await?;
		OK
	}

	/// What asking for the client metadata at `client` gives, and how soon,
	/// for whoever is to mend it.
	async fn reads(client: &str) -> String {
		let start = Instant::now();
		let answer = Request::get(client)
			.with_bounds(Self::FORM_BOUNDS)
			.xmap(Outbound::bounded)
			.send()
			.await;
		let took = time_ext::pretty_print_duration(start.elapsed());
		match answer {
			Ok(response) => {
				format!("`{client}` answers {} in {took}", response.status())
			}
			Err(err) => format!("`{client}` does not answer: {err}"),
		}
	}

	/// The form `body` posted to `url` under the DPoP `proof`, its answer
	/// bounded by [`FORM_BOUNDS`](Self::FORM_BOUNDS).
	fn form_request(url: &str, body: &str, proof: &str) -> Request {
		Request::post(url)
			.with_body(body.to_string())
			.with_content_type(MediaType::FormUrlEncoded)
			.with_header_raw("DPoP", proof)
			.with_bounds(Self::FORM_BOUNDS)
			.xmap(Outbound::bounded)
	}

	/// The server's answer to the form `params` posted to `url`, see
	/// [`send_form`](Self::send_form).
	async fn post_form(
		&self,
		url: &str,
		params: &[(&str, String)],
		key: &DpopKey,
		nonce: &DpopNonce,
		now: Timestamp,
	) -> Result<Response> {
		let body = serde_urlencoded::to_string(params)?;
		let mut retried = false;
		let mut reread = false;
		loop {
			let proof = DpopProof {
				method: "POST",
				url,
				nonce: nonce.get().as_deref(),
				access_token: None,
			}
			.sign(key, now)
			.await?;
			let response =
				ProviderLack::send(Self::form_request(url, &body, &proof))
					.await?;
			let fresh = nonce.update(response.headers());
			if response.status().is_ok() {
				return Ok(response);
			}
			let status = response.status();
			let text = response.text().await.unwrap_or_default();
			let error = Value::parse_json(&text).unwrap_or_default();
			let code = error["error"].as_str().unwrap_or_default().to_string();
			if code == DpopNonce::USE_NONCE && fresh && !retried {
				retried = true;
				continue;
			}
			if code == DpopNonce::USE_NONCE && !fresh {
				return Err(ProviderLack::new(
					url,
					"asks for a `DPoP-Nonce` and does not let a page read it",
				)
				.into());
			}
			let mut message = error["error_description"]
				.as_str()
				.unwrap_or(&text)
				.to_string();
			if code == TokenRefusal::INVALID_CLIENT_METADATA {
				let client = params
					.iter()
					.find(|(name, _)| *name == "client_id")
					.map(|(_, client)| client.as_str())
					.unwrap_or_default();
				// a site asleep is woken by being asked, too late for the
				// request that woke it
				if !reread {
					reread = true;
					warn!(
						"`{url}` could not read this client's metadata at \
						 `{client}` ({message}), so it is asked again"
					);
					continue;
				}
				message = format!(
					"{message}, twice; from here {}",
					Self::reads(client).await
				);
			}
			return Err(TokenRefusal {
				url: url.into(),
				status,
				message: message.into(),
				code: code.into(),
			}
			.into());
		}
	}

	/// Push an authorization request, answering the `request_uri` the
	/// authorization url carries.
	pub async fn push(
		&self,
		params: &[(&str, String)],
		key: &DpopKey,
		nonce: &DpopNonce,
		now: Timestamp,
	) -> Result<SmolStr> {
		self.send_form::<PushedRequest>(
			&self.pushed_authorization_request_endpoint,
			params,
			key,
			nonce,
			now,
		)
		.await?
		.request_uri
		.xok()
	}

	/// The url the person opens to approve the pushed request.
	pub fn authorize_url(&self, client_id: &str, request_uri: &str) -> String {
		format!(
			"{}?{}",
			self.authorization_endpoint,
			serde_urlencoded::to_string([
				("client_id", client_id),
				("request_uri", request_uri),
			])
			.unwrap_or_default()
		)
	}
}

#[derive(Deserialize)]
struct ProtectedResource {
	#[serde(default)]
	authorization_servers: Vec<SmolStr>,
}

#[derive(Deserialize)]
struct PushedRequest {
	request_uri: SmolStr,
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// A provider's metadata, as the profile asks for it.
	fn metadata() -> Value {
		value!({
			"issuer": "https://pds.example",
			"authorization_endpoint": "https://pds.example/oauth/authorize",
			"token_endpoint": "https://pds.example/oauth/token",
			"pushed_authorization_request_endpoint": "https://pds.example/oauth/par",
			"scopes_supported": ["atproto"],
			"dpop_signing_alg_values_supported": ["ES256", "ES256K"],
			"code_challenge_methods_supported": ["S256"],
		})
	}

	/// What a server leaves out of the profile is said in words, a list it
	/// gives none of assumed whole.
	#[beet_core::test]
	fn names_what_a_server_lacks() {
		AuthorizationServer::lacks(&metadata()).xpect_none();
		AuthorizationServer::lacks(&value!({
			"issuer": "https://pds.example",
			"authorization_endpoint": "https://pds.example/oauth/authorize",
			"token_endpoint": "https://pds.example/oauth/token",
			"pushed_authorization_request_endpoint": "https://pds.example/oauth/par",
		}))
		.xpect_none();
		AuthorizationServer::lacks(&value!({
			"issuer": "https://pds.example",
			"authorization_endpoint": "https://pds.example/oauth/authorize",
			"token_endpoint": "https://pds.example/oauth/token",
			"scopes_supported": ["openid"],
		}))
		.xpect_eq(Some(
			"offers no pushed authorization requests, no `atproto` among its \
			 `scopes_supported`"
				.to_string(),
		));
		ProviderLack::new("https://pds.example/oauth/par", "did not answer")
			.to_string()
			.xpect_eq("pds.example cannot sign you in here: it did not answer");
	}

	/// An address a page would leave for, or send a code or a token to, is
	/// https or this machine's, so a provider runs nothing as the page.
	#[beet_core::test]
	fn refuses_an_unsafe_address() {
		let check = |url| {
			AuthorizationServer::check_address("https://pds.example", url)
		};
		for url in [
			"https://pds.example/oauth/authorize",
			"http://127.0.0.1:8337/oauth/authorize",
			"http://localhost:8337/oauth/authorize",
			"http://[::1]:8337/oauth/authorize",
		] {
			check(url).unwrap();
		}
		for url in [
			"javascript:alert(document.domain)//",
			" JavaScript:alert(1)//https://pds.example",
			"data:text/html,<script></script>",
			"http://pds.example/oauth/authorize",
			"http://127.0.0.1@elsewhere.example/",
			"http://[::1]@elsewhere.example/",
			"//elsewhere.example/oauth/authorize",
			"/oauth/authorize",
			"https://",
			"",
		] {
			check(url)
				.unwrap_err()
				.to_string()
				.xpect_starts_with("pds.example cannot sign you in here");
		}
	}

	/// A server that could not read the client's metadata is asked once more,
	/// by when the site it asked is awake; refused again, the error says what
	/// the metadata answers from here.
	#[cfg(all(feature = "ureq", not(target_arch = "wasm32")))]
	#[beet_core::test]
	async fn asks_again_where_metadata_went_unread() {
		use std::io::Read;
		use std::io::Write;

		const UNREAD: (&str, &str) = (
			"400 Bad Request",
			r#"{"error":"invalid_client_metadata","error_description":"Unable to obtain client metadata"}"#,
		);
		let ask = async |answers: Vec<(&'static str, &'static str)>| {
			let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
			let url = format!("http://{}", listener.local_addr().unwrap());
			std::thread::spawn(move || {
				for (status, body) in answers {
					let mut stream = listener.accept().unwrap().0;
					stream.read(&mut [0; 4096]).unwrap();
					write!(
						stream,
						"HTTP/1.1 {status}\r\nConnection: close\r\n\
						 Content-Length: {}\r\n\r\n{body}",
						body.len()
					)
					.unwrap();
				}
			});
			metadata()
				.into_serde::<AuthorizationServer>()
				.unwrap()
				.send_form::<Value>(
					&url,
					&[("client_id", format!("{url}/client.json"))],
					&DpopKey::generate().await.unwrap(),
					&default(),
					Timestamp::now(),
				)
				.await
		};
		ask(vec![UNREAD, ("200 OK", r#"{"request_uri":"urn:1"}"#)])
			.await
			.unwrap()["request_uri"]
			.as_str()
			.unwrap()
			.xpect_eq("urn:1");
		ask(vec![UNREAD, UNREAD, ("404 Not Found", "")])
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("Unable to obtain client metadata, twice")
			.xpect_contains("/client.json` answers 404");
	}

	/// A slow answer to a form is waited out past what any other request to a
	/// server is given, since what the form redeems is spent once sent.
	#[beet_core::test]
	fn a_form_outwaits_a_document() {
		let request = AuthorizationServer::form_request(
			"https://pds.example/oauth/token",
			"grant_type=refresh_token",
			"proof",
		);
		request.redirects.is_none().xpect_true();
		let bounds = request.bounds.unwrap();
		bounds.timeout.xpect_eq(Duration::from_secs(60));
		bounds.timeout.xpect_greater_than(Outbound::BOUNDS.timeout);
		bounds.max_bytes.xpect_eq(Outbound::BOUNDS.max_bytes);
	}

	/// A server signing in whoever asks is sent to no address of its own
	/// network, which a person's own device may be.
	#[beet_core::test]
	async fn a_server_is_kept_to_public_addresses() {
		let outbound = Outbound::of("https://pds.example");
		for pds in [
			"http://127.0.0.1:1",
			"https://10.0.0.8",
			"https://db.internal",
		] {
			AuthorizationServer::discover_by(pds, Some(outbound))
				.await
				.unwrap_err()
				.to_string()
				.xpect_contains("is no public https url");
		}
	}
}
