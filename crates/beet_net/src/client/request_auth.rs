//! The one seam a request proves who it is through.
//!
//! [`RequestAuth`] is two calls: [`authorize`](RequestAuth::authorize)
//! attaches whatever this exact request needs, and
//! [`recover`](RequestAuth::recover) reads a refusal and says whether to try
//! again. A client holds one as an `Arc<dyn RequestAuth>` and calls it around
//! every send, so a credential swaps without the client knowing its kind.
//!
//! ## Implementations
//!
//! - `AwsAuth` (the `aws` feature): Signature Version 4 as a credential
//!   source's current credential. Recovery refreshes a lapsed source, and on
//!   a clock skew refusal corrects the process's clock offset from the
//!   response `Date`.
//! - `AtprotoOAuth` (the `atproto` feature): an atproto OAuth session, its
//!   DPoP-bound access token and a proof for this exact method and url.
//!   Recovery retries with the `DPoP-Nonce` a refusal carries, and refreshes
//!   a lapsed token, writing the rotated session back through its
//!   `SecretStore`. Its two clients, `OAuthPublic` and `OAuthConfidential`,
//!   are the `atproto` module's.
//! - [`KeyAuth`]: a stored key, placed where its vendor reads one
//!   ([`KeyPlacement`]). Nothing recovers a key refused.
//! - `RolledSession` (the `oauth` feature): a person's OAuth 2.0 session with
//!   any vendor, one holder of its secret refreshing it at a time.
//! - `TradedSession` (the `oauth` feature): the tokens a client trades its own
//!   id and secret for, traded again as they lapse.
//! - [`NoAuth`]: nothing attached, ie an anonymous read of a public bucket.
//!
//! ## Why a handle and not a declared provider
//!
//! No scene declares an auth by itself: it is always part of something that
//! is declared, an `<AtprotoAccount/>`'s secret, a store's credential, a
//! stack's identity, whose own attach builds it. So it is a plain
//! `Arc<dyn RequestAuth>` held by the client that sends, rather than a
//! component with a reflect declaration, which would park a credential in
//! the world with no consumer to read it there.
use crate::prelude::*;
use beet_core::prelude::*;

/// How a request proves who it is: attach a credential, then read a refusal.
pub trait RequestAuth: 'static + Send + Sync {
	/// Attach what this request needs: a signature, a bearer token, a proof
	/// for this exact method and url.
	fn authorize(&self, request: Request) -> SendBoxedFuture<Result<Request>>;

	/// The server refused `failure`'s request: refresh, correct, or give up.
	/// `true` means the request may be retried, once.
	fn recover(&self, failure: &AuthFailure) -> SendBoxedFuture<Result<bool>> {
		let _ = failure;
		Box::pin(async { Ok(false) })
	}
}

/// What a refusal says, which is what every recovery reads: the status, the
/// protocol's error code and message, and the response headers (a `Date` to
/// correct a skewed clock by, a `DPoP-Nonce` to retry with).
#[derive(Debug, Clone)]
pub struct AuthFailure {
	/// The http status.
	pub status: StatusCode,
	/// The protocol's error code, ie `ExpiredToken`, empty when it named none.
	pub code: SmolStr,
	/// The server's explanation, empty when it gave none.
	pub message: String,
	/// The response headers.
	pub headers: HeaderMap,
}

impl AuthFailure {
	/// The first value of the header `name` carried.
	pub fn header(&self, name: &str) -> Option<&str> {
		self.headers.first_raw(name)
	}
}

/// No credential: the request is sent as it is, ie an anonymous read.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoAuth;

impl RequestAuth for NoAuth {
	fn authorize(&self, request: Request) -> SendBoxedFuture<Result<Request>> {
		Box::pin(async move { Ok(request) })
	}
}
