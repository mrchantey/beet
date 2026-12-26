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
	/// The name it was signed in by, `None` for a sign in by did.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub handle: Option<SmolStr>,
	/// The client the session was issued to.
	#[serde(flatten)]
	pub client: AtprotoClient,
	/// The server that issued it, which refreshes it.
	pub server: AuthorizationServer,
	/// The scope granted.
	pub scope: SmolStr,
	/// The package whose pages the user signed in on, which alone the scope
	/// was granted to, `None` for a login no package asked for.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub package: Option<PackageAddress>,
	/// The key every token is bound to.
	dpop_key: KeptDpopKey,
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
		dpop_key: &DpopKey,
		answer: TokenResponse,
		now: Timestamp,
	) -> Self {
		Self {
			did: answer.sub.clone(),
			handle: None,
			client,
			server,
			scope: answer.scope.clone(),
			package: None,
			dpop_key: dpop_key.kept(),
			tokens: OAuthTokens::signed_in(
				answer.access_token.clone(),
				answer.refresh_token.clone(),
				answer.lifetime(),
				now,
			),
		}
	}

	/// This session of an account signed in by `handle`.
	pub fn with_handle(mut self, handle: Option<SmolStr>) -> Self {
		self.handle = handle;
		self
	}

	/// This session of a user signed in on the pages of `package`.
	pub fn with_package(mut self, package: PackageAddress) -> Self {
		self.package = Some(package);
		self
	}

	/// Read the session a secret holds, naming the secret when it is not
	/// one.
	pub fn parse(secret: &str, text: &str) -> Result<Self> {
		json_ext::from_str::<Self>(text).map_err(|err| {
			bevyhow!(
				"`{secret}` does not hold an atproto OAuth session ({err}): \
				 sign in again"
			)
		})
	}

	/// The session as its secret's value.
	pub fn to_secret(&self) -> Result<String> { json_ext::to_string(self) }

	/// Keep the session in `store` as `secret`, answering its value where
	/// the store would not have it, to be kept by hand: a sign in is never
	/// lost.
	pub async fn keep(
		&self,
		store: &SecretStore,
		secret: &SecretRef,
	) -> Result<Option<String>> {
		let session = self.to_secret()?;
		let kept = store
			.overwrite(
				secret,
				&session,
				Some("atproto OAuth session, rotated on refresh"),
				Some(SecretRoll::manual("beet atproto/login")),
			)
			.await;
		match kept {
			Ok(()) => None.xok(),
			Err(err) => {
				warn!(
					"{} would not keep the session ({err}), so it is \
					 printed: seal it with `beet secrets/set {} \
					 --role=env_var`",
					store.describe(),
					secret
				);
				Some(session).xok()
			}
		}
	}

	/// The token set.
	pub fn tokens(&self) -> &OAuthTokens { &self.tokens }

	/// The DPoP key every token is bound to.
	///
	/// ## Errors
	/// Errors where a browser held it and this is not that browser.
	pub async fn dpop_key(&self) -> Result<DpopKey> {
		self.dpop_key.open().await
	}

	/// Let go of a key this browser holds for the session.
	pub(super) async fn forget_key(&self) -> Result {
		self.dpop_key.forget().await
	}

	/// End the session: its refresh token revoked at the server that issued
	/// it, and a key this browser holds for it let go of whatever the server
	/// says.
	///
	/// ## Errors
	/// Errors where the server could not be told, the session then living on
	/// there until it lapses.
	pub async fn end(&self, now: Timestamp) -> Result {
		let revoked = async {
			match self.tokens.refresh_token() {
				Some(token) => {
					self.server
						.revoke(
							&self.client,
							token,
							&self.dpop_key().await?,
							now,
						)
						.await
				}
				None => OK,
			}
		}
		.await;
		self.forget_key().await?;
		revoked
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
				 sign in again",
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
				&params,
				&self.dpop_key().await?,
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
