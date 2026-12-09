//! [`EntityBuild`]: work waiting for an entity a template build is filling.
use crate::prelude::*;
use alloc::boxed::Box;
use alloc::vec::Vec;

/// The entity a template build is inserting components onto, and the work
/// waiting for it to be whole, so a component hook that reads a sibling
/// ([`when_whole`](Self::when_whole)) sees every component the body gave
/// the entity, whatever order they are inserted in. Each insert flushes the command queue, so what
/// an insert queued would otherwise run between two of the entity's
/// components, ie an [`Instance`] activating before the spread beside it
/// lands; a clone lands whole, and a build reads the same.
#[derive(Resource)]
pub struct EntityBuild {
	/// The entity being built.
	entity: Entity,
	/// What waits for it, in the order it was queued.
	deferred: Vec<Box<dyn FnOnce(&mut World) + Send + Sync>>,
}

impl EntityBuild {
	/// Run `func` now, or once `entity` is whole where a build is inserting
	/// its components.
	pub fn when_whole(
		world: &mut World,
		entity: Entity,
		func: impl 'static + Send + Sync + FnOnce(&mut World),
	) {
		match world.get_resource_mut::<Self>() {
			Some(mut build) if build.entity == entity => {
				build.deferred.push(Box::new(func));
			}
			_ => func(world),
		}
	}

	/// Begin building `entity`, answering the build it nests in.
	pub fn begin(world: &mut World, entity: Entity) -> Option<Self> {
		let outer = world.remove_resource::<Self>();
		world.insert_resource(Self {
			entity,
			deferred: Vec::new(),
		});
		outer
	}

	/// End the build begun last, restoring `outer`, then run what waited.
	pub fn end(world: &mut World, outer: Option<Self>) {
		let built = world.remove_resource::<Self>();
		if let Some(outer) = outer {
			world.insert_resource(outer);
		}
		for func in built.map(|built| built.deferred).unwrap_or_default() {
			func(world);
		}
	}
}
