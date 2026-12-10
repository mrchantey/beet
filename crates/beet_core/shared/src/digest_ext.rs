//! The stable digest, here so the def id rule computes the same name in a
//! procedural macro as at runtime; `beet_core`'s `digest_ext` is its home.
use sha2::Digest;

/// A stable short id of `bytes`: the leading eight bytes of their SHA-256,
/// big endian, the same on every target, toolchain and run. Format it padded,
/// `format!("{:016x}", ..)`, so its hex keeps its leading zeros.
pub fn stable_u64(bytes: &[u8]) -> u64 {
	let digest = sha2::Sha256::digest(bytes);
	let mut prefix = [0u8; 8];
	prefix.copy_from_slice(&digest.as_slice()[..8]);
	u64::from_be_bytes(prefix)
}
