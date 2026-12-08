//! RFC 9530's `Content-Digest`, how a signature covers a body.
use crate::prelude::*;
use base64::Engine;
use beet_core::prelude::*;
use sha2::Digest;

/// The `Content-Digest` of a body (RFC 9530), `sha-256` alone: a signature
/// covering the header covers the body, the digest standing in for bytes a
/// signature base cannot hold. An empty body digests the empty string, so a
/// request with no body is covered all the same.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// let field = ContentDigest::of(br#"{"hello": "world"}"#);
/// field.xpect_eq("sha-256=:X48E9qOokqqrvdts8nOJRJN3OWDUoyWxBf7kbu9DBPE=:");
/// ContentDigest::verify(&field, br#"{"hello": "world"}"#).unwrap();
/// ContentDigest::verify(&field, b"another body").unwrap_err();
/// ```
pub struct ContentDigest;

impl ContentDigest {
	/// The header carrying the digest.
	pub const HEADER: &'static str = "content-digest";
	/// The one algorithm beet writes and checks.
	pub const ALG: &'static str = "sha-256";

	/// The field value digesting `body`, ie `sha-256=:<base64>:`.
	pub fn of(body: &[u8]) -> String {
		format!(
			"{}=:{}:",
			Self::ALG,
			base64::engine::general_purpose::STANDARD
				.encode(sha2::Sha256::digest(body))
		)
	}

	/// Check the field value `field` digests `body` under `sha-256`, any
	/// other algorithm it also names ignored, refusing a field with no
	/// `sha-256` member.
	pub fn verify(field: &str, body: &[u8]) -> Result {
		let digests = SfDictionary::parse(field)?;
		let Some(SfItem::Bytes(digest)) = digests.item(Self::ALG) else {
			bevybail!(
				"a `{}` names no `{}` digest of the body",
				Self::HEADER,
				Self::ALG
			);
		};
		match digest.as_slice() == sha2::Sha256::digest(body).as_slice() {
			true => OK,
			false => bevybail!(
				"the body is not the one its `{}` digests",
				Self::HEADER
			),
		}
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// RFC 9530 appendix B.1's `sha-256` example, and the empty body.
	#[beet_core::test]
	fn digests_rfc_9530() {
		ContentDigest::of(br#"{"hello": "world"}"#)
			.xpect_eq("sha-256=:X48E9qOokqqrvdts8nOJRJN3OWDUoyWxBf7kbu9DBPE=:");
		let empty = ContentDigest::of(b"");
		empty
			.clone()
			.xpect_eq("sha-256=:47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU=:");
		ContentDigest::verify(&empty, b"").unwrap();
	}

	/// Another algorithm beside `sha-256` is ignored, and a field without
	/// one is refused.
	#[beet_core::test]
	fn verifies_sha_256_alone() {
		let body = br#"{"hello": "world"}"#;
		ContentDigest::verify(
			"sha-512=:AAAA:, sha-256=:X48E9qOokqqrvdts8nOJRJN3OWDUoyWxBf7kbu9DBPE=:",
			body,
		)
		.unwrap();
		ContentDigest::verify("sha-512=:AAAA:", body)
			.unwrap_err()
			.to_string()
			.xpect_contains("sha-256");
		ContentDigest::verify("not a digest", body).unwrap_err();
	}
}
