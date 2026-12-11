//! [`OwnPackageQuery`]: the runtime's own package an entity belongs to.
use crate::prelude::*;
use beet_core::prelude::*;
use bevy::ecs::system::SystemParam;

/// Resolves the root of the runtime's own package an entity belongs to: the
/// root of the nearest [`PackageFiles`] at or above it, which must be the
/// package rooted beside the [`PackageStore`]. What a package-scoped
/// declaration is found by ([`PackageTableStore`], a runtime key), so a
/// package loaded beside the runtime's (a command rendering another entry, a
/// hosted package) never reaches what the runtime's own declares.
#[derive(SystemParam)]
pub struct OwnPackageQuery<'w, 's> {
	files: AncestorQuery<'w, 's, &'static PackageFiles>,
	drivers: Query<'w, 's, (), With<PackageStore>>,
}

impl OwnPackageQuery<'_, '_> {
	/// The root of the runtime's own package `entity` belongs to.
	///
	/// ## Errors
	/// Errors when `entity` belongs to no package, or to a package other than
	/// the runtime's own.
	pub fn root(&self, entity: Entity) -> Result<Entity> {
		let root = self.package_root(entity)?;
		match self.drivers.contains(root) {
			true => root.xok(),
			false => bevybail!(
				"{entity} belongs to the package rooted at {root} ({}), not \
				 the one this runtime runs: only the runtime's own package \
				 reaches what it declares",
				self.files.get(entity)?.describe()
			),
		}
	}

	/// The root of the package `entity` belongs to, the runtime's own or any
	/// other.
	///
	/// ## Errors
	/// Errors when `entity` belongs to no package.
	pub fn package_root(&self, entity: Entity) -> Result<Entity> {
		self.files
			.get(entity)
			.map_err(|_| {
				bevyhow!(
					"{entity} belongs to no package: an entry load roots its \
					 package"
				)
			})?
			.root()
			.ok_or_else(|| bevyhow!("{entity}'s package files have no root"))
	}

	/// Whether `entity` belongs to the runtime's own package rooted at
	/// `root`.
	pub fn is_in(&self, entity: Entity, root: Entity) -> bool {
		self.root(entity).ok() == Some(root)
	}
}
