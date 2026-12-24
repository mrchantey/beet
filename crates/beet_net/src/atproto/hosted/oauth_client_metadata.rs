//! [`OAuthClientMetadata`]: what an app says of itself.
use crate::prelude::*;
use beet_core::prelude::*;

/// What an app asking to sign in says of itself, the document its client id
/// is the address of. An app on a person's own machine has no address, so
/// its id says it instead ([`OAuthPublic`]).
#[derive(Debug, Clone, PartialEq)]
pub struct OAuthClientMetadata {
	/// Its id.
	pub client_id: SmolStr,
	/// What it calls itself, which nothing vouches for.
	pub name: Option<SmolStr>,
	/// Every address a sign in may be sent back to.
	pub redirect_uris: Vec<SmolStr>,
	/// Every scope it may ask for.
	pub scope: String,
	/// The keys it proves who it is with, `None` for one that cannot.
	pub keys: Option<Vec<Value>>,
}

impl OAuthClientMetadata {
	/// How long an app's word on itself is taken without asking again.
	pub const AGE: Duration = Duration::from_mins(10);

	/// What the app `client_id` says of itself.
	pub(super) async fn read(
		client_id: &str,
		outbound: &Outbound,
	) -> Result<Self> {
		let origin = client_id.split(['?', '#']).next().unwrap_or_default();
		if origin.trim_end_matches('/') == OAuthPublic::ORIGIN {
			return Self::localhost(client_id);
		}
		let url = Url::parse(client_id)
			.map_err(|_| Self::refusal("the client id is no address"))?;
		if url.scheme() != &Scheme::Https
			|| url.path().is_empty()
			|| client_id.contains(['#', '?'])
		{
			return Err(Self::refusal(
				"a client id is the https address of its metadata",
			));
		}
		let ask = async |url: &str| {
			outbound
				.json(
					Request::get(url)
						.with_header_raw("accept", "application/json")
						.with_bounds(Outbound::NAMED),
				)
				.await
				.map_err(|err| Self::refusal(format!("reading `{url}`: {err}")))
		};
		let document = ask(client_id).await?;
		let keys = match (&document["jwks"], document["jwks_uri"].as_str()) {
			(Value::Null, Ok(url)) => Some(ask(url).await?),
			(Value::Null, Err(_)) => None,
			(keys, _) => Some(keys.clone()),
		};
		Self::parse(client_id, &document, keys)
	}

	/// The app `document` describes at `client_id`, its key set `keys`.
	pub(super) fn parse(
		client_id: &str,
		document: &Value,
		keys: Option<Value>,
	) -> Result<Self> {
		let text = |name: &str| document[name].as_str().ok();
		let has = |name: &str, value: &str| {
			document[name].as_list().is_ok_and(|list| {
				list.iter().any(|item| item.as_str().ok() == Some(value))
			})
		};
		if text("client_id") != Some(client_id) {
			return Err(Self::refusal("the metadata names another client"));
		}
		if document["dpop_bound_access_tokens"].as_bool().ok() != Some(true) {
			return Err(Self::refusal(
				"the client must bind its tokens to a key, \
				 `dpop_bound_access_tokens`",
			));
		}
		if !has("response_types", "code")
			|| !has("grant_types", "authorization_code")
		{
			return Err(Self::refusal(
				"the client must sign in by an authorization code",
			));
		}
		let keys = match text("token_endpoint_auth_method") {
			Some("private_key_jwt") => {
				let keys = keys
					.as_ref()
					.and_then(|keys| keys["keys"].as_list().ok())
					.filter(|keys| !keys.is_empty())
					.ok_or_else(|| {
						Self::refusal("the client names no key of its own")
					})?;
				Some(keys.clone())
			}
			Some("none") => None,
			_ => {
				return Err(Self::refusal(
					"the client must prove who it is by `private_key_jwt`, or \
					 say `none`",
				));
			}
		};
		let native = text("application_type") == Some("native");
		let redirect_uris = document["redirect_uris"]
			.as_list()
			.map(|list| {
				list.iter()
					.filter_map(|uri| uri.as_str().ok().map(SmolStr::new))
					.collect::<Vec<_>>()
			})
			.unwrap_or_default();
		if redirect_uris.is_empty() {
			return Err(Self::refusal("the client names no redirect"));
		}
		for uri in &redirect_uris {
			if !Self::may_redirect(client_id, uri, native) {
				return Err(Self::refusal(format!(
					"the client may not be sent back to `{uri}`"
				)));
			}
		}
		Self {
			client_id: client_id.into(),
			name: text("client_name").map(SmolStr::new),
			redirect_uris,
			scope: text("scope").unwrap_or_default().into(),
			keys,
		}
		.with_atproto()
	}

