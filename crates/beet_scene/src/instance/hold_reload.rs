//! [`HoldReload`]: an instance keeping the scene it shows while it is at work.
use crate::prelude::*;
use alloc::sync::Arc;
use beet_core::prelude::*;

/// While on an entity, every instance at or beneath it keeps the scene it
/// shows, however its document changes: a document whose tree is mid work, ie
/// an agent taking its turn, is not despawned under it.
///
/// Removing it stands each instance whose document changed meanwhile up
/// again on the newest scene, before the removal returns to a caller holding
/// the world, so what runs next runs the change. An instance above it reloads
/// as it would, taking what is held with it.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_scene::prelude::*;
/// # let mut world = SceneStorePlugin::world();
/// let site = world.spawn(HoldReload).id();
/// // .. its document changes and is not reloaded ..
/// world.entity_mut(site).remove::<HoldReload>();
/// // it now shows the change
/// ```
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Component)]
pub struct HoldReload;

/// The newest scene of an instance a [`HoldReload`] keeps from reloading.
#[derive(Component)]
pub(crate) struct HeldReload(Arc<InstancePrefab>);

impl HoldReload {
	/// Whether the instance at `site` is at or beneath a hold.
	fn holds(world: &World, site: Entity) -> bool {
		let mut next = Some(site);
		while let Some(entity) = next {
			if world.get::<Self>(entity).is_some() {
				return true;
			}
			next = world.get::<ChildOf>(entity).map(ChildOf::parent);
		}
		false
	}

	/// Keep `prefab` for the instance at `site` until its hold is removed,
	/// answering whether there is one, else the caller reloads it now.
	pub(crate) fn defer(
		world: &mut World,
		site: Entity,
		prefab: &Arc<InstancePrefab>,
	) -> bool {
		let held = Self::holds(world, site);
		if held && let Ok(mut site) = world.get_entity_mut(site) {
			site.insert(HeldReload(prefab.clone()));
		}
		held
	}
}

impl HeldReload {
	/// The scene the package now names for the instance at `site`, which may
	/// have changed back since this was held, else the one held.
	fn newest(self, world: &mut World, site: Entity) -> Arc<InstancePrefab> {
		let document = world
			.get::<Activation>(site)
			.map(|activation| activation.instance.document.clone());
		let linked = world
			.with_state::<LinkedPackageQuery, _>(|packages| packages.get(site));
		match (linked, document) {
			(Ok(linked), Some(document)) => {
				linked.held(world, &document).ok().flatten()
			}
			_ => None,
		}
		.unwrap_or(self.0)
	}
}

/// Observer: reload what a hold deferred as it is removed, breadth first, so
/// an instance beneath another's goes with it. One still beneath another hold
/// waits for that.
pub(crate) fn release_held_reloads(
	ev: On<Remove<HoldReload>>,
	mut commands: Commands,
) {
	let holder = ev.entity;
	commands.queue(move |world: &mut World| -> Result {
		let Ok(mut entity) = world.get_entity_mut(holder) else {
			return Ok(());
		};
		for site in entity.iter_descendants_inclusive() {
			if world.get::<HeldReload>(site).is_none()
				|| HoldReload::holds(world, site)
			{
				continue;
			}
			if let Some(held) = world.entity_mut(site).take::<HeldReload>() {
				let prefab = held.newest(world, site);
				Activation::reload(world, site, prefab)?;
			}
		}
		Ok(())
	});
}
