//! Digests, the one way to a hash that leaves the process: a file or cache
//! name, a class, a css variable, a cloud resource name, anything stored,
//! sent, or compared between builds.
//!
//! Such a hash is a specified digest over a canonical byte encoding of the
//! value, ie its string or its serialized bytes. Never [`FixedHasher`] or
//! std's `DefaultHasher` over the value's [`Hash`](core::hash::Hash): `Hash`
//! is no serialization (it writes lengths as `usize`, four bytes on wasm32
//! and eight natively), std leaves its hasher's algorithm free to change
//! between releases, and foldhash, behind [`FixedHasher`], multiplies
//! differently on wasm32. Those are for tables inside one process.
//!
//! - [`stable_u64`]: a short id, the default, and [`stable_id`] the same as
//!   text safe in a key or a path segment.
//! - [`hex`]: the hex of a digest a protocol names, ie md5 for an etag,
//!   SHA-256 for a signature, or a long id ([`hex`]`::<Sha256>`).
//! - [`constant_time_eq`]: comparing a digest against a secret one.
use crate::prelude::*;
pub use digest::Digest;

/// The digest of `bytes` as lowercase hex.
pub fn hex<D: Digest>(bytes: &[u8]) -> String {
	to_hex(D::digest(bytes).as_slice())
}

pub use beet_core_shared::digest_ext::stable_u64;

/// The base32-sortable alphabet, ascending byte order being ascending value,
/// which a [`Tid`](crate::prelude::Tid) is written in.
pub const SORTABLE_BASE32: &[u8; 32] = b"234567abcdefghijklmnopqrstuvwxyz";

/// `value` as the 13 characters of [`SORTABLE_BASE32`], five bits each from
/// the top, so the text sorts as the value does.
pub fn sortable_base32(value: u64) -> SmolStr {
	let mut out = [0u8; 13];
	let mut rest = value;
	for slot in out.iter_mut().rev() {
		*slot = SORTABLE_BASE32[(rest & 31) as usize];
		rest >>= 5;
	}
	// the alphabet is ascii, so every slot is a whole char
	SmolStr::new(core::str::from_utf8(&out).unwrap_or_default())
}

/// [`stable_u64`] of `bytes` as [`sortable_base32`] text, a short id holding
/// no separator, safe in a key or a path segment.
///
/// ```
/// # use beet_core::prelude::*;
/// digest_ext::stable_id(b"").xpect_eq("ibga6cegjsb2o");
/// ```
pub fn stable_id(bytes: &[u8]) -> SmolStr { sortable_base32(stable_u64(bytes)) }

/// The digest of the file at `path` as lowercase hex, read in chunks so a
/// multi-gigabyte file is never held whole.
#[cfg(all(feature = "fs", not(target_arch = "wasm32")))]
pub fn hex_file<D: Digest>(
	path: impl AsRef<std::path::Path>,
) -> FsResult<String> {
	use std::io::Read;
	let path = path.as_ref();
	let mut file =
		std::fs::File::open(path).map_err(|err| FsError::io(path, err))?;
	let mut hasher = D::new();
	let mut buffer = vec![0u8; 1 << 20];
	loop {
		let read = file
			.read(&mut buffer)
			.map_err(|err| FsError::io(path, err))?;
		if read == 0 {
			break;
		}
		hasher.update(&buffer[..read]);
	}
	to_hex(hasher.finalize().as_slice()).xok()
}

/// Bytes as lowercase hex.
pub fn to_hex(bytes: &[u8]) -> String {
	bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The bytes `hex` spells, either case, refusing an odd length or a non-hex
/// digit.
///
/// ```
/// # use beet_core::prelude::*;
/// digest_ext::from_hex("000fFF").unwrap().xpect_eq(vec![0, 15, 255]);
/// digest_ext::from_hex("0g").xpect_err();
/// ```
pub fn from_hex(hex: &str) -> Result<Vec<u8>> {
	if hex.len() % 2 != 0 {
		bevybail!("hex has an odd length, {}", hex.len());
	}
	hex.as_bytes()
		.chunks(2)
		.map(|pair| {
			core::str::from_utf8(pair)
				.ok()
				.and_then(|pair| u8::from_str_radix(pair, 16).ok())
				.ok_or_else(|| bevyhow!("not a hex byte: {:?}", pair))
		})
		.collect()
}

/// Whether `left` and `right` hold the same bytes, taking the same time
/// wherever they differ, so comparing a secret against a guess leaks nothing
/// of where the guess went wrong. Only the lengths are compared early.
///
/// ```
/// # use beet_core::prelude::*;
/// digest_ext::constant_time_eq(b"abc", b"abc").xpect_true();
/// digest_ext::constant_time_eq(b"abc", b"abd").xpect_false();
/// ```
pub fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
	left.len() == right.len()
		&& left
			.iter()
			.zip(right)
			.fold(0u8, |diff, (left, right)| diff | (left ^ right))
			== 0
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	/// Pinned, SHA-256's own test vector, so a wasm and a native run of this
	/// suite prove they agree.
	#[crate::test]
	fn stable_u64_is_target_independent() {
		digest_ext::stable_u64(b"").xpect_eq(0xe3b0c44298fc1c14);
	}

	/// The hex of bytes and of a file holding the same bytes agree, through
	/// md5 as any store's stat spells it.
	#[cfg(all(feature = "fs", not(target_arch = "wasm32")))]
	#[crate::test]
	fn file_and_bytes_agree() {
		let dir = TempDir::new_ws().unwrap();
		let path = dir.join("bytes.bin");
		let bytes = (0..3_000_000u32).map(|n| n as u8).collect::<Vec<_>>();
		fs_ext::write(&path, &bytes).unwrap();
		digest_ext::hex_file::<md5::Md5>(&path)
			.unwrap()
			.xpect_eq(digest_ext::hex::<md5::Md5>(&bytes));
		digest_ext::hex::<md5::Md5>(b"")
			.xpect_eq("d41d8cd98f00b204e9800998ecf8427e");
		digest_ext::to_hex(&[0, 15, 255]).xpect_eq("000fff");
	}
}
