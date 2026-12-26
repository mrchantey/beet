//! [`LandDeviceTables`]: each opened package given its tables in the device's
//! [`DeviceSpaces`].
use crate::instance::SpaceVerbs;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// Keeps every package a runtime opened its own [`DeviceTables`], for as long
/// as the runtime has [`DeviceSpaces`] to keep them in.
pub(crate) struct LandDeviceTables;

/// The space a package's [`DeviceTables`] are, so a package linked again
/// keeps the tables it has.
#[derive(Debug, Clone, PartialEq, Eq, Component)]
struct DeviceSpaceKey(Rkey);

impl LandDeviceTables {
	/// Observer: the device keeps its user's records from here on, those of
	/// each package open already among them.
	pub(crate) fn opened(
		_ev: On<Insert<DeviceSpaces>>,
		packages: Query<Entity, With<UpstreamRecord>>,
		mut commands: Commands,
	) {
		for root in packages.iter() {
			commands.entity(root).queue(Self::land);
		}
		commands.queue(SpaceVerbs::read_again);
	}

	/// Observer: a package was opened, or linked again.
	pub(crate) fn linked(
		ev: On<Insert<UpstreamRecord>>,
		spaces: Query<(), With<DeviceSpaces>>,
		mut commands: Commands,
	) {
		if !spaces.is_empty() {
			commands
				.entity(ev.event_target())
				.queue_silenced(Self::land);
		}
	}

	/// Observer: the device keeps nothing more, what it holds left there.
	pub(crate) fn closed(
		_ev: On<Remove<DeviceSpaces>>,
		tables: Query<Entity, With<DeviceTablesOf>>,
		mut commands: Commands,
	) {
		for entity in tables.iter() {
			commands.entity(entity).try_despawn();
		}
		commands.queue(SpaceVerbs::read_again);
	}

	/// Give the package rooted at `root` the tables of its space, unless it
	/// has them.
	fn land(mut root: EntityWorldMut) -> Result {
		let Some(upstream) = root.get::<UpstreamRecord>().cloned() else {
			return OK;
		};
		let key = DeviceSpaceKey(upstream.space_key()?);
		let id = root.id();
		let landed = root.get::<DeviceTables>().map(DeviceTables::tables);
		root.world_scope(|world| {
			let Some(spaces) = world.global().get::<DeviceSpaces>().cloned()
			else {
				return OK;
			};
			if let Some(landed) = landed {
				if world.get::<DeviceSpaceKey>(landed) == Some(&key) {
					return OK;
				}
				world.despawn(landed);
			}
			world.spawn((DeviceTablesOf(id), key, spaces.tables(&upstream)?));
			OK
		})
	}
}
