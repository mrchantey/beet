//! [`DocBlobs`]: where the blobs documents name are kept.
use crate::prelude::*;
use beet_core::prelude::*;
use bytes::Bytes;

/// The blobs a folder's documents name, a component that spilled among them,
/// each named by its cid and read back only as the bytes that cid names.
#[derive(Debug, Clone)]
pub enum DocBlobs {
	/// Nowhere, so a document stays whole in its row, as large as its table
	/// store takes.
	None,
	/// In a blob store, those of each partition of the documents' tables in
	/// a folder of their own ([`PartitionId::folder_name`]), at their cid:
	/// `<partition>/<cid>`, and `+/<cid>` for the tables' own.
	Store(BlobStore),
	/// Uploaded to the PDS whose records the documents are, which keeps one
	/// for as long as a record names it.
	Pds(Pds),
}

impl DocBlobs {
	/// The folder of a blob store holding other things too that they are
	/// kept in.
	const FOLDER: FwdPath = fwd_path!("blobs");

	/// In `store` beside whatever else it holds: its folder `blobs`.
	pub fn beside(store: &BlobStore) -> Self {
		Self::Store(store.with_subfolder(Self::FOLDER))
	}

	/// In `store`, which the documents of other folders may name too, for
	/// those of `folder`: the folder of that path within `blobs`, no other's
	/// on any filesystem ([`percent_ext::encode_name`]).
	pub fn beside_folder(store: &BlobStore, folder: &FwdPath) -> Result<Self> {
		folder
			.segments()
			.iter()
			.map(|segment| percent_ext::encode_name(segment, ""))
			.collect::<Vec<_>>()
			.join("/")
			.xmap(FwdPath::new)?
			.xmap(|folder| store.with_subfolder(Self::FOLDER.join(&folder)))
			.xmap(Self::Store)
			.xok()
	}

	/// The blobs of the partition `id` in `store`, each at its cid.
	pub(super) fn of_partition(
		store: &BlobStore,
		id: Option<&PartitionId>,
	) -> Result<BlobStore> {
		store
			.with_subfolder(FwdPath::from(PartitionId::folder_name(id)?))
			.xok()
	}

	/// Keep `blob`, which a row of the partition `id` is to name, before that
	/// row is written.
	pub(super) async fn insert(
		&self,
		id: Option<&PartitionId>,
		blob: DocumentBlob,
	) -> Result {
		let DocumentBlob { blob, bytes } = blob;
		match self {
			Self::None => Self::refuse(&blob),
			Self::Store(store) => {
				let store = Self::of_partition(store, id)?;
				let path = FwdPath::from(&blob.cid);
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

	/// Refuse a document naming `blob`, which nothing here keeps.
	pub(super) fn refuse(blob: &BlobRef) -> Result {
		bevybail!(
			"no blob store is declared to keep {} of {} bytes: declare one \
			 beside the tables of what names it",
			blob.cid,
			blob.size
		)
	}

	/// The bytes `blob` names, for a row of the partition `id`.
	///
	/// ## Errors
	/// A [`BlobMissing`] where they are gone, and an error naming it where
	/// they are another blob's.
	pub async fn get(
		&self,
		id: Option<&PartitionId>,
		blob: &BlobRef,
	) -> Result<Bytes> {
		let bytes = match self {
			Self::None => {
				bevybail!("no blob store holds the bytes of {}", blob.cid)
			}
			Self::Store(store) => {
				let store = Self::of_partition(store, id)?;
				match store.get(&FwdPath::from(&blob.cid)).await {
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
