//! One atproto OAuth login, as the secret an account names.
use crate::prelude::*;
use beet_core::prelude::*;

/// One login of one account: the client it was issued to (whose `kind` is
/// the credential's), the server that issued it, the DPoP key every token
/// is bound to, and the tokens. Serialized as the value of the secret an
/// `<AtprotoAccount secret="..">` names, json being the secret's own format.
///
/// [`Debug`] names the account, the client and the instants, never a key or
/// a token.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct AtprotoSession {
	/// The account signed in.
	pub did: Did,
	/// The client the session was issued to.
	#[serde(flatten)]
	pub client: AtprotoClient,
	/// The server that issued it, which refreshes it.
	pub server: AuthorizationServer,
	/// The scope granted.
	pub scope: SmolStr,
	/// The session's DPoP key, its secret.
	dpop_key: SmolStr,
	tokens: OAuthTokens,
}

impl core::fmt::Debug for AtprotoSession {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.debug_struct("AtprotoSession")
			.field("did", &self.did)
			.field("client", &self.client)
			.field("issuer", &self.server.issuer)
			.field("tokens", &self.tokens)
			.finish_non_exhaustive()
	}
}

impl AtprotoSession {
	/// The session a login at `now` was answered with.
	pub fn new(
		client: AtprotoClient,
		server: AuthorizationServer,
		dpop_key: &Es256Key,
		answer: TokenResponse,
		now: Timestamp,
	) -> Self {
		Self {
			did: answer.sub.clone(),
			client,
			server,
			scope: answer.scope.clone(),
			dpop_key: dpop_key.secret(),
			tokens: OAuthTokens::signed_in(
				answer.access_token.clone(),
				answer.refresh_token.clone(),
				answer.lifetime(),
				now,
			),
		}
	}

	/// Read the session a secret holds, naming the secret when it is not
	/// one.
	pub fn parse(secret: &str, text: &str) -> Result<Self> {
		json_ext::from_str::<Self>(text).map_err(|err| {
			bevyhow!(
				"`{secret}` does not hold an atproto OAuth session ({err}): \
				 sign in with `beet atproto/login` and seal what it prints"
			)
		})
	}

	/// The session as its secret's value.
	pub fn to_secret(&self) -> Result<String> { json_ext::to_string(self) }

	/// The token set.
	pub fn tokens(&self) -> &OAuthTokens { &self.tokens }

	/// The DPoP key every token is bound to.
	pub fn dpop_key(&self) -> Result<Es256Key> {
		Es256Key::from_secret(&self.dpop_key)
	}

	/// Redeem the refresh token at `now`, answering the session with the
	/// rotated pair; the refresh token is single use, so the old session is
	/// spent once this answers.
	pub async fn refresh(
		&self,
		nonce: &DpopNonce,
		now: Timestamp,
	) -> Result<Self> {
		let Some(refresh_token) = self.tokens.refresh_token() else {
			bevybail!(
				"the session of {} has lapsed and holds no refresh token: \
				 sign in again with `beet atproto/login`",
				self.did
			);
		};
		let mut params = vec![
			("grant_type", "refresh_token".to_string()),
			("refresh_token", refresh_token.to_string()),
		];
		params.extend(self.client.authentication(&self.server, now)?);
		let answer = self
			.server
			.send_form::<TokenResponse>(
				&self.server.token_endpoint,
				&params
					.iter()
					.map(|(key, value)| (*key, value.as_str()))
					.collect::<Vec<_>>(),
				&self.dpop_key()?,
				nonce,
				now,
			)
			.await?;
		answer.check(&self.did)?;
		Self {
			scope: answer.scope.clone(),
			tokens: self.tokens.refreshed(
				answer.access_token.clone(),
				answer.refresh_token.clone(),
				answer.lifetime(),
				now,
			),
			..self.clone()
		}
		.xok()
	}
}
