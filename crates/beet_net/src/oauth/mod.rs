//! The reusable pieces of an OAuth 2.0 client.
//!
//! - [`Pkce`]: the S256 code verifier and challenge, [`PkceUse`] how a server
//!   takes one, and [`OAuthState`], the value a redirect must hand back
//!   unchanged.
//! - `LoopbackRedirect`: a one-shot receiver on beet's own `HttpServer` at the
//!   address a [`RedirectShape`] describes, by default
//!   `http://127.0.0.1:<port>/oauth/callback`, answering the browser a page
//!   saying it may close.
//! - [`OAuthBrowser`]: the authorization url handed to the operator as a
//!   notice ([`OperatorPrompt`]), opened in a browser where the platform can.
//! - [`DeviceGrant`]: the device authorization poll (RFC 8628), respecting
//!   `interval` and `slow_down`, for a machine with no browser to redirect.
//! - [`AuthorizationCode`]: the code, the issuer and whatever else a redirect
//!   answered, from the receiver or a redirect the operator pasted.
//! - [`OAuthTokens`]: an access token, its refresh token and when each was
//!   issued and lapses.
//! - [`ScopeSet`]: scopes by a server's own names.
//! - `Es256Key` and `DpopProof` (the `dpop` feature): a P-256 key signing
//!   `ES256` JSON Web Tokens, and the per-request proof of possession (RFC
//!   9449) a DPoP-bound token is presented with, signed by a `DpopKey`: one
//!   carried in the session, or one the browser holds and never shows.
//!
//! ## A whole client
//!
//! For a server that follows RFC 6749 closely enough that data says how it
//! differs (the `json` feature):
//!
//! - [`OAuthClient`]: one registered client of one server, as that data.
//! - `OAuthFlow`: its requests, a sign in by loopback, device code or pasted
//!   redirect, the client's own trade for tokens, the refresh and the revoke.
//! - [`OAuthSession`]: what a sign in granted, the value of the secret that
//!   keeps it.
//! - `RolledSession`: the `RequestAuth` over that secret, refreshed by one
//!   holder at a time in any process, and `TradedSession`, the one over tokens
//!   no person grants.
//!
//! IAM Identity Center's wire (`IdentityCenterSession`) and atproto's, whose
//! every request is signed (`AtprotoOAuth`), are their own clients' business,
//! the second keeping its session as `RolledSession` does.
mod authorization_code;
mod browser;
mod device_grant;
#[cfg(feature = "dpop")]
mod dpop_key;
#[cfg(feature = "dpop")]
mod es256;
#[cfg(feature = "json")]
mod flow;
#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
mod loopback;
mod oauth_client;
mod pkce;
mod redirect_shape;
#[cfg(feature = "json")]
mod rolled_session;
mod scope_set;
mod session;
#[cfg(feature = "json")]
mod session_slot;
mod tokens;
#[cfg(feature = "json")]
mod traded_session;
pub use authorization_code::*;
pub use browser::*;
pub use device_grant::*;
#[cfg(feature = "dpop")]
pub use dpop_key::*;
#[cfg(feature = "dpop")]
pub use es256::*;
#[cfg(feature = "json")]
pub use flow::*;
#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
pub use loopback::*;
pub use oauth_client::*;
pub use pkce::*;
pub use redirect_shape::*;
#[cfg(feature = "json")]
pub use rolled_session::*;
pub use scope_set::*;
pub use session::*;
#[cfg(feature = "json")]
pub(crate) use session_slot::*;
pub use tokens::*;
#[cfg(feature = "json")]
pub use traded_session::*;

/// A world whose async tasks run on a thread of its own, the shape a verb's
/// caller world takes, for a test of a login that spawns its receiver there.
#[cfg(all(
	any(
		test,
		all(feature = "testing", feature = "pds_host", feature = "ureq")
	),
	feature = "server",
	not(target_arch = "wasm32")
))]
pub(crate) fn threaded_world() -> beet_core::prelude::AsyncWorld {
	use crate::prelude::*;
	use beet_core::prelude::*;
	let (send, recv) = std::sync::mpsc::channel();
	std::thread::spawn(move || {
		let mut app = App::new();
		app.add_plugins((WakeRunnerPlugin::minimal(), ServerPlugin));
		send.send(app.world().resource::<AsyncWorld>().clone()).ok();
		app.run();
	});
	recv.recv().unwrap()
}
