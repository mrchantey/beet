//! atproto OAuth (`atproto.com/specs/oauth`): the one credential a beet
//! account holds, for its public repo and its spaces alike, since an app
//! password reaches no space.
//!
//! - [`AuthorizationServer`]: the server a PDS names, discovered through its
//!   protected resource metadata, and the PAR, token and refresh requests,
//!   each carrying a DPoP proof and retried on a fresh server nonce.
//! - [`OAuthPublic`] and [`OAuthConfidential`], the two clients, which
//!   [`AtprotoClient`] tells apart by `kind`: a public client for a person at
//!   a terminal, under the `http://localhost` client id exception, or in a
//!   browser, its metadata a file its site serves, whose session lapses
//!   within two weeks, and a confidential client whose
//!   metadata a site serves at `/oauth/client-metadata.json` and whose
//!   private key signs a client assertion, for an unattended deploy.
//! - [`AtprotoSession`]: one login, serialized as the secret an
//!   `<AtprotoAccount secret="..">` names, its `kind` the credential's.
//! - [`AtprotoOAuth`]: the [`RequestAuth`] over a session in a
//!   [`SecretStore`], attaching a DPoP-bound access token to every call and
//!   writing each rotated refresh token back through the store.
//! - [`UserSignIn`]: a browser's own user, signed in across the pages it
//!   leaves for with nothing of a site's between it and their PDS.
//! - [`IdentityChange`]: what its device says once their did changed.
//! - [`ProviderLack`]: what a sign in needs and an account's provider, any
//!   there is, does not have, by name.
//! - [`AtprotoSignIn`]: the sign in that makes a session, run by
//!   `beet atproto/login` (`<AtprotoRoutes/>`, the verbs, beside
//!   `<AtprotoClientRoutes/>`, the two routes a confidential client's site
//!   serves).
//!
//! The primitives are the `oauth` module's: [`Pkce`], [`OAuthState`],
//! [`LoopbackRedirect`], [`OAuthTokens`], [`Es256Key`] and [`DpopProof`].
mod atproto_oauth;
mod client;
mod identity_watch;
mod login;
mod provider_lack;
mod routes;
mod server;
mod session;
mod sign_in_window;
mod user_sign_in;
pub use atproto_oauth::*;
pub use client::*;
pub use login::*;
pub use provider_lack::*;
pub use routes::*;
pub use server::*;
pub use session::*;
pub use sign_in_window::*;
pub use user_sign_in::*;
