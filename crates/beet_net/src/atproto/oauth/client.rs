//! The two atproto OAuth clients a beet account signs in through.
use crate::prelude::*;
use beet_core::prelude::*;

/// Which client a session was issued to, the `kind` its secret carries:
/// `oauth_public` or `oauth_confidential`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AtprotoClient {
	/// A person at a terminal or in a browser.
	OauthPublic(OAuthPublic),
	/// An unattended deploy.
	OauthConfidential(OAuthConfidential),
}

impl AtprotoClient {
	/// The client id every request names.
	pub fn client_id(&self) -> String {
		match self {
			Self::OauthPublic(client) => client.client_id().to_string(),
			Self::OauthConfidential(client) => client.client_id(),
		}
	}

	/// The form parameters naming and, for a confidential client,
	/// authenticating the client to `server` at `now`.
	pub fn authentication(
		&self,
		server: &AuthorizationServer,
		now: Timestamp,
	) -> Result<Vec<(&'static str, String)>> {
		let mut params = vec![("client_id", self.client_id())];
		if let Self::OauthConfidential(client) = self {
			params.push((
				"client_assertion_type",
				OAuthConfidential::ASSERTION_TYPE.to_string(),
			));
			params.push(("client_assertion", client.assertion(server, now)?));
		}
		params.xok()
	}

	/// The metadata document a client of `site` is described by, its
	/// `authentication` how it proves itself at the token endpoint.
	fn metadata(
		site: &str,
		metadata_path: &str,
		redirects: impl IntoIterator<Item = String>,
		name: &str,
		scope: &str,
		authentication: impl IntoIterator<Item = (&'static str, Value)>,
	) -> Value {
		let site = site.trim_end_matches('/');
		let mut document = value!({
			"client_id": (format!("{site}{metadata_path}")),
			"client_name": name,
			"client_uri": site,
			"application_type": "web",
			"grant_types": ["authorization_code", "refresh_token"],
			"response_types": ["code"],
			"redirect_uris": Value::new_list(redirects),
			"scope": scope,
			"dpop_bound_access_tokens": true,
		});
		if let Value::Map(fields) = &mut document {
			fields.0.extend(
				authentication
					.into_iter()
					.map(|(key, value)| (SmolStr::new_static(key), value)),
			);
		}
		document
	}
}

/// A public client, which holds no secret: a session it is granted, and each
/// refresh token of it, lasts at most two weeks, so a person signs in again
/// fortnightly. Its id is one of two:
///
/// - **localhost**, the spec's development exception: `http://localhost`
///   declaring its loopback redirect and its scope in the query, so no
///   metadata need be hosted, which a terminal and a page served from this
///   machine sign in through.
/// - **hosted**, the address of the metadata document a site serves
///   ([`metadata`](Self::metadata)), one static file, which a page of that
///   site signs in through with no server of its own behind it. A server lets
///   a client ask only for what its document lists, so a user who keeps their
///   records with a runtime elsewhere signs in through one whose address names
///   it ([`RUNTIME`](Self::RUNTIME)).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OAuthPublic {
	client_id: SmolStr,
}

impl OAuthPublic {
	/// The origin every localhost client id has, exactly, with no port.
	pub const ORIGIN: &'static str = "http://localhost";
	/// The loopback redirect a terminal's client id declares; the port the
	/// receiver listens on is not matched.
	pub const REDIRECT: &'static str = "http://127.0.0.1/oauth/callback";
	/// The origin a page served from this machine is redirected back to,
	/// the port aside, since a server redirects to no `localhost`.
	pub const LOOPBACK: &'static str = "http://127.0.0.1";
	/// Where a site serves a hosted client's metadata, its path.
	pub const METADATA_PATH: &'static str =
		"/oauth/public-client-metadata.json";
	/// The page of a site its consent redirects to, its path.
	pub const CALLBACK_PATH: &'static str = "/oauth/public-callback";
	/// The param of a hosted client's address naming the host of a runtime
	/// elsewhere it asks to call as its user, one for each.
	pub const RUNTIME: &'static str = "runtime";
	/// How many a client may name.
	const MOST_RUNTIMES: usize = 4;

