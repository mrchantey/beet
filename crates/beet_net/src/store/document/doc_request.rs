//! [`DocRequest`]: the one question every read and write of a document asks.
use crate::prelude::*;
use beet_core::prelude::*;

/// Who reads or writes through a [`DocStore`](crate::prelude::DocStore): the account they proved, and
/// the actor they do it as, whose document this names. An agent has no
/// account of its own, the runtime running it vouching for it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DocCaller {
	/// Who the server knows them as.
	pub caller: Caller,
	/// The actor's document, by its path in the package.
	pub actor: Option<FwdPath>,
	/// What that account is in the package's space, which a folder read by
	/// members or a role asks ([`DocReaders::needs_access`]).
	pub access: CallerAccess,
}

impl DocCaller {
	/// Whoever the server knows as `caller`, as no actor.
	pub fn new(caller: Caller) -> Self {
		Self {
			caller,
			actor: None,
			access: default(),
		}
	}

	/// Of an account that is `access` in the package's space.
	pub fn with_access(mut self, access: CallerAccess) -> Self {
		self.access = access;
		self
	}
}

impl Default for DocCaller {
	/// The package's own process, as no actor.
	fn default() -> Self { Self::new(Caller::Package) }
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
	/// Who reads the folder with a store of its own that `path` is in, `None`
	/// for a document its package was compiled from.
	pub readers: Option<&'a DocReaders>,
}

impl DocRequest<'_> {
	/// Refuse this where the caller may not do it. Every read and write
	/// through a [`DocStore`](crate::prelude::DocStore) asks here and nothing
	/// else checks for itself, so a rule about documents has one place to be.
	/// A listing asks of its folder, then of each document in it, and leaves
	/// out one refused.
	///
	/// What a [`DocFolder`] keeps is read by whom it says
	/// ([`DocFolder::read`]) and written by the package's own process, which
	/// does both as it is asked by others: an agent's turn, a route's function.
	/// A document the package was compiled from is as open as whatever serves
	/// it.
	///
	/// ## Errors
	/// Errors naming the path and nothing of what is there, if anything is.
	pub fn check(&self) -> Result {
		if self.is_allowed() {
			return OK;
		}
		let asked = match self.verb {
			DocVerb::Read => "read",
			_ => "write",
		};
		bevybail!("{} may not {asked} `{}`", self.caller.caller, self.path)
	}

	/// Whether [`check`](Self::check) allows it.
	pub(crate) fn is_allowed(&self) -> bool {
		self.caller.caller == Caller::Package
			|| self.readers.is_none_or(|readers| {
				self.verb == DocVerb::Read && readers.admits(self.caller)
			})
	}
}
