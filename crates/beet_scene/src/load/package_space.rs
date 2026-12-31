//! [`PackageSpaceQuery`]: the space a package takes its members from.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// Finds the space the package linked above an entity is kept in, as its
/// authority's repo there ([`SpaceRef::PACKAGE`]): who is in it are the
/// package's `members`, and its account's roles what a `role:` grant names.
///
/// It is the space the package was loaded from. A package loaded from this
/// runtime's own store, its author's source or the compiled form a deploy
/// wrote there, is under a placeholder account
/// ([`LinkedRepo::LOCAL_DID`]), so its space is that of the account it is
/// given, by an `<AtprotoAccount/>` above it or an [`AccountRef`].
#[derive(SystemParam)]
pub struct PackageSpaceQuery<'w, 's> {
	linked: LinkedPackageQuery<'w, 's>,
	accounts: PdsQuery<'w, 's>,
}

impl PackageSpaceQuery<'_, '_> {
	/// The space of `entity`'s package under its account, `None` where only
	/// the placeholder has it, whoever is signed in being who looks at it and
	/// not whose it is.
	///
	/// ## Errors
	/// Errors where no package is linked above `entity`, and where the account
	/// declared there has no PDS.
	pub fn of_account(&self, entity: Entity) -> Result<Option<Pds>> {
		self.linked
			.get(entity)?
			.repo()?
			.account_space(self.accounts.declared(entity)?.as_ref())
	}

	/// The account `entity`'s package is of, `None` where only the
	/// placeholder has it and the document declares no account above it: a
	/// site's page loads its package from the site, which says nothing of
	/// whose it is.
	///
	/// ## Errors
	/// Errors where no package is linked above `entity`.
	pub fn authority(&self, entity: Entity) -> Result<Option<Did>> {
		let linked = self.linked.get(entity)?;
		let did = linked.package().record().uri.did();
		if did.as_str() != LinkedRepo::LOCAL_DID {
			return did.clone().xsome().xok();
		}
		// the user's own account is who is looking, not whose it is
		match self.accounts.is_user(entity) {
			true => None,
			false => self
				.accounts
				.get(entity)
				.ok()
				.map(|account| account.did().clone()),
		}
		.xok()
	}

	/// The space of `entity`'s package, the placeholder's where it is given
	/// no account.
	///
	/// ## Errors
	/// Errors where no package is linked above `entity`.
	pub fn get(&self, entity: Entity) -> Result<Pds> {
		if let Some(space) = self.of_account(entity)? {
			return space.xok();
		}
		let linked = self.linked.get(entity)?;
		linked
			.loader()
			.pds()
			.package_space(linked.package().package().name.as_str())
	}
}
