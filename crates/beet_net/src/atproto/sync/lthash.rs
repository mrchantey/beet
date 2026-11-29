//! The set hash a space repo's commit digests: LtHash over BLAKE3's XOF.
use beet_core::prelude::*;
use sha2::Digest;

/// A space repo's set hash (proposal 0016, "Commit digest"): a 2048 byte
/// state read as 1024 little endian `u16` lanes, to which an element adds
/// lane by lane modulo 2^16 once BLAKE3 in XOF mode expands it to 2048 bytes,
/// and from which removing it subtracts. The digest is the state's SHA-256.
///
/// A multiset, so the order elements arrive in is irrelevant and adding one
/// twice does not cancel. A repo's element per record is
/// [`element`](Self::element), `{collection}/{rkey}/{cid}`, so a syncer
/// applying an op removes the previous version's element and adds the new
/// one's. The primitives are `blake3`'s and `sha2`'s; this composes them.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// let mut hash = LtHash::default();
/// hash.add("one").add("two").remove("one");
/// let mut two = LtHash::default();
/// two.add("two");
/// hash.digest().xpect_eq(two.digest());
/// ```
#[derive(Clone, PartialEq, Eq)]
pub struct LtHash([u16; Self::LANES]);

impl Default for LtHash {
	fn default() -> Self { Self([0; Self::LANES]) }
}

impl core::fmt::Debug for LtHash {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.debug_tuple("LtHash").field(&hex(&self.digest())).finish()
	}
}

impl LtHash {
	/// The number of `u16` lanes in the state.
	const LANES: usize = 1024;
	/// The state's length in bytes.
	pub const STATE_LEN: usize = Self::LANES * 2;
	/// The digest of the empty set, every empty repo's `data`.
	pub const EMPTY_DIGEST: [u8; 32] = [
		0xe5, 0xa0, 0x0a, 0xa9, 0x99, 0x1a, 0xc8, 0xa5, 0xee, 0x31, 0x09, 0x84,
		0x4d, 0x84, 0xa5, 0x55, 0x83, 0xbd, 0x20, 0x57, 0x2a, 0xd3, 0xff, 0xcd,
		0x42, 0x79, 0x2f, 0x3c, 0x36, 0xb1, 0x83, 0xad,
	];

	/// The element a record contributes, `{collection}/{rkey}/{cid}` with the
	/// cid in its base32 string form.
	pub fn element(collection: &Nsid, rkey: &Rkey, cid: &Cid) -> String {
		format!("{collection}/{rkey}/{cid}")
	}

	/// The state `bytes` holds, as [`to_bytes`](Self::to_bytes) writes it.
	pub fn from_bytes(bytes: &[u8]) -> Result<Self> {
		if bytes.len() != Self::STATE_LEN {
			bevybail!(
				"an LtHash state is {} bytes, given {}",
				Self::STATE_LEN,
				bytes.len()
			);
		}
		let mut lanes = [0u16; Self::LANES];
		for (lane, pair) in lanes.iter_mut().zip(bytes.chunks_exact(2)) {
			*lane = u16::from_le_bytes([pair[0], pair[1]]);
		}
		Self(lanes).xok()
	}

	/// The state as its 2048 little endian bytes.
	pub fn to_bytes(&self) -> Vec<u8> {
		self.0.iter().flat_map(|lane| lane.to_le_bytes()).collect()
	}

	/// Add `element` to the set.
	pub fn add(&mut self, element: &str) -> &mut Self {
		for (state, lane) in self.0.iter_mut().zip(Self::expand(element)) {
			*state = state.wrapping_add(lane);
		}
		self
	}

	/// Remove `element` from the set.
	pub fn remove(&mut self, element: &str) -> &mut Self {
		for (state, lane) in self.0.iter_mut().zip(Self::expand(element)) {
			*state = state.wrapping_sub(lane);
		}
		self
	}

	/// Apply one repo operation: remove the element of what was at the path
	/// (`prev`) and add the element of what is there now (`cid`).
	pub fn apply(
		&mut self,
		collection: &Nsid,
		rkey: &Rkey,
		prev: Option<&Cid>,
		cid: Option<&Cid>,
	) -> &mut Self {
		if let Some(prev) = prev {
			self.remove(&Self::element(collection, rkey, prev));
		}
		if let Some(cid) = cid {
			self.add(&Self::element(collection, rkey, cid));
		}
		self
	}

	/// The SHA-256 of the state, a commit's `data`.
	pub fn digest(&self) -> [u8; 32] {
		sha2::Sha256::digest(self.to_bytes()).into()
	}

	/// `element` expanded to one lane per state lane by BLAKE3's XOF.
	fn expand(element: &str) -> [u16; Self::LANES] {
		let mut bytes = [0u8; Self::STATE_LEN];
		blake3::Hasher::new()
			.update(element.as_bytes())
			.finalize_xof()
			.fill(&mut bytes);
		let mut lanes = [0u16; Self::LANES];
		for (lane, pair) in lanes.iter_mut().zip(bytes.chunks_exact(2)) {
			*lane = u16::from_le_bytes([pair[0], pair[1]]);
		}
		lanes
	}
}

/// `bytes` as lowercase hex, how a digest prints.
pub(crate) fn hex(bytes: &[u8]) -> String {
	bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[cfg(test)]
mod test {
	use super::*;

	/// The reference implementation's fixed vectors (`lthash.test.ts` and
	/// the proposal's empty digest), and the reference records' digest.
	#[beet_core::test]
	fn matches_the_reference() {
		hex(&LtHash::default().digest()).xpect_eq(hex(&LtHash::EMPTY_DIGEST));
		let vectors = super::super::fixtures::vectors();
		hex(&LtHash::default().digest())
			.xpect_eq(vectors["lthash"]["empty"].as_str().unwrap());
		hex(&LtHash::default().add("one").add("two").digest())
			.xpect_eq(vectors["lthash"]["oneTwo"].as_str().unwrap());
		let mut records = LtHash::default();
		for record in vectors["repo"]["records"].as_list().unwrap() {
			records.add(record["element"].as_str().unwrap());
		}
		hex(&records.digest())
			.xpect_eq(vectors["lthash"]["records"].as_str().unwrap());
		hex(&records.to_bytes()[..16]).xpect_eq(
			vectors["lthash"]["recordsStateFirst16"].as_str().unwrap(),
		);
		LtHash::from_bytes(&records.to_bytes())
			.unwrap()
			.xpect_eq(records);
	}

	/// A multiset: removing cancels adding, adding twice does not.
	#[beet_core::test]
	fn is_a_multiset() {
		let mut hash = LtHash::default();
		hash.add("a").remove("a");
		hash.digest().xpect_eq(LtHash::EMPTY_DIGEST);
		let mut twice = LtHash::default();
		twice.add("a").add("a");
		(twice.digest() != LtHash::default().add("a").digest()).xpect_true();
	}
}