	/// The app at no address, what it says written in its id.
	fn localhost(client_id: &str) -> Result<Self> {
		let query = client_id.split_once('?').map_or("", |(_, query)| query);
		let params = serde_urlencoded::from_str::<Vec<(String, String)>>(query)
			.map_err(|_| Self::refusal("the client id is malformed"))?;
		let mut redirect_uris = params
			.iter()
			.filter(|(name, _)| name == "redirect_uri")
			.map(|(_, uri)| SmolStr::new(uri))
			.collect::<Vec<_>>();
		if redirect_uris.is_empty() {
			redirect_uris =
				vec!["http://127.0.0.1/".into(), "http://[::1]/".into()];
		}
		if let Some(uri) =
			redirect_uris.iter().find(|uri| !Self::is_loopback(uri))
		{
			return Err(Self::refusal(format!(
				"an app with no address is sent back to this machine, never \
				 `{uri}`"
			)));
		}
		Self {
			client_id: client_id.into(),
			name: None,
			redirect_uris,
			scope: params
				.into_iter()
				.find(|(name, _)| name == "scope")
				.map_or_else(
					|| AtprotoOAuth::ATPROTO.into(),
					|(_, scope)| scope,
				),
			keys: None,
		}
		.with_atproto()
	}

	fn with_atproto(self) -> Result<Self> {
		match self
			.scope
			.split(' ')
			.any(|scope| scope == AtprotoOAuth::ATPROTO)
		{
			true => self.xok(),
			false => Err(Self::refusal(
				"the client must ask for the scope `atproto`",
			)),
		}
	}

	/// Whether a sign in may be sent back to `uri`, one the app named: any
	/// port of this machine where it named none.
	pub fn redirects_to(&self, uri: &str) -> bool {
		self.redirect_uris.iter().any(|named| {
			named == uri
				|| (Self::is_loopback(named)
					&& Self::is_loopback(uri)
					&& Self::without_port(named) == Self::without_port(uri))
		})
	}

	/// Whether the app may ask for every scope of `scope`.
	pub fn may_ask(&self, scope: &str) -> bool {
		scope
			.split(' ')
			.filter(|scope| !scope.is_empty())
			.all(|asked| self.scope.split(' ').any(|scope| scope == asked))
	}

	fn may_redirect(client_id: &str, uri: &str, native: bool) -> bool {
		if !Self::is_plain(uri) {
			return false;
		}
		if uri.starts_with("https://") {
			return true;
		}
		if !native {
			return false;
		}
		// a scheme of the app's own is its host turned round, so no app
		// takes another's
		let scheme = Url::parse(client_id)
			.ok()
			.and_then(|url| url.authority().map(str::to_string))
			.unwrap_or_default()
			.split('.')
			.rev()
			.collect::<Vec<_>>()
			.join(".");
		Self::is_loopback(uri)
			|| uri
				.strip_prefix(&format!("{scheme}:/"))
				.is_some_and(|path| !path.starts_with('/'))
	}

	/// Whether every reader of `uri` takes it for the same address.
	fn is_plain(uri: &str) -> bool {
		!uri.contains(|char: char| {
			matches!(char, '#' | '\\' | ' ') || char.is_control()
		})
	}

	/// Whether an app with no address said this, all of it in its id.
	pub(super) fn is_localhost(&self) -> bool {
		self.client_id.starts_with(OAuthPublic::ORIGIN)
	}

