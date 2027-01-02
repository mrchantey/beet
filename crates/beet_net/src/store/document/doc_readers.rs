//! [`DocReaders`]: who reads the documents of a folder.
use crate::prelude::*;
use beet_core::prelude::*;

/// Who may read what a folder of documents keeps
/// ([`DocFolder::read`](crate::prelude::DocFolder::read)), in the words a
/// collection grants a verb ([`Grantee`]). The default is nobody, which still
/// leaves the package's own process, since that holds every grant.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// let readers = DocReaders::parse("members").unwrap();
/// readers.needs_access().xpect_true();
/// readers.admits(&DocCaller::default()).xpect_true();
/// readers.admits(&DocCaller::new(Caller::Anonymous)).xpect_false();
/// // a document names nobody as its author
/// DocReaders::parse("author").unwrap_err();
/// ```
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct DocReaders(Vec<Grantee>);

impl DocReaders {
	/// Those `text` names, comma separated: `anyone`, `signed-in`, `members`,
	/// `role:<name>` or `nobody`.
	///
	/// ## Errors
	/// Errors on a word naming nobody who reads a page: `author`, since no
	/// document says whose account made it, and `action:<path>`, since an
	/// action reads as its package does.
	pub fn parse(text: &str) -> Result<Self> {
		let grantees = Grantee::parse_list(text)?;
		for grantee in &grantees {
			let why = match grantee {
				Grantee::Author => {
					"a document in it names an actor and never the account \
					 they are, so nobody can be told from its author"
				}
				Grantee::Action(_) => {
					"an action reads every folder already, as its package does"
				}
				_ => continue,
			};
			bevybail!(
				"`{grantee}` reads no folder: {why}. Write `anyone`, \
				 `signed-in`, `members`, `role:<name>` or `nobody`"
			);
		}
		Self(grantees).xok()
	}

	/// Whether `caller` may read it.
	pub fn admits(&self, caller: &DocCaller) -> bool {
		let cx = GrantContext {
			caller: &caller.caller,
			author: None,
			access: &caller.access,
		};
		caller.caller == Caller::Package
			|| self.0.iter().any(|grantee| grantee.admits(&cx))
	}

	/// Whether any of `readers` may not read it.
	///
	/// ```
	/// # use beet_core::prelude::*;
	/// # use beet_net::prelude::*;
	/// let readers = DocReaders::parse("members").unwrap();
	/// readers.refuse(&PackageReader::Listed).xpect_false();
	/// readers.refuse(&PackageReader::Anyone).xpect_true();
	/// ```
	pub fn refuse(&self, readers: &PackageReader) -> bool {
		!self.0.iter().any(|grantee| readers.is_granted(grantee))
	}

	/// Whether these take in everybody with an account, so whoever reads
	/// acting as a group.
	#[cfg(feature = "std")]
	pub(super) fn take_in_accounts(&self) -> bool {
		self.0
			.iter()
			.any(|held| matches!(held, Grantee::Anyone | Grantee::SignedIn))
	}

	/// Whether these name the members of the package's space.
	#[cfg(feature = "std")]
	pub(super) fn take_in_members(&self) -> bool {
		self.0.contains(&Grantee::Members)
	}

	/// These without whoever is told by being in the package's space, for a
	/// package whose members are not its space's.
	#[cfg(feature = "std")]
	pub(super) fn without_members(self) -> Self {
		self.0
			.into_iter()
			.filter(|grantee| !grantee.needs_access())
			.collect::<Vec<_>>()
			.xmap(Self)
	}

	/// Whether who may read it turns on what an account is in the package's
	/// space, so a caller is judged by their [`CallerAccess`].
	pub fn needs_access(&self) -> bool {
		self.0.iter().any(Grantee::needs_access)
	}
}
