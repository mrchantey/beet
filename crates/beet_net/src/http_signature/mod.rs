//! HTTP message signatures (RFC 9421) over the sliver of structured fields
//! (RFC 9651) they are written in, and the body digest (RFC 9530) a
//! signature covers a body by. Protocol neutral: a profile chooses what a
//! signature covers, its tag and its key, and this module computes and
//! checks it.
//!
//! - [`HttpSignature`]: the signature base (§2.5), each covered
//!   component's value, a [`DerivedComponent`] (`@method`, `@authority`,
//!   `@path`, `@query`) or a header field, and finding the one signature a
//!   tag names.
//! - [`HmacSha256`]: the one MAC every profile keys a base with, checked in
//!   constant time.
//! - [`HmacSha1`] and [`Ed25519`]: checks of what a service signs a webhook
//!   with, where it is not [`HmacSha256`].
//! - [`ContentDigest`]: a body's `sha-256` as the `Content-Digest` field.
//! - [`SfDictionary`], [`SfMember`], [`SfItem`]: the structured fields
//!   every signature header is.
//!
//! Two profiles are built on it. The spaces protocol's, in the `atproto`
//! module: `CredentialSignature`, a credential's `ecdsa-p256-sha256`
//! binding to its key, and `SpaceMac`, a host's `hmac-sha256` over a
//! commit or a record. And the runtime key's request signature, an
//! `hmac-sha256` over a request's target and body digest, whose rules are
//! `beet_core::secrets`'s "Runtime keys".
mod content_digest;
mod http_signature;
mod structured_field;
pub use content_digest::*;
pub use http_signature::*;
pub use structured_field::*;
