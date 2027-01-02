//! [`LinkedRepo`]: where a package was read from, and the space it is kept
//! in.
use crate::prelude::*;
use beet_core::prelude::*;

/// On a package's root: the repo its records were read from, and its name
/// there.
#[derive(Debug, Clone, Component)]
pub struct LinkedRepo {
	pds: Pds,
	name: PackageName,
	/// The folders it keeps a copy of, being a release that froze them.
	frozen: FrozenFolders,
	/// Whether the package keeps the list of its members itself.
	lists_members: bool,
}

impl LinkedRepo {
	/// The did a source directory's PDS answers for before any account syncs
	/// it, its own repo in each space laid out under `self` all the same.
	pub const LOCAL_DID: &'static str = "did:web:localhost";

	/// The package `name` read from `pds`.
	pub fn new(pds: Pds, name: PackageName) -> Self {
		Self {
			pds,
			name,
			frozen: default(),
			lists_members: false,
		}
	}

	/// With the copies of folders the record read keeps, a release's.
	pub fn with_frozen(mut self, frozen: FrozenFolders) -> Self {
		self.frozen = frozen;
		self
	}

	/// Of a package declaring `collections`, which says whether its members
	/// are those it lists itself ([`PackageMember`]) and not its space's.
	pub fn with_collections(mut self, collections: &Collections) -> Self {
		self.lists_members = collections.list_members();
		self
	}

	/// Whether the package keeps the list of its members itself.
	pub fn lists_members(&self) -> bool { self.lists_members }

	/// The repo its records were read from.
	pub fn pds(&self) -> &Pds { &self.pds }

	/// The root of the copy it keeps of the folder at `path`, `None` where it
	/// keeps none.
	pub fn frozen(&self, path: &FwdPath) -> Option<&Cid> {
		self.frozen.0.get(path)
	}

	/// The package's name.
	pub fn name(&self) -> &PackageName { &self.name }

	/// Whether it was read from this runtime's own store, which names no
	/// account.
	pub fn is_local(&self) -> bool {
		self.pds.did().as_str() == Self::LOCAL_DID
	}

	/// The package's space under its account, `account` the one declared for
	/// it: that account's where the package was read from this runtime's own
	/// store, `None` where none is declared.
	pub fn account_space(&self, account: Option<&Pds>) -> Result<Option<Pds>> {
		if self.is_local() {
			return account
				.map(|account| account.package_space(self.name.as_str()))
				.transpose();
		}
		match self.pds.scope().space_ref() {
			Some(space) => self.pds.scoped(RepoScope::space(
				space.clone(),
				space.authority.clone(),
			)),
			None => self.pds.package_space(self.name.as_str()),
		}
		.map(Some)
	}

	/// The spaces the package's backups are kept in as this runtime may write
	/// them: through `account` where it is the package's own, else the repo the
	/// package was read from where that is this runtime's own store or a
	/// session. `None` for one read as anybody may, ie a published release.
	pub fn backup_spaces(
		&self,
		account: Option<&Pds>,
	) -> Result<Option<BackupSpaces>> {
		let own = account.filter(|account| {
			self.is_local() || account.did() == self.pds.did()
		});
		match own {
			Some(account) => Some(account),
			None if self.is_local() || self.pds.is_session() => Some(&self.pds),
			None => None,
		}
		.map(|pds| BackupSpaces::of(pds, self.name.as_str()))
		.transpose()
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	fn repo(did: &str) -> Pds {
		Pds::new(EmulatorPds::new(
			Did::parse(did).unwrap(),
			BlobStore::temp(),
		))
	}

	/// The did whose backups of the package a runtime writes, reading it from
	/// `read` with `account` declared.
	fn writes(read: &str, account: Option<&str>) -> Option<SmolStr> {
		let name = PackageName::parse("todos").unwrap();
		LinkedRepo::new(repo(read), name)
			.backup_spaces(account.map(repo).as_ref())
			.unwrap()
			.map(|spaces| spaces.backups().did().as_str().into())
	}

	#[beet_core::test]
	fn backs_up_to_the_packages_own_account() {
		const ADA: &str = "did:web:ada.example";
		const BEN: &str = "did:web:ben.example";
		const LOCAL: &str = LinkedRepo::LOCAL_DID;
		// a source directory's own, or the account it is declared for
		writes(LOCAL, None).unwrap().xpect_eq(LOCAL);
		writes(LOCAL, Some(ADA)).unwrap().xpect_eq(ADA);
		// a release, by its account alone
		writes(ADA, Some(ADA)).unwrap().xpect_eq(ADA);
		writes(ADA, None).xpect_none();
		writes(ADA, Some(BEN)).xpect_none();
	}
}
