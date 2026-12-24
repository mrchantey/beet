//! [`ReflectRelationship`]: a [`Relationship`] as the type registry sees it.
use crate::prelude::*;
use bevy::ecs::relationship::Relationship;
use bevy::ecs::relationship::RelationshipTarget;
use bevy_reflect::CreateTypeData;

/// Reflect type data of a [`Relationship`] component, for a reader holding
/// only its type, ie a scene body's resolver removing an entity with every
/// entity its removal takes, or a picture drawing the relationships a
/// document names.
///
/// Declared once where the type is:
///
/// ```
/// # use beet_core::prelude::*;
/// # use bevy::reflect::TypeRegistry;
/// #[derive(Component, Reflect)]
/// #[reflect(Component, Relationship)]
/// #[relationship(relationship_target = Leaves)]
/// struct LeafOf(Entity);
///
/// #[derive(Component)]
/// #[relationship_target(relationship = LeafOf, linked_spawn)]
/// struct Leaves(Vec<Entity>);
///
/// let mut types = TypeRegistry::new();
/// types.register::<LeafOf>();
/// let leaf_of = types
/// 	.get_type_data::<ReflectRelationship>(core::any::TypeId::of::<LeafOf>())
/// 	.unwrap();
/// leaf_of.linked_spawn().xpect_true();
///
/// let mut world = World::new();
/// let branch = world.spawn_empty().id();
/// let leaf = world.spawn(LeafOf(branch)).id();
/// leaf_of.target(world.entity(leaf)).xpect_eq(Some(branch));
/// leaf_of.target(world.entity(branch)).xpect_none();
/// ```
///
/// A foreign type is marked at registration instead, as [`CorePlugin`] does
/// for [`ChildOf`]: `app.register_type_data::<ChildOf, ReflectRelationship>()`.
#[derive(Debug, Clone, Copy)]
pub struct ReflectRelationship {
	linked_spawn: bool,
	target: fn(EntityRef) -> Option<Entity>,
}

impl ReflectRelationship {
	/// Whether removing the target removes every entity related to it, as
	/// [`RelationshipTarget::LINKED_SPAWN`]: a child with its parent, an
	/// attribute with its element.
	pub fn linked_spawn(&self) -> bool { self.linked_spawn }

	/// The entity `source` is related to, `None` where it holds no such
	/// relationship.
	pub fn target(&self, source: EntityRef) -> Option<Entity> {
		(self.target)(source)
	}
}

impl<T: Relationship> CreateTypeData<T> for ReflectRelationship {
	fn create_type_data(_input: ()) -> Self {
		Self {
			linked_spawn:
				<T::RelationshipTarget as RelationshipTarget>::LINKED_SPAWN,
			target: |source| source.get::<T>().map(Relationship::get),
		}
	}
}
