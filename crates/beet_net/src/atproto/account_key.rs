//! [`AccountKey`]: an account's `#atproto` key, which signs its repo and its
//! service auth tokens.
use crate::prelude::*;
use beet_core::prelude::*;
use p256::ecdsa::signature::Verifier;

/// The public half of an account's `#atproto` signing key, of either curve
/// atproto signs with: secp256k1 (`ES256K`, most accounts) or P-256
/// (`ES256`). Read from a did document's `publicKeyMultibase` or a
/// `did:key`, a multikey naming its curve by multicodec, and verifying a
/// signature as atproto does, the 64 byte `r || s` with a low S alone.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// let key = AccountKey::parse(
/// 	"did:key:zQ3shokFTS3brHcDQrn82RUDfCZESWL1ZdCEJwekUDPQiYBme",
/// )
/// .unwrap();
/// key.alg().xpect_eq("ES256K");
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AccountKey {
	/// secp256k1, signed `ES256K`.
	K256(k256::PublicKey),
	/// P-256, signed `ES256`.
	P256(p256::PublicKey),
}

impl AccountKey {
	/// The `secp256k1-pub` multicodec as its varint.
	const K256_PUB: [u8; 2] = [0xe7, 0x01];
	/// The `p256-pub` multicodec as its varint.
	const P256_PUB: [u8; 2] = [0x80, 0x24];

	/// Parse `did:key:z…`.
	pub fn parse(text: &str) -> Result<Self> {
		let Some(multibase) = text.strip_prefix(DidKey::PREFIX) else {
			bevybail!("`{text}` is not a did:key");
		};
		Self::from_multibase(multibase)
	}

	/// Parse a bare multikey, `z…`, of secp256k1 or P-256.
	pub fn from_multibase(multibase: &str) -> Result<Self> {
		let Some(encoded) = multibase.strip_prefix('z') else {
			bevybail!("a multikey is base58btc, prefixed `z`: `{multibase}`");
		};
		let bytes = DidKey::base58_decode(encoded)?;
		if let Some(point) = bytes.strip_prefix(&Self::K256_PUB) {
			return k256::PublicKey::from_sec1_bytes(point)
				.map_err(|_| {
					bevyhow!("`{multibase}` is not a point on secp256k1")
				})?
				.xmap(Self::K256)
				.xok();
		}
		if let Some(point) = bytes.strip_prefix(&Self::P256_PUB) {
			return p256::PublicKey::from_sec1_bytes(point)
				.map_err(|_| bevyhow!("`{multibase}` is not a point on P-256"))?
				.xmap(Self::P256)
				.xok();
		}
		bevybail!(
			"`{multibase}` is no key atproto signs with, secp256k1 or P-256"
		)
	}

	/// The JWS algorithm this key signs under.
	pub fn alg(&self) -> &'static str {
		match self {
			Self::K256(_) => "ES256K",
			Self::P256(_) => Es256Key::ALG,
		}
	}

	/// Verify the 64 byte `r || s` `signature` of `message`, refusing a high
	/// S, which atproto never accepts.
	pub fn verify(&self, message: &[u8], signature: &[u8]) -> Result {
		let refused =
			|| bevyhow!("the {} signature does not verify", self.alg());
		match self {
			Self::K256(key) => {
				let signature = k256::ecdsa::Signature::from_slice(signature)
					.map_err(|_| {
					bevyhow!("an ES256K signature is 64 bytes")
				})?;
				if signature.normalize_s() != signature {
					bevybail!("an ES256K signature carries a low S alone");
				}
				k256::ecdsa::VerifyingKey::from(key)
					.verify(message, &signature)
					.map_err(|_| refused())
			}
			Self::P256(key) => {
				let signature = p256::ecdsa::Signature::from_slice(signature)
					.map_err(|_| {
					bevyhow!("an ES256 signature is 64 bytes")
				})?;
				if signature.normalize_s() != signature {
					bevybail!("an ES256 signature carries a low S alone");
				}
				p256::ecdsa::VerifyingKey::from(key)
					.verify(message, &signature)
					.map_err(|_| refused())
			}
		}
	}
}

#[cfg(test)]
mod test {
	use super::*;
	use k256::ecdsa::signature::Signer;
	use k256::elliptic_curve::sec1::ToSec1Point;

	/// A secp256k1 key's multikey.
	fn multibase(key: &k256::PublicKey) -> String {
		let mut bytes = AccountKey::K256_PUB.to_vec();
		bytes.extend_from_slice(key.to_sec1_point(true).as_bytes());
		format!("z{}", DidKey::base58_encode(&bytes))
	}

	/// Each curve's key reads from its multikey and verifies what its
	/// secret signed, a tampered message refused.
	#[beet_core::test]
	fn verifies_either_curve() {
		let secret = k256::ecdsa::SigningKey::from_slice(&[7; 32]).unwrap();
		let key = AccountKey::from_multibase(&multibase(
			&secret.verifying_key().into(),
		))
		.unwrap();
		let signature: k256::ecdsa::Signature = secret.sign(b"beets");
		key.verify(b"beets", &signature.to_bytes()).unwrap();
		key.verify(b"radishes", &signature.to_bytes())
			.unwrap_err()
			.to_string()
			.xpect_contains("ES256K");

		let es256 = Es256Key::generate().unwrap();
		let key = AccountKey::from_multibase(&DidKey::of(&es256).multibase())
			.unwrap();
		key.alg().xpect_eq("ES256");
		key.verify(b"beets", &es256.sign(b"beets")).unwrap();
	}

	/// A high S, the twin of a valid signature, is refused.
	#[beet_core::test]
	fn refuses_a_high_s() {
		let secret = k256::ecdsa::SigningKey::from_slice(&[7; 32]).unwrap();
		let key = AccountKey::K256(secret.verifying_key().into());
		let signature: k256::ecdsa::Signature = secret.sign(b"beets");
		let (r, s) = signature.split_scalars();
		let high = k256::ecdsa::Signature::from_scalars(r, -*s).unwrap();
		key.verify(b"beets", &high.to_bytes())
			.unwrap_err()
			.to_string()
			.xpect_contains("low S");
	}
}
