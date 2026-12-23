use crate::prelude::*;
use beet_core::prelude::*;

/// One vendor's OAuth 2.0 server, as one registered client sees it: everything
/// that differs between vendors, as data.
#[derive(Debug, Clone)]
pub struct OAuthClient {
	/// The id the server gave the client, no secret.
	pub client_id: SmolStr,
	/// How the client proves itself.
	pub client_auth: ClientAuth,
	/// Where a person approves it, `None` for a client trading for its own
	/// tokens.
	pub authorize: Option<Url>,
	/// Where a code, a refresh token or the client's own secret is redeemed.
	pub token: Url,
	/// Where a grant is ended (RFC 7009).
	pub revoke: Option<Url>,
	/// Where a device code is asked for (RFC 8628).
	pub device: Option<Url>,
	/// What redeeming a refresh token does to it.
	pub refresh: RefreshRule,
	/// How long a session may go unused before it ends.
	pub idle: Option<Duration>,
	/// How the server takes a [`Pkce`] pair.
	pub pkce: PkceUse,
	/// The loopback address registered.
	pub redirect: RedirectShape,
	/// More for the authorize page, ie Google's `access_type=offline`.
	pub authorize_params: Vec<(SmolStr, SmolStr)>,
	/// Whether the token endpoint reads JSON rather than a form.
	pub json_body: bool,
	/// Where a request carries the access token, [`KeyPlacement::Bearer`] for
	/// nearly all, ie Shopify's `X-Shopify-Access-Token`.
	pub placement: KeyPlacement,
	/// Callback and token fields kept as an [`OAuthSession`]'s facts, ie
	/// `realmId`.
	pub facts: Vec<SmolStr>,
}

/// How a client proves itself at a token endpoint.
#[derive(Debug, Clone)]
pub enum ClientAuth {
	/// By [`Pkce`] alone.
	Public,
	/// Its secret in the body, beside its id.
	Body(StoredSecret),
	/// Its id and secret as HTTP Basic.
	Basic(StoredSecret),
}

/// What redeeming a refresh token does to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefreshRule {
	/// It stays good, ie Google's.
	Reusable,
	/// A new one replaces it, what OAuth calls rotation.
	Rolls {
		/// How much longer the old one is good.
		grace: Duration,
	},
	/// There is none: the person signs in again, or the client trades again.
	Absent,
}
