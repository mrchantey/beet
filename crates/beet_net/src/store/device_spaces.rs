//! [`DeviceSpaces`]: a device's own copy of its one user's space for each
//! package a runtime opens, and [`DeviceTables`], the tables of one.
use crate::prelude::*;
use beet_core::prelude::*;
use bevy::ecs::system::SystemParam;

/// On the global entity of a runtime that is one person's, where the device
/// keeps what they save for each package designating no [`UserTableStore`]:
/// tables for each package opened, named by the space it would have on an
/// account ([`UpstreamRecord::space_key`]), so one package never reads
/// another's and a package served from a new folder finds its own again.
///
/// Declared by the runtime, as a [`HomeTableStore`] is, and only while it
/// serves nobody else: removing it lets go of every package's tables, what
/// they hold staying on the device.
#[derive(Debug, Clone, Component)]
pub struct DeviceSpaces {
	/// A folder of tables a package.
	folders: BlobStore,
}

impl DeviceSpaces {
	/// The directory below the user's data directory a terminal keeps them
	/// in, beside the home's.
	#[cfg(all(feature = "fs", not(target_arch = "wasm32")))]
	const TERMINAL_DIR: &'static str = "beet/spaces";

	/// The spaces kept in `folders`, a folder a package.
	pub fn new(folders: BlobStore) -> Self { Self { folders } }

	/// The spaces of whoever is at a terminal, in the user's data directory
	/// ([`fs_ext::data_dir`]).
	///
	/// ## Errors
	/// Errors where there is no data directory.
	#[cfg(all(feature = "fs", not(target_arch = "wasm32")))]
	pub fn terminal() -> Result<Self> {
		AbsPath::new(fs_ext::data_dir()?.join(Self::TERMINAL_DIR))?
			.xmap(FsStore::new)
			.xmap(BlobStore::new)
			.xmap(Self::new)
			.xok()
	}

	/// The tables of the space following `upstream`, nothing written until a
	/// record is.
	///
	/// ## Errors
	/// Errors as [`UpstreamRecord::space_key`] does, and where the folders
	/// have no conditional writes.
	pub fn tables(&self, upstream: &UpstreamRecord) -> Result<TableStore> {
		self.folders
			.with_subfolder(FwdPath::new(upstream.space_key()?.as_str())?)
			.xmap(JsonTableStore::over)
	}
}

/// On the root of a package a runtime opened: the entity whose [`TableStore`]
/// is the package's own in the [`DeviceSpaces`], which its user's records are
/// kept in where the package designates no [`UserTableStore`]. Found from
/// anything beneath the root, and despawned with it.
#[derive(Debug, Component)]
#[relationship_target(relationship = DeviceTablesOf, linked_spawn)]
pub struct DeviceTables(Entity);

impl DeviceTables {
	/// The entity carrying the tables.
	pub fn tables(&self) -> Entity { self.0 }
}

/// On the entity carrying a package's [`DeviceTables`]: the package's root.
#[derive(Debug, Clone, Component)]
#[relationship(relationship_target = DeviceTables)]
pub struct DeviceTablesOf(#[entities] pub Entity);

/// The tables the records of the user of a subject are kept in on this device,
/// by the entity carrying them: its package's [`UserTableStore`], else its
/// [`DeviceTables`].
#[derive(SystemParam)]
pub struct UserTablesQuery<'w, 's> {
	designated: UserTableStoreQuery<'w, 's>,
	device: AncestorQuery<'w, 's, &'static DeviceTables>,
}

impl UserTablesQuery<'_, '_> {
	/// The tables of `subject`'s user, `None` where nothing keeps them.
	pub fn get(&self, subject: Entity) -> Option<Entity> {
		self.designated
			.declaration(subject)
			.ok()
			.or_else(|| self.device.get(subject).ok().map(DeviceTables::tables))
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	fn upstream(package: &str) -> UpstreamRecord {
		UpstreamRecord::new(PackageAddress::parse(package).unwrap())
	}

	/// Each package keeps its own, whichever branch of it is open, and
	/// nothing is written until something is saved.
	#[beet_core::test]
	async fn keeps_packages_apart() {
		let folders = BlobStore::temp();
		let spaces = DeviceSpaces::new(folders.clone());
		let garden = spaces
			.tables(&upstream("@did:web:localhost/garden"))
			.unwrap();
		garden
			.get("todos", TableKey::from("water"))
			.await
			.unwrap()
			.xpect_none();
		folders.list().await.unwrap().xpect_empty();

		let row = StoredRow::new(
			"water",
			Row::from_value(value!({ "title": "water" })).unwrap(),
		)
		.unwrap();
		garden
			.put("todos", row, Precondition::Absent)
			.await
			.unwrap();
		let held = async |package: &str| {
			spaces
				.tables(&upstream(package))
				.unwrap()
				.get("todos", TableKey::from("water"))
				.await
				.unwrap()
				.is_some()
		};
		held("@did:web:localhost/garden").await.xpect_true();
		held("@did:web:localhost/garden#draft").await.xpect_true();
		held("@did:web:localhost/shop").await.xpect_false();
		held("@did:web:ada.example/garden").await.xpect_false();
	}
}
