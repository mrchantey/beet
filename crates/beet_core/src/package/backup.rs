//! [`BackupFolder`]: the identity of a folder's backup, [`BackupRecord`],
//! beside the [`RootFolder`] the backup's files are under, and
//! [`FrozenFolders`], the backups a release keeps.
use crate::prelude::*;
use alloc::collections::BTreeMap;

/// `org.beet.core#backupFolder`, the identity of a backup record: the folder
/// of a package kept in a store of its own whose rows the backup holds.
///
/// The folder's entry in its package names this record and not the version of
/// it, so a backup taken each day changes nothing of the package.
#[derive(
	Debug,
	Clone,
	PartialEq,
	Eq,
	Component,
	Reflect,
	LexiconDef,
	Serialize,
	Deserialize,
)]
#[reflect(Component, LexiconDef, Serialize, Deserialize)]
pub struct BackupFolder {
	/// The package.
	pub package: PackageName,
	/// The folder's path in it, ie `threads`.
	pub path: FwdPath,
}

impl BackupFolder {
	/// The folder at `path` of `package`.
	pub fn new(package: PackageName, path: FwdPath) -> Self {
		Self { package, path }
	}

	/// The rkey its backup lives at, a digest so a path of any characters is
	/// a key.
	pub fn rkey(&self) -> Rkey {
		Rkey::digest(&format!("{}/{}", self.package, self.path))
	}
}

/// `org.beet.core#frozenFolders`, on a release: each folder with a store of
/// its own that the release keeps a copy of, by the root of its backup's tree
/// as it was released. A release keeps no other, since what a folder holds is
/// its people's and not the package's to give out.
#[derive(
	Debug,
	Default,
	Clone,
	PartialEq,
	Eq,
	Component,
	Reflect,
	LexiconDef,
	Serialize,
	Deserialize,
)]
#[reflect(Component, Default, LexiconDef, Serialize, Deserialize)]
pub struct FrozenFolders(pub BTreeMap<FwdPath, Cid>);
