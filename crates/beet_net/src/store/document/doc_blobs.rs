//! [`DocBlobs`]: where what a document spilled is kept.
use crate::prelude::*;
use beet_core::prelude::*;
use bytes::Bytes;

/// The bytes a folder's documents spilled, each named by its cid and read
/// back only as the bytes that cid names.
#[derive(Debug, Clone)]
pub enum DocBlobs {
	/// Nowhere, so a document stays whole in its row, as large as its table
	/// store takes.
	None,
	/// At `blobs/<cid>` in a blob store, where a thread's attachments are
	/// too.
	Store(BlobStore),
	/// Uploaded to the PDS whose records the documents are, which keeps one
	/// for as long as a record names it.
	Pds(Pds),
}

impl DocBlobs {
	/// The folder of a blob store they are kept in.
	pub const FOLDER: FwdPath = fwd_path!("blobs");

	/// Where a blob store keeps the blob `cid`.
	pub fn path(cid: &Cid) -> Result<FwdPath> {
		Self::FOLDER.try_join(cid.as_str())
	}

	/// Keep `spilled`, before the row naming it is written.
	pub async fn insert(&self, spilled: SpilledBlob) -> Result {
		let SpilledBlob { blob, bytes } = spilled;
		match self {
			Self::None => bevybail!(
				"no blob store is declared to keep {} of {} bytes: declare one \
				 beside the tables of what names it",
				blob.cid,
				bytes.len()
			),
			Self::Store(store) => {
				let path = Self::path(&blob.cid)?;
				match store.holds_blob(&path, &blob).await? {
					true => OK,
					false => store.insert(&path, bytes).await,
				}
			}
			Self::Pds(pds) => {
				pds.upload_blob(bytes, blob.mime_type).await?;
				OK
			}
		}
	}

	/// The bytes `blob` names.
	///
	/// ## Errors
	/// A [`BlobMissing`] where they are gone, and an error naming it where
	/// they are another blob's.
	pub async fn get(&self, blob: &BlobRef) -> Result<Bytes> {
		let bytes = match self {
			Self::None => {
				bevybail!("no blob store holds the bytes of {}", blob.cid)
			}
			Self::Store(store) => {
				match store.get(&Self::path(&blob.cid)?).await {
					Err(err) if BlobStore::is_not_found(&err) => {
						return Err(BlobMissing {
							repo: store.describe(),
							cid: blob.cid.clone(),
						}
						.into());
					}
					bytes => bytes?,
				}
			}
			// checked against the cid as it is read
			Self::Pds(pds) => {
				return pds.get_blob(&blob.cid).await?.ok_or_else(|| {
					BlobMissing {
						repo: pds.describe(),
						cid: blob.cid.clone(),
					}
					.into()
				});
			}
		};
		let found = BlobRef::of(&bytes, blob.mime_type.clone()).cid;
		match found == blob.cid {
			true => bytes.xok(),
			false => {
				bevybail!("the blob `{}` was answered as `{found}`", blob.cid)
			}
		}
	}
}
