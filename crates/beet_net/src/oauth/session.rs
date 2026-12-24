use crate::prelude::*;
use beet_core::prelude::*;

/// What a sign in granted, serialized as the value of the secret that keeps
/// it. [`Debug`] prints no token.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OAuthSession {
	/// The client it was granted to, a session of another being refused.
	pub client_id: SmolStr,
	/// The tokens.
	pub tokens: OAuthTokens,
	/// The scopes granted, `None` where the server does not say.
	#[serde(default)]
	pub granted: Option<ScopeSet>,
	/// What the callback and the token answer said that the client's
	/// [`facts`](OAuthClient::facts) name, ie `realmId`.
	#[serde(default)]
	pub facts: BTreeMap<SmolStr, SmolStr>,
}

/// Why there is no session to sign a request with, which only a sign in mends.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum OAuthSessionError {
	/// Nobody is signed in, or the server ended the grant.
	#[error("signed out: {secret} holds no session that works, sign in again")]
	SignedOut {
		/// Where the session is kept.
		secret: String,
	},
	/// The session was signed out, or in again, by another holder of its
	/// secret, whose store says what stands now.
	#[error("{secret} no longer holds this session, sign in again")]
	Replaced {
		/// Where the session is kept.
		secret: String,
	},
	/// The session was granted to another client.
	#[error(
		"{secret} holds a session of the client `{held}`, not `{client_id}`: \
		 sign in again"
	)]
	AnotherClient {
		/// Where the session is kept.
		secret: String,
		/// The client it was granted to.
		held: SmolStr,
		/// The client reading it.
		client_id: SmolStr,
	},
}

impl OAuthSessionError {
	/// Whether `err` is a [`SignedOut`](Self::SignedOut).
	pub fn is_signed_out(err: &BevyError) -> bool {
		matches!(err.downcast_ref(), Some(Self::SignedOut { .. }))
	}
}
