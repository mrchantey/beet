//! [`BackupSpaces`]: where the backups of a package's folders are kept.
use crate::prelude::*;
use beet_core::prelude::*;

/// The space the backups of a package's folders are kept in
/// ([`SpaceRef::BACKUP`]), and the package's own beside it, where a backup made
/// before they had one of their own still is.
///
/// A space's readers are given by its type, so one of their own is let in to by
/// nobody who is let in to the package: a group's admins alone, acting as the
/// group ([`GroupPolicy::backup`]), and on a person's account the person.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// let spaces = BackupSpaces::of(&Pds::temp(), "todos").unwrap();
/// let space = spaces.backups().scope().space_ref().unwrap();
/// space.r#type.clone().xpect_eq(SpaceRef::BACKUP);
/// space.key.as_str().xpect_eq("todos");
/// ```
#[derive(Debug, Clone, Get)]
pub struct BackupSpaces {
	/// The account's repo in the backups' own space.
	backups: Pds,
	/// Its repo in the package's space.
	package: Pds,
}

impl BackupSpaces {
	/// Those of the package `name` of `account`.
	///
	/// ## Errors
	/// Errors as [`SpaceRef::backup`] does.
	pub fn of(account: &Pds, name: &str) -> Result<Self> {
		Self {
			backups: account.backup_space(name)?,
			package: account.package_space(name)?,
		}
		.xok()
	}

	/// The record of the backup of `folder` in `space`, one of these, as it was
	/// last made, `None` where there is none or it is being removed.
	pub async fn backup_in(
		space: &Pds,
		folder: &BackupOf,
	) -> Result<Option<TreeRecord>> {
		if space.get_space().await?.is_none() {
			return Ok(None);
		}
		FolderStore::new(space.clone())
			.read(&BackupRecord::COLLECTION, &folder.rkey())
			.await?
			.filter(|backup| !BackupOf::is_going(&backup.body))
			.xok()
	}

	/// The latest backup of `folder` and the repo it is in: that in the backups'
	/// own space, else one made before they had it, said aloud where the account
	/// may not be told of a later one.
	///
	/// ## Errors
	/// Errors where the account may not read the backups' own space, unless an
	/// earlier one is in the package's.
	pub async fn latest(
		&self,
		folder: &BackupOf,
	) -> Result<Option<(Pds, TreeRecord)>> {
		let refused = match Self::backup_in(&self.backups, folder).await {
			Ok(Some(backup)) => {
				return (self.backups.clone(), backup).xsome().xok();
			}
			Ok(None) => None,
			Err(err) if Pds::is_unallowed(&err) => Some(err),
			Err(err) => return Err(err),
		};
		match (Self::backup_in(&self.package, folder).await?, refused) {
			(Some(backup), refused) => {
				if let Some(err) = refused {
					warn!(
						"the folder `{}` may have a later backup than `{}`, in \
						 a space this account may not read: {err}",
						folder.path, backup.record.uri
					);
				}
				(self.package.clone(), backup).xsome().xok()
			}
			(None, Some(err)) => Err(err),
			(None, None) => Ok(None),
		}
	}
}