	/// Whether `uri` is of this very machine as a browser reads it: past the
	/// address only a port, then a path or a query. Anything else could make
	/// the address a user name, and what follows it the host.
	fn is_loopback(uri: &str) -> bool {
		Self::is_plain(uri)
			&& ["http://127.0.0.1", "http://[::1]"].iter().any(|origin| {
				uri.strip_prefix(origin).is_some_and(|rest| {
					let end = rest.find(['/', '?']).unwrap_or(rest.len());
					match rest[..end].strip_prefix(':') {
						Some(port) => {
							port.bytes().all(|byte| byte.is_ascii_digit())
								&& port.parse::<u16>().is_ok()
						}
						None => end == 0,
					}
				})
			})
	}

	/// The loopback address `uri` without its port.
	fn without_port(uri: &str) -> String {
		let host = match uri.starts_with("http://[::1]") {
			true => "http://[::1]",
			false => "http://127.0.0.1",
		};
		let rest = &uri[host.len()..];
		let rest = rest.strip_prefix(':').map_or(rest, |rest| {
			rest.trim_start_matches(|char: char| char.is_ascii_digit())
		});
		match rest {
			"" => format!("{host}/"),
			rest => format!("{host}{rest}"),
		}
	}

	pub(super) fn refusal(message: impl Into<String>) -> BevyError {
		PdsRefusal::new("invalid_client_metadata", message).into()
	}
}

#[cfg(test)]
mod test {
	use super::*;

	const ID: &str = "https://app.example/client.json";

	fn document() -> Value {
		value!({
			"client_id": ID,
			"client_name": "Beetmania",
			"application_type": "native",
			"dpop_bound_access_tokens": true,
			"response_types": ["code"],
			"grant_types": ["authorization_code", "refresh_token"],
			"token_endpoint_auth_method": "none",
			"redirect_uris": ["example.app:/signed-in", "http://127.0.0.1/back"],
			"scope": "atproto repo:com.example.beet",
		})
	}

	/// An app is sent back only where it said, and to any port of its own
	/// machine.
	#[beet_core::test]
	fn redirects_where_it_said() {
		let app = OAuthClientMetadata::parse(ID, &document(), None).unwrap();
		for (uri, allowed) in [
			("example.app:/signed-in", true),
			("http://127.0.0.1:8742/back", true),
			("http://127.0.0.1:8742/other", false),
			("http://127.0.0.1.evil.example/back", false),
			// a browser reads the address as a user name
			("http://127.0.0.1:1@evil.example/back", false),
			("http://127.0.0.1:87420/back", false),
			("https://app.example/back", false),
		] {
			app.redirects_to(uri).xpect_eq(allowed);
		}
		app.may_ask("atproto repo:com.example.beet").xpect_true();
		app.may_ask("atproto repo:*").xpect_false();
	}

	/// Metadata that would let one app pass for another, or lose its tokens,
	/// is refused.
	#[beet_core::test]
	fn refuses_unsafe_metadata() {
		for (name, value) in [
			("client_id", value!("https://other.example/client.json")),
			("dpop_bound_access_tokens", value!(false)),
			("redirect_uris", value!(["com.other:/signed-in"])),
			("redirect_uris", value!(["http://app.example/"])),
			("scope", value!("repo:*")),
			("token_endpoint_auth_method", value!("private_key_jwt")),
		] {
			let mut document = document();
			document.insert(name, value).unwrap();
			OAuthClientMetadata::parse(ID, &document, None).unwrap_err();
		}
	}

	/// An app with no address says what it is in its id.
	#[beet_core::test]
	fn reads_a_localhost_client() {
		let app = OAuthClientMetadata::localhost(
			OAuthPublic::new("atproto repo:*").client_id(),
		)
		.unwrap();
		app.scope.as_str().xpect_eq("atproto repo:*");
		app.redirects_to("http://127.0.0.1:8742/oauth/callback")
			.xpect_true();
		OAuthClientMetadata::localhost(
			"http://localhost?redirect_uri=https%3A%2F%2Fevil.example%2F",
		)
		.unwrap_err();
		OAuthClientMetadata::localhost(
			"http://localhost?redirect_uri=http%3A%2F%2F127.0.0.1%3A1%40evil.example%2F",
		)
		.unwrap_err();
	}
}
