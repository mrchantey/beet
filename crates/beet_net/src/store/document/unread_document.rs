//! Why one document of a folder does not read: see [`UnreadDocument`].
use crate::prelude::*;
use beet_core::prelude::*;

/// A document its store holds and cannot read, ie one a git merge left
/// conflict marks in.
///
/// A list reaching it is refused whole, since a copy or a backup without it
/// would lose it. What shows a person the others recovers this from the error
/// ([`UnreadDocument::of`]), and reads on either side of its
/// [`path`](Self::path).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{error}")]
pub struct UnreadDocument {
	/// The document, by its path in the store asked.
	pub path: FwdPath,
	/// Which file of its store's it is, where it is one, and what is wrong in
	/// it: fit for anybody who may read the folder, naming no place on a disk.
	pub reason: String,
	/// The whole failure, for a log.
	pub error: String,
}

impl UnreadDocument {
	/// The document `error` is about, if it is one that does not read.
	pub fn of(error: &BevyError) -> Option<&Self> {
		error.downcast_ref::<Self>()
	}

	/// The document at `path`, which does not read for `error`.
	pub(crate) fn new(path: FwdPath, error: BevyError) -> Self {
		let error = BevyhowError::unlocated(&error.to_string());
		Self {
			reason: error.clone(),
			path,
			error,
		}
	}

	/// `error` naming the document its row is, where it is a row that does not
	/// read, `folder` the partition it was read from.
	pub(crate) fn of_row(
		folder: Option<&PathSegment>,
		error: BevyError,
	) -> BevyError {
		let Some(row) = error.downcast_ref::<UnreadRow>() else {
			return error;
		};
		let path = DocKey::path(&row.key).and_then(|path| match folder {
			Some(folder) => FwdPath::new(folder.as_str())?.join(&path).xok(),
			None => path.xok(),
		});
		match path {
			Ok(path) => Self {
				path,
				reason: row.reason(),
				error: row.to_string(),
			}
			.into(),
			// a row of no document's
			Err(_) => error,
		}
	}

	/// `error` naming its document from the store that holds `folder`.
	pub(crate) fn within(folder: &FwdPath, error: BevyError) -> BevyError {
		match Self::of(&error) {
			Some(unread) => Self {
				path: folder.join(&unread.path),
				..unread.clone()
			}
			.into(),
			None => error,
		}
	}
}
