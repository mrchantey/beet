//! [`DocProvider`]: what backs a folder of documents.
use crate::prelude::*;
use beet_core::prelude::*;
use bytes::Bytes;
use core::ops::Bound;

/// What backs the documents of a [`DocStore`], or of one folder of it: each
/// kept whole at its path, from the provider's own root. The document twin of
/// a [`TableProvider`], and usually one with paths for keys
/// ([`TableDocStore`]).
///
/// A write names the version it replaces by its [`Precondition`], a failed
/// one a [`TableError::Conflict`], and the version a document is at is a cid
/// of everything it holds.
pub trait DocProvider: StoreBackend {
	/// Whether this backs `capability`: [`Capability::AtomicApply`] for a
	/// batch, [`Capability::Indexes`] for a find.
	fn supports_documents(&self, capability: Capability) -> bool;

	/// How its folders are divided among partitions, `None` for one that has
	/// none to divide them among.
	fn doc_partition(&self) -> Option<DocPartition> { None }

	/// The document at `path`, `None` where there is none. A component that
	/// spilled is left named by its blob.
	fn get_document(
		&self,
		path: &FwdPath,
	) -> SendBoxedFuture<Result<Option<StoredDocument>>>;

	/// One page of the documents beneath a folder, reading no blob.
	fn list_documents(
		&self,
		scan: DocScan,
	) -> SendBoxedFuture<Result<TablePage<StoredDocument>>>;

	/// Whether this has yet to be given the documents its folder is authored
	/// with ([`DocSeed`]). Never, for one whose documents are the files their
	/// author keeps.
	fn wants_seed(&self) -> SendBoxedFuture<Result<bool>> {
		Box::pin(async { false.xok() })
	}

	/// Note that it was given them, so what is removed since stays removed.
	fn set_seeded(&self, _mark: SeededMark) -> SendBoxedFuture<Result> {
		Box::pin(async { OK })
	}

	/// Components a listing leaves out though the document may hold them,
	/// so whoever wants one of a listed document reads it whole. None, for
	/// one listing each document as it is.
	fn unlisted(&self) -> Vec<DefId> { default() }

	/// One page of the documents beneath a folder in the order of an index.
	/// Refused by one keeping none ([`Capability::Indexes`]).
	fn find_documents(
		&self,
		find: DocFind,
	) -> SendBoxedFuture<Result<TablePage<StoredDocument>>> {
		let _ = find;
		let refusal = TableError::unsupported(self, Capability::Indexes);
		Box::pin(async move { Err(refusal.into()) })
	}

	/// Apply every write or none, answering the version each leaves, `None`
	/// for a removal. More than one is refused where a batch cannot be atomic
	/// ([`Capability::AtomicApply`]).
	fn apply_documents(
		&self,
		writes: Vec<DocWrite>,
	) -> SendBoxedFuture<Result<Vec<Option<Cid>>>>;

	/// The bytes of a blob the document at `path` names.
	fn get_document_blob(
		&self,
		path: &FwdPath,
		blob: &BlobRef,
	) -> SendBoxedFuture<Result<Bytes>>;
}

/// A document as its provider answers it.
#[derive(Debug, Clone, PartialEq)]
pub struct StoredDocument {
	/// Its path from the provider's root.
	pub path: FwdPath,
	/// The version it is at.
	pub cid: Cid,
	/// What it holds.
	pub record: DocumentRecord,
}

/// One write of a [`DocStore::apply`] batch.
#[derive(Debug, Clone, PartialEq)]
pub enum DocWrite {
	/// Make the document at a path hold exactly this.
	Set {
		/// Where.
		path: FwdPath,
		/// What it holds.
		record: DocumentRecord,
		/// What must be there now.
		precondition: Precondition,
		/// The files its components name whose bytes may not be kept yet,
		/// each kept before the document is.
		blobs: Vec<DocumentBlob>,
	},
	/// Remove the document at a path.
	Remove {
		/// Where.
		path: FwdPath,
		/// What must be there now.
		precondition: Precondition,
	},
}

impl DocWrite {
	/// Write `record` at `path` when `precondition` holds.
	pub fn set(
		path: FwdPath,
		record: DocumentRecord,
		precondition: Precondition,
	) -> Self {
		Self::Set {
			path,
			record,
			precondition,
			blobs: Vec::new(),
		}
	}

	/// This write with the bytes of files its document names, kept before
	/// the document is and for as long as one beside it names them. A file
	/// named by the document written over needs no bytes given again, and any
	/// other does, since what no document names is removed in time.
	pub fn with_blobs(
		mut self,
		given: impl IntoIterator<Item = DocumentBlob>,
	) -> Self {
		if let Self::Set { blobs, .. } = &mut self {
			blobs.extend(given);
		}
		self
	}

	/// Remove the document at `path` when `precondition` holds.
	pub fn remove(path: FwdPath, precondition: Precondition) -> Self {
		Self::Remove { path, precondition }
	}

	/// The document written.
	pub fn path(&self) -> &FwdPath {
		match self {
			Self::Set { path, .. } | Self::Remove { path, .. } => path,
		}
	}

	/// This write at another path.
	pub(crate) fn at(mut self, at: FwdPath) -> Self {
		let (Self::Set { path, .. } | Self::Remove { path, .. }) = &mut self;
		*path = at;
		self
	}

	/// What this does.
	pub fn verb(&self) -> DocVerb {
		match self {
			Self::Set { .. } => DocVerb::Write,
			Self::Remove { .. } => DocVerb::Remove,
		}
	}
}

