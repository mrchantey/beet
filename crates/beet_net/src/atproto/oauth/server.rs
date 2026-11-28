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
	/// The authorization server of the PDS at `pds`: its protected resource
	/// metadata names the server, whose metadata names the endpoints, and
	/// whose `issuer` must be the url it was fetched from.
	pub async fn discover(pds: &str) -> Result<Self> {
		let pds = pds.trim_end_matches('/');
		let resource =
			Request::get(format!("{pds}/.well-known/oauth-protected-resource"))
				.send()
				.await?
				.into_result()
				.await?
				.json::<ProtectedResource>()
				.await?;
		let Some(issuer) = resource.authorization_servers.first() else {
			bevybail!("the PDS at {pds} names no authorization server");
		};
		let issuer = issuer.trim_end_matches('/');
		let server = Request::get(format!(
			"{issuer}/.well-known/oauth-authorization-server"
		))
		.send()
		.await?
		.into_result()
		.await?
		.json::<Self>()
		.await?;
		if server.issuer.trim_end_matches('/') != issuer {
			bevybail!(
				"the authorization server at {issuer} names itself {}",
				server.issuer
			);
		}
		server.xok()
	}

	/// POST the form `params` to `url` with a DPoP proof signed by `key`,
	/// retried once on a fresh nonce, answering the json body.
	pub async fn send_form<T: DeserializeOwned>(
		&self,
		url: &str,
		params: &[(&str, &str)],
		key: &Es256Key,
		nonce: &DpopNonce,
		now: Timestamp,
	) -> Result<T> {
		let body = serde_urlencoded::to_string(params)?;
		let mut retried = false;
		loop {
			let proof = DpopProof {
				method: "POST",
				url,
				nonce: nonce.get().as_deref(),
				access_token: None,
			}
			.sign(key, now)?;
			let response = Request::post(url)
				.with_body(body.clone())
				.with_content_type(MediaType::FormUrlEncoded)
				.with_header_raw("DPoP", &proof)
				.send()
				.await?;
			let fresh = nonce.update(response.headers());
			if response.status().is_ok() {
				return response.json::<T>().await;
			}
			let status = response.status();
			let text = response.text().await.unwrap_or_default();
			let error = Value::parse_json(&text).unwrap_or_default();
			let code = error["error"].as_str().unwrap_or_default().to_string();
			if code == DpopNonce::USE_NONCE && fresh && !retried {
				retried = true;
				continue;
			}
			bevybail!(
				"{url} answered {status} {code}: {}",
				error["error_description"].as_str().unwrap_or(&text)
			);
		}
	}

	/// Push an authorization request, answering the `request_uri` the
	/// authorization url carries.
	pub async fn push(
		&self,
		params: &[(&str, &str)],
		key: &Es256Key,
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
