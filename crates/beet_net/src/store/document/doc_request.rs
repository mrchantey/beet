//! [`DocRequest`]: the one question every read and write of a document asks.
use beet_core::prelude::*;

/// Who reads or writes through a [`DocStore`](crate::prelude::DocStore): the account they proved, and
/// the actor they do it as, whose document this names. An agent has no
/// account of its own, the runtime running it vouching for it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DocCaller {
	/// Who the server knows them as.
	pub caller: Caller,
	/// The actor's document, by its path in the package.
	pub actor: Option<FwdPath>,
}

impl Default for DocCaller {
	/// The package's own process, as no actor.
	fn default() -> Self {
		Self {
			caller: Caller::Package,
			actor: None,
		}
	}
}

/// What a caller does to a document.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DocVerb {
	/// Read it, or list the folder at the path.
	Read,
	/// Create it or replace what it holds.
	Write,
	/// Remove it.
	Remove,
}

/// One read or write, as it is asked.
#[derive(Debug, Clone, Copy)]
pub struct DocRequest<'a> {
	/// Who asks.
	pub caller: &'a DocCaller,
	/// What for.
	pub verb: DocVerb,
	/// Of which document or folder, by its path from the package's root.
	pub path: &'a FwdPath,
}

impl DocRequest<'_> {
	/// Refuse this where the caller may not do it. Every read and write
	/// through a [`DocStore`](crate::prelude::DocStore) asks here and nothing
	/// else checks for itself, so a rule about documents has one place to be.
	/// A listing asks of its folder, then of each document in it, and leaves
	/// out one refused.
	///
	/// What is served beneath a store asks for itself: a page by the grants
	/// and the space of its package, and a table store's wire of the
	/// package's own runtimes alone.
	///
	/// There is none yet: a document is as open as whatever serves it.
	pub fn check(&self) -> Result { OK }
}