	/// The page of a site the consent of someone connected to its server, ie
	/// over ssh from a terminal of their own, redirects to, its path: it shows
	/// the line they paste back.
	pub const TERMINAL_CALLBACK_PATH: &'static str = "/oauth/terminal-callback";

	/// The localhost client asking for `scope`, redirected to a terminal's
	/// loopback receiver.
	pub fn new(scope: &str) -> Self { Self::localhost(Self::REDIRECT, scope) }

	/// The localhost client asking for `scope`, redirected to `redirect`.
	fn localhost(redirect: &str, scope: &str) -> Self {
		Self {
			client_id: format!(
				"{}?{}",
				Self::ORIGIN,
				serde_urlencoded::to_string([
					("redirect_uri", redirect),
					("scope", scope),
				])
				.unwrap_or_default()
			)
			.into(),
		}
	}

	/// The client a page at `origin` signs in through asking for `scope`,
	/// and the redirect that brings the person back to it: the hosted one of
	/// an https site, the localhost one of a page served from this machine.
	///
	/// ## Errors
	/// Errors where a server would redirect to no page of `origin`: one
	/// neither secure nor this machine's, and `http://localhost`, whose own
	/// storage a redirect to `http://127.0.0.1` would not find.
	pub fn of_origin(origin: &str, scope: &str) -> Result<(Self, SmolStr)> {
		let metadata = Self::metadata_for(origin, scope);
		Self::of_pages(origin, (&metadata, Self::CALLBACK_PATH), scope)
	}

	/// The address within the site at `origin` of the metadata of a client
	/// asking for `scope`, naming each runtime elsewhere it asks to call.
	fn metadata_for(origin: &str, scope: &str) -> String {
		let own = origin
			.split_once("://")
			.map(|(_, host)| host.trim_end_matches('/'))
			.unwrap_or_default();
		let mut params = AtprotoOAuth::services(scope)
			.iter()
			.filter_map(|service| RecordsClient::host_of(service))
			.filter(|host| host != own)
			.map(|host| (Self::RUNTIME, host))
			.collect::<Vec<_>>();
		params.sort();
		params.dedup();
		match serde_urlencoded::to_string(params) {
			Ok(params) if !params.is_empty() => {
				format!("{}?{params}", Self::METADATA_PATH)
			}
			_ => Self::METADATA_PATH.to_string(),
		}
	}

	/// The records services of the runtimes elsewhere the client whose
	/// metadata `request` reads asks to call.
	///
	/// ## Errors
	/// Errors where one is named by anything but a host, or more are than a
	/// client may name.
	pub fn runtimes_of(request: &RequestParts) -> Result<Vec<SmolStr>> {
		let hosts = request.get_params(Self::RUNTIME);
		if hosts.len() > Self::MOST_RUNTIMES
			|| !hosts.iter().all(|host| RecordsClient::is_host(host))
		{
			return HttpError::bad_request(format!(
				"`{}` names a runtime by its host, at most {} of them",
				Self::RUNTIME,
				Self::MOST_RUNTIMES
			))
			.xmap(|err| Err(err.into()));
		}
		hosts
			.into_iter()
			.map(RecordsClient::service)
			.collect::<Vec<_>>()
			.xok()
	}

