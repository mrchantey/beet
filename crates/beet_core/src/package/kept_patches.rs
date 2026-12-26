//! [`KeptPatches`]: every patch a branch keeps, copied onto its package
//! record with what resolve made of each.
use crate::prelude::*;

/// `org.beet.core#keptPatches`, on a package record: every patch the
/// author keeps on its branch, by its record at the version read, the
/// record as stored, and what the compile or write that derived the package
/// record made of it. Copied there as a document's frontmatter is, so
/// anything reading the record (`beet check`'s count, the package
/// projection's `patches/`, `beet verify`) reads the branch's patches with
/// it and resolves nothing. A release keeps its branch's, so it names every
/// patch its scenes were resolved with, and holds whole each one entering
/// an instance, which no frozen scene can hold (design item 155). Absent on
/// a record with none.
#[derive(
	Debug,
	Default,
	Clone,
	PartialEq,
	Component,
	Reflect,
	LexiconDef,
	Serialize,
	Deserialize,
)]
#[reflect(Component, Default, LexiconDef, Serialize, Deserialize)]
pub struct KeptPatches(pub Vec<KeptPatch>);

/// One patch of [`KeptPatches`].
#[derive(Debug, Clone, PartialEq, Reflect, Serialize, Deserialize)]
#[reflect(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeptPatch {
	/// The patch record's address and its cid as read.
	pub record: StrongRef,
	/// The record as stored, ie `{ target, branch, madeAgainst, set }`.
	#[reflect(@ValueSchema::Map(default()))]
	pub patch: Value,
	/// What resolve made of it.
	pub status: KeptStatus,
}

/// What resolve made of a [`KeptPatch`] over the scene its document
/// compiles to (design item 151): its state, and for an orphaned or
/// unresolved one, why.
#[derive(Debug, Clone, PartialEq, Eq, Reflect, Serialize, Deserialize)]
#[reflect(Serialize, Deserialize)]
pub struct KeptStatus {
	/// What became of it.
	pub state: KeptState,
	/// What an orphaned patch's scene no longer has, or why an unresolved
	/// one never resolved.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub reason: Option<SmolStr>,
}

/// The state of a [`KeptStatus`], written as its name, ie `"orphaned"`.
#[derive(
	Debug, Clone, Copy, PartialEq, Eq, Reflect, Serialize, Deserialize,
)]
#[reflect(
	Serialize,
	Deserialize,
	@ValueSchema::unit_enum("KeptState", [
		"applied",
		"shadowed",
		"orphaned",
		"unresolved"
	])
)]
#[serde(rename_all = "camelCase")]
pub enum KeptState {
	/// Laid over the scene as written.
	Applied,
	/// Taken by a remove in its own layer, listed and never a diagnostic.
	Shadowed,
	/// The scene no longer has what it names.
	Orphaned,
	/// Never resolved, its document gone or an instance it enters
	/// unreadable.
	Unresolved,
}

impl KeptStatus {
	/// Laid over the scene as written.
	pub const APPLIED: Self = Self {
		state: KeptState::Applied,
		reason: None,
	};
	/// Taken by a remove in its own layer.
	pub const SHADOWED: Self = Self {
		state: KeptState::Shadowed,
		reason: None,
	};

	/// Orphaned, the scene no longer having `orphan`.
	pub fn orphaned(orphan: impl Into<SmolStr>) -> Self {
		Self {
			state: KeptState::Orphaned,
			reason: Some(orphan.into()),
		}
	}

	/// Never resolved, for `reason`.
	pub fn unresolved(reason: impl Into<SmolStr>) -> Self {
		Self {
			state: KeptState::Unresolved,
			reason: Some(reason.into()),
		}
	}
}

impl KeptPatch {
	/// The patch record as stored.
	///
	/// ## Errors
	/// Errors when the stored value is no patch, or not the one its key
	/// digests to.
	pub fn read(&self) -> Result<PatchRecord> {
		PatchRecord::read(self.record.uri.rkey(), self.patch.clone())
	}
}

impl core::fmt::Display for KeptStatus {
	/// `applied`, `shadowed`, `orphaned, <orphan>` or `unresolved, <reason>`.
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		let state = match self.state {
			KeptState::Applied => "applied",
			KeptState::Shadowed => "shadowed",
			KeptState::Orphaned => "orphaned",
			KeptState::Unresolved => "unresolved",
		};
		match &self.reason {
			Some(reason) => write!(f, "{state}, {reason}"),
			None => write!(f, "{state}"),
		}
	}
}

impl KeptPatches {
	/// The count as a person reads it, ie `1 patch`, `3 patches`.
	pub fn count(&self) -> String {
		match self.0.len() {
			1 => "1 patch".into(),
			count => format!("{count} patches"),
		}
	}
}
