//! [`ComponentInReach`]: the component a widget acts on, found from where the
//! widget stands.
use beet_core::prelude::*;
use bevy::ecs::change_detection::Tick;
use bevy::ecs::component::ComponentId;
use core::any::TypeId;

/// The nearest component of a type at or above an entity, ie the [`Theme`]
/// a page's inspector edits and its palettes are applied to.
///
/// [`Theme`]: crate::prelude::Theme
#[derive(Debug, Clone)]
pub(crate) struct ComponentInReach {
	/// The entity carrying it.
	pub target: Entity,
	/// Its def id.
	pub def: DefId,
	/// Its type, to reflect it.
	type_id: TypeId,
	/// Its component id, to read its change ticks.
	component_id: ComponentId,
}

impl ComponentInReach {
	/// The nearest component of `type_id` at or above `subject`, `None`
	/// where nothing carries one.
	///
	/// ## Errors
	/// Errors where the type has no def id.
	pub fn find(
		world: &World,
		subject: Entity,
		type_id: TypeId,
	) -> Result<Option<Self>> {
		let Some(component_id) = world.components().get_id(type_id) else {
			return Ok(None);
		};
		let Some(target) = AncestorQuery::<()>::world_lineage(world, subject)
			.into_iter()
			.find(|ancestor| world.entity(*ancestor).contains_id(component_id))
		else {
			return Ok(None);
		};
		let registry = world.resource::<AppTypeRegistry>().read();
		let def = world
			.get_resource::<DefIds>()
			.ok_or_else(|| bevyhow!("no `DefIds`: install `CorePlugin`"))?
			.of(&registry, type_id)?;
		Self {
			target,
			def,
			type_id,
			component_id,
		}
		.xsome()
		.xok()
	}

	/// The component's fields as its entity carries them now, every layer
	/// laid.
	///
	/// ## Errors
	/// Errors where the entity no longer carries it, or it does not
	/// serialize as a map.
	pub fn fields(&self, world: &World) -> Result<Map> {
		let registry = world.resource::<AppTypeRegistry>().read();
		let reflected = registry
			.get_type_data::<ReflectComponent>(self.type_id)
			.and_then(|reflect| reflect.reflect(world.entity(self.target)))
			.ok_or_else(|| {
				bevyhow!("{} carries no `{}`", self.target, self.def)
			})?;
		reflect_value_ext::reflect_to_value(
			reflected.as_partial_reflect(),
			&registry,
		)
		.ok_or_else(|| bevyhow!("`{}` does not serialize", self.def))?
		.into_map()?
		.xok()
	}

	/// The tick the component last changed at, `None` where its entity no
	/// longer carries it.
	pub fn changed(&self, world: &World) -> Option<Tick> {
		world
			.get_entity(self.target)
			.ok()?
			.get_change_ticks_by_id(self.component_id)
			.map(|ticks| ticks.changed)
	}
}