	/// [`of_origin`](Self::of_origin) for a client whose metadata and
	/// callback are at `pages` rather than the usual two, ie beside another
	/// of the same origin.
	pub fn of_pages(
		origin: &str,
		pages: (&str, &str),
		scope: &str,
	) -> Result<(Self, SmolStr)> {
		let (metadata, callback) = pages;
		let origin = origin.trim_end_matches('/');
		let redirect = format!("{origin}{callback}").into();
		let port = origin.strip_prefix(Self::LOOPBACK);
		if origin.starts_with("https://") {
			let client_id = format!("{origin}{metadata}").into();
			return (Self { client_id }, redirect).xok();
		}
		if port.is_some_and(|port| port.is_empty() || port.starts_with(':')) {
			let declared = format!("{}{callback}", Self::LOOPBACK);
			return (Self::localhost(&declared, scope), redirect).xok();
		}
		if origin.starts_with(Self::ORIGIN) {
			bevybail!(
				"an atproto sign in returns to no page of `{origin}`: open \
				 this one at `{}` instead",
				origin.replacen(Self::ORIGIN, Self::LOOPBACK, 1)
			);
		}
		bevybail!(
			"an atproto sign in returns to no page of `{origin}`, which is \
			 neither `https` nor `{}`",
			Self::LOOPBACK
		)
	}

	/// The hosted client of the https site at `origin` asking for `scope`,
	/// whose metadata lists wherever else its person is sent back to.
	pub fn of_site(origin: &str, scope: &str) -> Result<Self> {
		let origin = origin.trim_end_matches('/');
		if !origin.starts_with("https://") {
			bevybail!(
				"an atproto client is known by its site's `https` address, \
				 not `{origin}`"
			);
		}
		Self {
			client_id: format!("{origin}{}", Self::metadata_for(origin, scope))
				.into(),
		}
		.xok()
	}

	/// The metadata document `site` serves at the client's id, for a client
	/// named `name` asking for at most `scope`, its person sent back to the
	/// site's own callback, the one for whoever is connected to its server, or
	/// any of `redirects`, ie an extension's.
	pub fn metadata(
		site: &str,
		name: &str,
		scope: &str,
		redirects: &[SmolStr],
	) -> Value {
		let metadata = Self::metadata_for(site, scope);
		let pages = (metadata.as_str(), Self::CALLBACK_PATH);
		let terminal = format!(
			"{}{}",
			site.trim_end_matches('/'),
			Self::TERMINAL_CALLBACK_PATH
		);
		let redirects = core::iter::once(SmolStr::from(terminal))
			.chain(redirects.iter().cloned())
			.collect::<Vec<_>>();
		Self::metadata_of_pages(site, pages, name, scope, &redirects)
	}

	/// [`metadata`](Self::metadata) of a client at `pages`, see
	/// [`of_pages`](Self::of_pages).
	pub fn metadata_of_pages(
		site: &str,
		pages: (&str, &str),
		name: &str,
		scope: &str,
		redirects: &[SmolStr],
	) -> Value {
		let own = format!("{}{}", site.trim_end_matches('/'), pages.1);
		let redirects = core::iter::once(own)
			.chain(redirects.iter().map(ToString::to_string));
		AtprotoClient::metadata(site, pages.0, redirects, name, scope, [(
			"token_endpoint_auth_method",
			"none".into(),
		)])
	}

	/// The client id, the metadata document's address, a virtual one for a
	/// localhost client.
	pub fn client_id(&self) -> &str { &self.client_id }
}

/// A confidential client: its metadata document served by a site at
/// `https://<site>/oauth/client-metadata.json` (the client id), naming the
/// public half of a client key whose private half signs a client assertion
/// on every token request. The server binds the session to that key, so a
/// session may last indefinitely, each refresh token up to 180 days, which
/// is what an unattended deploy holds. Its one interactive consent
/// redirects to `https://<site>/oauth/callback`, whose address the operator
/// pastes back.
///
/// The site needs only the public half: [`public_keys`](Self::public_keys)
/// is committed to its package store at [`KEYS_PATH`](Self::KEYS_PATH) and
/// [`metadata`](Self::metadata) built from it, so the private key never
/// leaves the machines that sign in and refresh.
///
/// [`Debug`] names the client and its key id, never the key.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct OAuthConfidential {
	site: SmolStr,
	key_id: SmolStr,
	key: SmolStr,
	/// Where the site serves its metadata and takes its consent, the usual two
	/// where not said.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pages: Option<(SmolStr, SmolStr)>,
}

