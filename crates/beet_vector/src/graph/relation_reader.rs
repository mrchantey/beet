//! [`Reach`] and [`Relation`], which entities a figure draws and what relates
//! them.
use crate::prelude::*;
use bevy::ecs::component::ComponentId;
use bevy::ecs::world::EntityRef;

/// A relationship drawn as a link.
pub(super) struct Relation {
	pub id: ComponentId,
	pub reflect: ReflectRelationship,
	/// Its name in words, a link's kind where no field says it.
	pub words: SmolStr,
}

/// The trees a figure reads: its own and each its lookups pass through, so a
/// page built for a request draws what its router holds.
pub(super) struct Reach(Vec<Entity>);

/// Reads a field that need not be named off an entity that need not hold it.
pub(super) trait ReadText {
	/// What is read of `entity` as text, `None` for nothing written.
	fn text(&self, world: &World, entity: EntityRef) -> Option<SmolStr>;
}

impl ReadText for ComponentReader {
	fn text(&self, world: &World, entity: EntityRef) -> Option<SmolStr> {
		let text = self.read(world, entity)?.to_string();
		let text = text.trim();
		(!text.is_empty()).then(|| text.into())
	}
}

impl ReadText for Option<ComponentReader> {
	fn text(&self, world: &World, entity: EntityRef) -> Option<SmolStr> {
		self.as_ref()?.text(world, entity)
	}
}

/// The first of them that says anything.
impl ReadText for Vec<ComponentReader> {
	fn text(&self, world: &World, entity: EntityRef) -> Option<SmolStr> {
		self.iter().find_map(|reader| reader.text(world, entity))
	}
}

impl Relation {
	/// The relationship `name` names.
	pub fn new(world: &mut World, name: &str) -> Result<Self> {
		let types = world.resource::<AppTypeRegistry>().clone();
		let registry = types.read();
		let registration = ReflectName::new(name)
			.carried_registration(&registry)
			.ok_or_else(|| {
				bevyhow!("`{name}` names a relationship nothing registers")
			})?;
		let (Some(component), Some(reflect)) = (
			registration.data::<ReflectComponent>(),
			registration.data::<ReflectRelationship>(),
		) else {
			bevybail!(
				"`{name}` is no relationship, or its type does not reflect as \
				 one: `#[reflect(Component, Relationship)]`"
			);
		};
		Self {
			id: component.register_component(world),
			reflect: reflect.clone(),
			words: field_name_ext::words(&ReflectName::new(name).short()),
		}
		.xok()
	}
}

impl Reach {
	/// What `view` reaches.
	pub fn of(world: &World, view: Entity) -> Self {
		Self(AncestorQuery::world_lineage(world, view))
	}

	/// Whether `entity` is in one of the trees read: beneath an entity the
	/// view's own lookups pass through, never beneath another page's.
	pub fn holds(&self, world: &World, entity: Entity) -> bool {
		let mut current = Some(entity);
		while let Some(entity) = current {
			if self.0.contains(&entity) {
				return true;
			}
			current = world.get::<ChildOf>(entity).map(ChildOf::parent);
		}
		false
	}

	/// Every entity of `world` holding `id`.
	pub fn holding(world: &mut World, id: ComponentId) -> Vec<Entity> {
		QueryBuilder::<Entity>::new(world)
			.with_id(id)
			.build()
			.iter(world)
			.collect()
	}

	/// The entity of `index` that `end` is, or is a part of.
	pub fn part_of(
		world: &World,
		end: Entity,
		index: &HashMap<Entity, usize>,
	) -> Option<usize> {
		let mut current = Some(end);
		while let Some(entity) = current {
			if let Some(held) = index.get(&entity) {
				return Some(*held);
			}
			current = world.get::<ChildOf>(entity).map(ChildOf::parent);
		}
		None
	}
}
