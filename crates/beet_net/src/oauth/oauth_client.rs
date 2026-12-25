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
	/// The redirect address registered.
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
	/// Where its words differ from the standard's.
	pub dialect: OAuthDialect,
}

/// Where a server's words differ from RFC 6749's, those of the RFC by default.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OAuthDialect {
	/// What it calls the client's id, ie TikTok's `client_key`.
	pub client_id: &'static str,
	/// What parts the scopes it is asked for, ie TikTok's `,`.
	pub scope_separator: &'static str,
	/// The token it ends a grant by.
	pub revokes: RevokedToken,
	/// Whether a public client ends a grant under its id as HTTP Basic, with
	/// an empty secret, ie Xero's, rather than by its id in the body.
	pub revokes_by_basic: bool,
	/// Whether a code is redeemed with the scopes it was asked for, ie MYOB's.
	pub code_scopes: bool,
	/// The codes that say a grant is over beside the usual ones, ie LinkedIn's
	/// `invalid_request`.
	pub refused: &'static [&'static str],
	/// The parameters of a token's request put in its address rather than its
	/// body, ie Employment Hero's `grant_type`.
	pub token_params: &'static [&'static str],
	/// Whether a client proving itself by HTTP Basic says its id in the body
	/// too, ie SmartThings'.
	pub names_basic: bool,
}

impl Default for OAuthDialect {
	fn default() -> Self {
		Self {
			client_id: "client_id",
			scope_separator: " ",
			revokes: default(),
			revokes_by_basic: false,
			code_scopes: false,
			refused: &[],
			token_params: &[],
			names_basic: false,
		}
	}
}

/// The token a grant is ended by.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum RevokedToken {
	/// The refresh token, or the access token where there is none.
	#[default]
	Refresh,
	/// The access token, refreshed first where it lapsed, ie TikTok's.
	Access,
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