impl core::fmt::Debug for OAuthConfidential {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.debug_struct("OAuthConfidential")
			.field("client_id", &self.client_id())
			.field("key_id", &self.key_id)
			.finish_non_exhaustive()
	}
}

impl OAuthConfidential {
	/// Where a site serves the metadata, its path.
	pub const METADATA_PATH: &'static str = "/oauth/client-metadata.json";
	/// Where the consent redirects, its path.
	pub const CALLBACK_PATH: &'static str = "/oauth/callback";
	/// Where the site's package store keeps the client's public key set.
	pub const KEYS_PATH: FwdPath = fwd_path!("atproto/client-keys.json");
	/// The client authentication RFC 7523 names.
	pub const ASSERTION_TYPE: &'static str =
		"urn:ietf:params:oauth:client-assertion-type:jwt-bearer";
	/// How long a client assertion is good for.
	const ASSERTION_LIFETIME: Duration = Duration::from_secs(60);

	/// The client `site` (an https origin, ie `https://beetmania.beet.org`) serves,
	/// signing with `key`, named in its key set by `key_id`.
	pub fn new(
		site: impl AsRef<str>,
		key_id: impl Into<SmolStr>,
		key: &Es256Key,
	) -> Self {
		Self {
			site: site.as_ref().trim_end_matches('/').into(),
			key_id: key_id.into(),
			key: key.secret(),
			pages: None,
		}
	}

	/// This client with its metadata and its callback at `pages` rather than
	/// the usual two, ie beside another of the same site.
	pub fn with_pages(mut self, pages: (&str, &str)) -> Self {
		self.pages = Some((pages.0.into(), pages.1.into()));
		self
	}

	fn pages(&self) -> (&str, &str) {
		self.pages.as_ref().map_or(
			(Self::METADATA_PATH, Self::CALLBACK_PATH),
			|(metadata, callback)| (metadata, callback),
		)
	}

	/// The site serving the client, its https origin.
	pub fn site(&self) -> &str { &self.site }

	/// The client id, the metadata document's url.
	pub fn client_id(&self) -> String {
		format!("{}{}", self.site, self.pages().0)
	}

	/// The redirect the consent lands on.
	pub fn redirect_uri(&self) -> String {
		format!("{}{}", self.site, self.pages().1)
	}

	/// The client key.
	pub fn key(&self) -> Result<Es256Key> { Es256Key::from_secret(&self.key) }

	/// The public key set the metadata names: the client key's public
	/// half, named by its key id.
	pub fn public_keys(&self) -> Result<Value> {
		let mut jwk = self.key()?.public_jwk();
		jwk.insert("kid", self.key_id.as_str())?;
		jwk.insert("alg", Es256Key::ALG)?;
		jwk.insert("use", "sig")?;
		value!({ "keys": [jwk] }).xok()
	}

	/// The metadata document `site` serves at its client id, for a client
	/// named `name` asking for `scope`, naming the public key set `keys`
	/// ([`public_keys`](Self::public_keys)).
	pub fn metadata(site: &str, name: &str, scope: &str, keys: Value) -> Value {
		let pages = (Self::METADATA_PATH, Self::CALLBACK_PATH);
		Self::metadata_of_pages(site, pages, name, scope, keys)
	}

	/// [`metadata`](Self::metadata) of a client at `pages`, see
	/// [`with_pages`](Self::with_pages).
	pub fn metadata_of_pages(
		site: &str,
		pages: (&str, &str),
		name: &str,
		scope: &str,
		keys: Value,
	) -> Value {
		AtprotoClient::metadata(
			site,
			pages.0,
			[format!("{}{}", site.trim_end_matches('/'), pages.1)],
			name,
			scope,
			[
				("token_endpoint_auth_method", "private_key_jwt".into()),
				("token_endpoint_auth_signing_alg", Es256Key::ALG.into()),
				("jwks", keys),
			],
		)
	}

