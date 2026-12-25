use crate::prelude::*;
use beet_core::prelude::*;

/// The source directory of the package whose document wrote the tree beneath,
/// where that is not the nearest [`BlobStore`]'s: a path dependency's
/// checkout, on what an instance of one of its documents built, and the
/// author's own on each slot child that instance was given.
///
/// Only a document's processes run here, ie a [`Command`]'s relative `cwd`.
/// What a document stores still resolves against the nearest [`BlobStore`],
/// the entry's, so a dependency keeps its data in one place whether it is
/// read by path or by address.
#[derive(Debug, Clone, Deref, Component)]
pub struct SourceDirectory(pub BlobStore);

/// Resolves the store a document's processes run in, see [`SourceDirectory`].
#[derive(SystemParam)]
pub struct SourceDirectoryQuery<'w, 's> {
	directories: AncestorQuery<
		'w,
		's,
		AnyOf<(&'static SourceDirectory, &'static BlobStore)>,
	>,
}

impl SourceDirectoryQuery<'_, '_> {
	/// The nearest [`SourceDirectory`] or [`BlobStore`] at or above `entity`,
	/// the directory where one entity holds both.
	pub fn get(&self, entity: Entity) -> Option<BlobStore> {
		match self.directories.get(entity).ok()? {
			(Some(directory), _) => directory.0.clone().xsome(),
			(None, store) => store.cloned(),
		}
	}
}
