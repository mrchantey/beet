//! [`RecordFailure`]: a record its layer could not answer, never read as
//! absent.
use crate::prelude::*;

/// A record that could not be read, its [`kind`](Self::kind) saying why.
///
/// Absence is a layer answering that it holds nothing, and everything else is
/// a failure, never folded into "nothing stored": a failed record is never
/// loaded, its element keeping the default and carrying this component, and
/// nothing is written to it until a read succeeds, so a user is never shown
/// their defaults as if they had never written and invited to overwrite them.
/// An element it marks carries its [`classes`](Self::classes) while it stays.
#[derive(Debug, Clone, PartialEq, Eq, Component, thiserror::Error)]
#[component(
	on_insert = Classes::mark(RecordFailure::classes),
	on_discard = Classes::unmark(RecordFailure::classes)
)]
#[error("the record `{id}` is {kind}: {message}")]
pub struct RecordFailure {
	/// The record.
	pub id: RecordId,
	/// The layer it was read from, its owner's.
	pub layer: Owner,
	/// Why it failed.
	pub kind: RecordFailureKind,
	/// What failed, as its layer or schema said it.
	pub message: SmolStr,
}

impl RecordFailure {
	/// The record `id` of `layer` failed as `kind`, `message` saying how.
	pub fn new(
		id: RecordId,
		layer: Owner,
		kind: RecordFailureKind,
		message: impl core::fmt::Display,
	) -> Self {
		Self {
			id,
			layer,
			kind,
			message: message.to_string().into(),
		}
	}

	/// The classes an element bound to a failed record carries,
	/// `record-failed` and its kind's, ie `record-invalid`.
	pub fn classes(&self) -> [ClassName; 2] {
		[Self::FAILED, self.kind.class()]
	}

	/// The class every element bound to a failed record carries.
	pub const FAILED: ClassName = ClassName::new_static("record-failed");
}

/// Why a [`RecordFailure`] failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RecordFailureKind {
	/// The layer did not answer: a network error, a store's io, a timeout.
	Unreachable,
	/// The layer answered no: no store designated, the store's own
	/// permission error, a grant the reader does not hold.
	Refused,
	/// The user has not authorized the package for it, a collection of
	/// their home or public repo its entry requests `permissions` for
	/// ([`AuthorizationRecord`]): read as its default, its user prompted
	/// where it is shown.
	Unauthorized,
	/// The bytes are no value: a row that does not decode, or an inline row
	/// naming another target.
	Unreadable,
	/// The value is not its collection's: a field its fields refuse.
	Invalid,
	/// No schema to read it by: a collection another package defined whose
	/// lexicon cannot be fetched, or a field's reference that does not
	/// resolve.
	Unresolved,
}

impl RecordFailureKind {
	/// The kind as a word, ie `invalid`.
	pub fn as_str(&self) -> &'static str {
		match self {
			Self::Unreachable => "unreachable",
			Self::Refused => "refused",
			Self::Unauthorized => "unauthorized",
			Self::Unreadable => "unreadable",
			Self::Invalid => "invalid",
			Self::Unresolved => "unresolved",
		}
	}

	/// Whether the layer may answer the same read later: one out of reach
	/// comes back, and who it refused may sign in or be let in.
	pub fn may_answer_later(&self) -> bool {
		matches!(self, Self::Unreachable | Self::Refused)
	}

	/// The class an element bound to a record failed this way carries, ie
	/// `record-invalid`.
	pub fn class(&self) -> ClassName {
		ClassName::new_static(match self {
			Self::Unreachable => "record-unreachable",
			Self::Refused => "record-refused",
			Self::Unauthorized => "record-unauthorized",
			Self::Unreadable => "record-unreadable",
			Self::Invalid => "record-invalid",
			Self::Unresolved => "record-unresolved",
		})
	}
}

impl core::fmt::Display for RecordFailureKind {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.write_str(self.as_str())
	}
}
