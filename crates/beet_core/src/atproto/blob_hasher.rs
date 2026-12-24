use crate::prelude::*;
use sha2::Digest;
use sha2::Sha256;

/// The identity of a blob computed as its bytes pass, a chunk at a time, so a
/// file of any size is named without being held: its [`Cid`], its size and
/// the first bytes its stored type is sniffed from. The one implementation
/// under [`BlobRef::of`], so a file read in parts has the name it has whole.
///
/// ```
/// # use beet_core::prelude::*;
/// let mut hasher = BlobHasher::default();
/// hasher.update(b"hello ");
/// hasher.update(b"world");
/// hasher.size().xpect_eq(11);
/// hasher.cid().xpect_eq(Cid::raw(b"hello world"));
/// hasher
/// 	.blob_ref(MediaType::Text)
/// 	.xpect_eq(BlobRef::of(b"hello world", MediaType::Text));
/// ```
#[derive(Debug, Default, Clone)]
pub struct BlobHasher {
	digest: Sha256,
	/// The first bytes fed, up to [`BlobRef::SNIFFED`].
	head: Vec<u8>,
	size: u64,
}

impl BlobHasher {
	/// Feed the next `bytes` of the blob.
	pub fn update(&mut self, bytes: &[u8]) {
		let missing = BlobRef::SNIFFED - self.head.len();
		self.head
			.extend_from_slice(&bytes[..missing.min(bytes.len())]);
		self.digest.update(bytes);
		self.size += bytes.len() as u64;
	}

	/// This hasher fed the next `bytes`.
	pub fn with(mut self, bytes: &[u8]) -> Self {
		self.update(bytes);
		self
	}

	/// How many bytes were fed.
	pub fn size(&self) -> u64 { self.size }

	/// The cid of the bytes fed so far, as a blob ([`Cid::RAW`]).
	pub fn cid(&self) -> Cid { Cid::from_hasher(Cid::RAW, self.digest.clone()) }

	/// The reference `uploadBlob` would answer for the bytes fed so far
	/// uploaded as `mime_type`, see [`BlobRef::of`].
	pub fn blob_ref(&self, mime_type: MediaType) -> BlobRef {
		BlobRef {
			cid: self.cid(),
			mime_type: BlobRef::stored_type(&self.head, mime_type),
			size: self.size,
		}
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	/// However a blob is cut, its reference is the one its whole bytes have,
	/// the sniffed type included where the cut falls inside its signature.
	#[crate::test]
	fn any_cut_names_the_whole() {
		let elf = b"\x7FELF\x02\x01 and the rest of an executable";
		let whole = BlobRef::of(elf, MediaType::Bytes);
		whole
			.mime_type
			.clone()
			.xpect_eq(MediaType::Other("application/x-elf".into()));
		for cut in [1, 3, 4, 5, elf.len()] {
			elf.chunks(cut)
				.fold(BlobHasher::default(), BlobHasher::with)
				.blob_ref(MediaType::Bytes)
				.xpect_eq(whole.clone());
		}
		BlobHasher::default()
			.blob_ref(MediaType::Text)
			.xpect_eq(BlobRef::of(b"", MediaType::Text));
	}
}
