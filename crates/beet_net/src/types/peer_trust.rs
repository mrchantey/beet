//! [`PeerTrust`], which certificates a client accepts, and the
//! [`PublicKeyPin`] a LAN peer is trusted by.
use beet_core::prelude::*;

/// Which certificates a client accepts from the peer it connects to, riding
/// the [`Request`](super::Request) as [`Redirects`](super::Redirects) does,
/// and a socket's connect, ie `Socket::connect_with_trust`.
///
/// [`Self::PublicRoots`] is what the web runs on and the default. A peer on
/// the LAN, ie a TV or another runtime serving its own dev cert, holds a
/// self-signed certificate no root vouches for, so a client pins its public
/// key instead, the trust model the esp body keeps for its host: the key is
/// the identity, whatever names, issuer or expiry the certificate states.
///
/// ```no_run
/// # use beet_net::prelude::*;
/// # async fn demo() -> beet_core::prelude::Result {
/// let pin = PublicKeyPin::parse("sha256//47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU=")?;
/// let response = Request::get("https://192.168.1.20:1516/")
/// 	.with_trust(PeerTrust::PinnedKey(pin))
/// 	.send()
/// 	.await?;
/// # let _ = response;
/// # Ok(())
/// # }
/// ```
///
/// A browser trusts only its own roots, so a pinned request runs on a native
/// client alone, over `rustls-tls`.
#[derive(Debug, Default, Clone, PartialEq, Eq, Hash, Reflect)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum PeerTrust {
	/// A certificate chaining to a public root, for the name the url holds.
	#[default]
	PublicRoots,
	/// A certificate carrying this public key, the peer proving it holds the
	/// private half.
	PinnedKey(PublicKeyPin),
}

/// The SHA-256 of a certificate's SubjectPublicKeyInfo, written as curl's
/// `--pinnedpubkey` takes it, `sha256//<base64>`, so a pin checks by hand:
///
/// ```sh
/// curl --insecure --pinnedpubkey 'sha256//<base64>' https://<peer>
/// ```
///
/// Pinning the key rather than the certificate survives a peer re-issuing
/// its certificate for new names. A key is learned on first contact
/// ([`PublicKeyPin::probe`] on a native `rustls-tls` build) and kept with the
/// peer's other details.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Reflect, StringPrimitive)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(try_from = "SmolStr", into = "SmolStr"))]
pub struct PublicKeyPin(SmolStr);

impl PublicKeyPin {
	/// The prefix naming the digest.
	pub const PREFIX: &'static str = "sha256//";

	/// Parse `sha256//<base64>`, the base64 standard and padded, of 32 bytes.
	pub fn parse(text: &str) -> Result<Self> {
		let Some(digest) = text.strip_prefix(Self::PREFIX) else {
			bevybail!("a public key pin starts `{}`: `{text}`", Self::PREFIX);
		};
		// 32 bytes are 43 base64 characters and one `=` of padding
		let well_formed = digest.len() == 44
			&& digest.ends_with('=')
			&& digest[..43].bytes().all(|byte| {
				byte.is_ascii_alphanumeric() || byte == b'+' || byte == b'/'
			});
		if !well_formed {
			bevybail!(
				"a public key pin is a padded base64 sha256 digest, 44 characters: `{text}`"
			);
		}
		Self(text.into()).xok()
	}

	/// The base64 digest, without its prefix.
	pub fn digest_base64(&self) -> &str { &self.0[Self::PREFIX.len()..] }

	/// The pin of a DER SubjectPublicKeyInfo, its outer `SEQUENCE` included.
	#[cfg(feature = "key_pin")]
	pub fn of_spki(spki_der: &[u8]) -> Self {
		use base64::Engine;
		use sha2::Digest;
		let mut text = String::from(Self::PREFIX);
		base64::engine::general_purpose::STANDARD
			.encode_string(sha2::Sha256::digest(spki_der), &mut text);
		Self(text.into())
	}
}

#[cfg(test)]
mod test {
	use super::*;

	#[beet_core::test]
	fn parses() {
		PublicKeyPin::parse(
			"sha256//47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU=",
		)
		.unwrap()
		.digest_base64()
		.xpect_eq("47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU=");
	}

	#[beet_core::test]
	fn refuses_malformed() {
		// no prefix
		PublicKeyPin::parse("47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU=")
			.xpect_err();
		// sha1's length
		PublicKeyPin::parse("sha256//2jmj7l5rSw0yVb/vlWAYkK/YBwk=").xpect_err();
		// urlsafe alphabet
		PublicKeyPin::parse(
			"sha256//47DEQpj8HBSa-_TImW-5JCeuQeRkm5NMpJWZG3hSuFU=",
		)
		.xpect_err();
	}

	/// The digest of the empty input, as `openssl dgst -sha256 -binary | base64`
	/// writes it.
	#[cfg(feature = "key_pin")]
	#[beet_core::test]
	fn pins_spki() {
		PublicKeyPin::of_spki(&[])
			.to_string()
			.xpect_eq("sha256//47DEQpj8HBSa+/TImW+5JCeuQeRkm5NMpJWZG3hSuFU=");
	}
}