	/// The client assertion for `server` at `now`: a JWT signed by the
	/// client key, issued by and about the client, addressed to the issuer.
	pub fn assertion(
		&self,
		server: &AuthorizationServer,
		now: Timestamp,
	) -> Result<String> {
		let client_id = self.client_id();
		self.key()?.sign_jwt(
			&value!({ "kid": (self.key_id.as_str()) }),
			&value!({
				"iss": (client_id.as_str()),
				"sub": (client_id.as_str()),
				"aud": (server.issuer.as_str()),
				"jti": (Es256Key::encode(&SecureRandom::new()?.bytes::<16>())),
				"iat": (now.secs()),
				"exp": ((now + Self::ASSERTION_LIFETIME).secs()),
			}),
		)
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// The localhost client id declares its redirect and scope, encoded.
	#[beet_core::test]
	fn declares_a_localhost_client() {
		let client = OAuthPublic::new("atproto repo:*");
		client
			.client_id()
			.xpect_starts_with(
				"http://localhost?redirect_uri=http%3A%2F%2F127.0.0.1%2Foauth%2Fcallback",
			)
			.xpect_ends_with("&scope=atproto+repo%3A*");
	}

	/// A page signs in through the client its own origin can be redirected
	/// to, and one no server redirects to is refused saying where to go.
	#[beet_core::test]
	fn picks_the_client_of_an_origin() {
		let (client, redirect) =
			OAuthPublic::of_origin("https://beet.example", "atproto").unwrap();
		let metadata = OAuthPublic::metadata(
			"https://beet.example/",
			"Beet",
			"atproto",
			&[],
		);
		let field = |value: &Value| value.as_str().unwrap().to_string();
		field(&metadata["client_id"]).xpect_eq(client.client_id());
		field(&metadata["redirect_uris"][0]).xpect_eq(redirect);
		field(&metadata["token_endpoint_auth_method"]).xpect_eq("none");

		let (client, redirect) =
			OAuthPublic::of_origin("http://127.0.0.1:8337", "atproto").unwrap();
		client.client_id().xpect_eq(
			"http://localhost?redirect_uri=http%3A%2F%2F127.0.0.1%2Foauth%2Fpublic-callback&scope=atproto",
		);
		redirect
			.as_str()
			.xpect_eq("http://127.0.0.1:8337/oauth/public-callback");

		OAuthPublic::of_origin("http://localhost:8337", "atproto")
			.unwrap_err()
			.to_string()
			.xpect_contains("`http://127.0.0.1:8337`");
		OAuthPublic::of_origin("http://127.0.0.1.example", "atproto")
			.unwrap_err();
		OAuthPublic::of_origin("http://beet.example", "atproto").unwrap_err();
	}

	/// The metadata names the public key the assertion verifies against.
	#[beet_core::test]
	fn asserts_with_the_published_key() {
		let key = Es256Key::generate().unwrap();
		let client =
			OAuthConfidential::new("https://beet.example/", "k1", &key);
		let metadata = OAuthConfidential::metadata(
			client.site(),
			"Beetmania",
			"atproto",
			client.public_keys().unwrap(),
		);
		metadata["client_id"]
			.as_str()
			.unwrap()
			.xpect_eq("https://beet.example/oauth/client-metadata.json");
		let jwk = metadata["jwks"]["keys"][0].clone();
		jwk["kid"].as_str().unwrap().xpect_eq("k1");
		let server = AuthorizationServer {
			issuer: "https://pds.example".into(),
			authorization_endpoint: default(),
			token_endpoint: default(),
			pushed_authorization_request_endpoint: default(),
			revocation_endpoint: None,
			response_modes_supported: default(),
			prompt_values_supported: Vec::new(),
		};
		let (header, claims) = Es256Key::verify_jwt(
			&jwk,
			&client.assertion(&server, Timestamp::from_secs(10)).unwrap(),
		)
		.unwrap();
		header["kid"].as_str().unwrap().xpect_eq("k1");
		claims["aud"]
			.as_str()
			.unwrap()
			.xpect_eq("https://pds.example");
		format!("{client:?}")
			.xnot()
			.xpect_contains(key.secret().as_str());
	}
}
