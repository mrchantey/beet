//! A P-256 public key as atproto names one: a multikey, and the `did:key`
//! wrapping it.
use crate::prelude::*;
use beet_core::prelude::*;
use p256::PublicKey;
use p256::elliptic_curve::sec1::ToSec1Point;

/// A P-256 public key in atproto's multikey encoding: `z` (base58btc), then
/// the `p256-pub` multicodec (`0x1200`, the varint `80 24`), then the
/// compressed point. Written `did:key:z…` where a did is expected (a
/// credential's bound key, a MAC's key share) and bare as a did document's
/// `publicKeyMultibase` (an author's `#atproto_kem` key).
///
/// The spaces protocol binds every key it names to P-256, so a key of any
/// other curve is refused rather than carried.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// let key = DidKey::parse("did:key:zDnaepxWioy4TQi6a94tSHKU4aqQkz6rksDiBfnuiGbwf4i5N").unwrap();
/// key.to_string().xpect_eq("did:key:zDnaepxWioy4TQi6a94tSHKU4aqQkz6rksDiBfnuiGbwf4i5N");
/// DidKey::from_multibase(&key.multibase()).unwrap().xpect_eq(key);
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DidKey(PublicKey);

impl DidKey {
	/// The scheme of a key written as a did.
	pub const PREFIX: &'static str = "did:key:";
	/// The `p256-pub` multicodec as its varint.
	const P256_PUB: [u8; 2] = [0x80, 0x24];
	/// The base58btc alphabet, Bitcoin's.
	const BASE58: &'static [u8; 58] =
		b"123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";

	/// The key `public` is.
	pub fn new(public: PublicKey) -> Self { Self(public) }

	/// The public half of `key`.
	pub fn of(key: &Es256Key) -> Self { Self(key.public_key()) }

	/// Parse `did:key:z…`, refusing any key but P-256.
	pub fn parse(text: &str) -> Result<Self> {
		let Some(multibase) = text.strip_prefix(Self::PREFIX) else {
			bevybail!("`{text}` is not a did:key");
		};
		Self::from_multibase(multibase)
	}

	/// Parse a bare multikey, `z…`, refusing any key but P-256.
	pub fn from_multibase(multibase: &str) -> Result<Self> {
		let Some(encoded) = multibase.strip_prefix('z') else {
			bevybail!("a multikey is base58btc, prefixed `z`: `{multibase}`");
		};
		let bytes = Self::base58_decode(encoded)?;
		let Some(point) = bytes.strip_prefix(&Self::P256_PUB) else {
			bevybail!(
				"`{multibase}` is not a P-256 key, the only kind a space binds"
			);
		};
		PublicKey::from_sec1_bytes(point)
			.map_err(|_| bevyhow!("`{multibase}` is not a point on P-256"))?
			.xmap(Self)
			.xok()
	}

	/// The bare multikey, `z…`.
	pub fn multibase(&self) -> String {
		let mut bytes = Self::P256_PUB.to_vec();
		bytes.extend_from_slice(self.0.to_sec1_point(true).as_bytes());
		format!("z{}", Self::base58_encode(&bytes))
	}

	/// The key itself.
	pub fn public_key(&self) -> &PublicKey { &self.0 }

	/// The uncompressed point, `04 || x || y`, how HPKE encodes a key.
	pub fn uncompressed(&self) -> Vec<u8> {
		self.0.to_sec1_point(false).as_bytes().to_vec()
	}

	pub(crate) fn base58_encode(bytes: &[u8]) -> String {
		let zeros = bytes.iter().take_while(|byte| **byte == 0).count();
		// base 58 digits, least significant first
		let mut digits: Vec<u8> = Vec::new();
		for byte in bytes {
			let mut carry = *byte as u32;
			for digit in digits.iter_mut() {
				carry += (*digit as u32) << 8;
				*digit = (carry % 58) as u8;
				carry /= 58;
			}
			while carry > 0 {
				digits.push((carry % 58) as u8);
				carry /= 58;
			}
		}
		core::iter::repeat_n('1', zeros)
			.chain(
				digits
					.iter()
					.rev()
					.map(|digit| Self::BASE58[*digit as usize] as char),
			)
			.collect()
	}

	pub(crate) fn base58_decode(text: &str) -> Result<Vec<u8>> {
		let zeros = text.bytes().take_while(|byte| *byte == b'1').count();
		// base 256 bytes, least significant first
		let mut bytes: Vec<u8> = Vec::new();
		for char in text.bytes() {
			let Some(value) =
				Self::BASE58.iter().position(|digit| *digit == char)
			else {
				bevybail!("`{}` is not base58btc", char as char);
			};
			let mut carry = value as u32;
			for byte in bytes.iter_mut() {
				carry += (*byte as u32) * 58;
				*byte = (carry & 0xff) as u8;
				carry >>= 8;
			}
			while carry > 0 {
				bytes.push((carry & 0xff) as u8);
				carry >>= 8;
			}
		}
		core::iter::repeat_n(0, zeros)
			.chain(bytes.into_iter().rev())
			.collect::<Vec<_>>()
			.xok()
	}
}

impl core::fmt::Display for DidKey {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		write!(f, "{}{}", Self::PREFIX, self.multibase())
	}
}

#[cfg(test)]
mod test {
	use super::super::fixtures;
	use super::*;

	/// Each reference key's secret derives the `did:key` the reference
	/// wrote for it.
	#[beet_core::test]
	fn derives_the_reference_keys() {
		let vectors = fixtures::vectors();
		for name in ["authorKem", "ephemeral", "syncer", "authority"] {
			let key = &vectors["keys"][name];
			let secret = p256::SecretKey::from_slice(&fixtures::unhex(
				key["sk"].as_str().unwrap(),
			))
			.unwrap();
			DidKey::new(secret.public_key())
				.to_string()
				.xpect_eq(key["didKey"].as_str().unwrap());
			DidKey::parse(key["didKey"].as_str().unwrap())
				.unwrap()
				.xpect_eq(DidKey::new(secret.public_key()));
		}
	}

	#[beet_core::test]
	fn refuses_another_curve() {
		// a secp256k1 did:key, the `#atproto` key most accounts sign with
		DidKey::parse(
			"did:key:zQ3shokFTS3brHcDQrn82RUDfCZESWL1ZdCEJwekUDPQiYBme",
		)
		.unwrap_err()
		.to_string()
		.xpect_contains("P-256");
		DidKey::parse("did:plc:aaaaaaaaaaaaaaaaaaaaaaaa").unwrap_err();
	}
}