/// The documents beneath a folder, however deep, a page at a time, but for a
/// folder above partitions, whose are each one's index alone
/// ([`DocPartition::Child`]). They come
/// a folder's together and by name within it, so documents named by a [`Tid`]
/// come in the order they were made.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// // the newest fifty posts
/// let scan = DocScan::beneath(fwd_path!("threads/chat/posts"))
/// 	.reverse()
/// 	.limit(50);
/// ```
#[derive(Debug, Clone, PartialEq)]
pub struct DocScan {
	/// The folder, the store's root when empty.
	pub folder: FwdPath,
	/// The first document, whichever the direction.
	pub start: Bound<FwdPath>,
	/// The last document, whichever the direction.
	pub end: Bound<FwdPath>,
	/// The most documents a page answers, a backing free to answer fewer with
	/// a cursor.
	pub limit: Option<usize>,
	/// The last first.
	pub reverse: bool,
	/// Where the previous page stopped, see [`TablePage::cursor`].
	pub cursor: Option<ScanCursor>,
}

impl DocScan {
	/// Every document beneath `folder`.
	pub fn beneath(folder: FwdPath) -> Self {
		Self {
			folder,
			start: Bound::Unbounded,
			end: Bound::Unbounded,
			limit: None,
			reverse: false,
			cursor: None,
		}
	}
	/// Those after the document at `path`.
	pub fn after(mut self, path: FwdPath) -> Self {
		self.start = Bound::Excluded(path);
		self
	}
	/// The document at `path` and those after it.
	pub fn from(mut self, path: FwdPath) -> Self {
		self.start = Bound::Included(path);
		self
	}
	/// Those before the document at `path`.
	pub fn before(mut self, path: FwdPath) -> Self {
		self.end = Bound::Excluded(path);
		self
	}
	/// The document at `path` and those before it.
	pub fn through(mut self, path: FwdPath) -> Self {
		self.end = Bound::Included(path);
		self
	}
	/// At most `limit` a page.
	pub fn limit(mut self, limit: usize) -> Self {
		self.limit = Some(limit);
		self
	}
	/// The last first.
	pub fn reverse(mut self) -> Self {
		self.reverse = true;
		self
	}
	/// Continue after a previous page.
	pub fn with_cursor(mut self, cursor: Option<ScanCursor>) -> Self {
		self.cursor = cursor;
		self
	}

	/// The page of this scan of `documents`, every one beneath its folder by
	/// its path, for a backing that reads a folder whole.
	pub(crate) fn page<T>(
		&self,
		documents: impl IntoIterator<Item = (FwdPath, T)>,
	) -> Result<TablePage<(FwdPath, T)>> {
		let scan = self.keys()?.after_key_cursor();
		let mut documents = documents
			.into_iter()
			.map(|(path, document)| (DocKey::order(&path), path, document))
			.filter(|(key, ..)| scan.contains(key))
			.collect::<Vec<_>>();
		documents.sort_by(|(left, ..), (right, ..)| left.cmp(right));
		TablePage::from_sorted(documents, &scan, |(key, ..)| key)
			.try_map(|(_, path, document)| (path, document).xok())
	}

	/// This scan with every path it names mapped.
	pub(crate) fn try_map_paths(
		self,
		func: impl Fn(FwdPath) -> Result<FwdPath>,
	) -> Result<Self> {
		let bound = |bound: Bound<FwdPath>| -> Result<Bound<FwdPath>> {
			match bound {
				Bound::Included(path) => Bound::Included(func(path)?),
				Bound::Excluded(path) => Bound::Excluded(func(path)?),
				Bound::Unbounded => Bound::Unbounded,
			}
			.xok()
		};
		Self {
			folder: func(self.folder)?,
			start: bound(self.start)?,
			end: bound(self.end)?,
			..self
		}
		.xok()
	}

	/// The scan of a table keyed by [`DocKey`] this is.
	pub(crate) fn keys(&self) -> Result<Scan> {
		let key = |bound: &Bound<FwdPath>| -> Result<Bound<TableKey>> {
			match bound {
				Bound::Included(path) => Bound::Included(DocKey::of(path)?),
				Bound::Excluded(path) => Bound::Excluded(DocKey::of(path)?),
				Bound::Unbounded => Bound::Unbounded,
			}
			.xok()
		};
		let beneath = DocKey::beneath(&self.folder);
		let value = |bound: &Bound<TableKey>| match bound {
			Bound::Included(key) | Bound::Excluded(key) => Some(key.clone()),
			Bound::Unbounded => None,
		};
		// the folder's own bounds, where the scan's own reach past them
		let mut start = key(&self.start)?;
		let mut end = key(&self.end)?;
		if let Some((first, past)) = beneath {
			if value(&start).is_none_or(|start| start < first) {
				start = Bound::Included(first);
			}
			if value(&end).is_none_or(|end| end > past) {
				end = Bound::Excluded(past);
			}
		}
		Scan {
			start,
			end,
			limit: self.limit,
			reverse: self.reverse,
			cursor: self.cursor.clone(),
		}
		.xok()
	}
}

/// The documents beneath a folder an index holds, in its order.
#[derive(Debug, Clone, PartialEq)]
pub struct DocFind {
	/// The folder, the store's root when empty.
	pub folder: FwdPath,
	/// The index, by the name its declaration gives it.
	pub index: SmolStr,
	/// Which entries of it. A page may hold fewer than its limit and a cursor
	/// still, an index knowing nothing of folders.
	pub scan: IndexScan,
}

impl DocFind {
	/// Every document beneath `folder` in the order of `index`.
	pub fn new(folder: FwdPath, index: impl Into<SmolStr>) -> Self {
		Self {
			folder,
			index: index.into(),
			scan: default(),
		}
	}
	/// Only the entries `scan` holds.
	pub fn with_scan(mut self, scan: IndexScan) -> Self {
		self.scan = scan;
		self
	}
}
