//! [`ReflectRelationship`]: a [`Relationship`] as the type registry sees it.
use crate::prelude::*;
use bevy::ecs::relationship::Relationship;
use bevy::ecs::relationship::RelationshipTarget;
use bevy_reflect::CreateTypeData;

/// Reflect type data of a [`Relationship`] component, for a reader holding
/// only its type, ie a scene body's resolver removing an entity with every
/// entity its removal takes.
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
/// types
/// 	.get_type_data::<ReflectRelationship>(core::any::TypeId::of::<LeafOf>())
/// 	.unwrap()
/// 	.linked_spawn()
/// 	.xpect_true();
/// ```
///
/// A foreign type is marked at registration instead, as [`CorePlugin`] does
/// for [`ChildOf`]: `app.register_type_data::<ChildOf, ReflectRelationship>()`.
#[derive(Debug, Clone, Copy)]
pub struct ReflectRelationship {
	linked_spawn: bool,
}

impl ReflectRelationship {
	/// Whether removing the target removes every entity related to it, as
	/// [`RelationshipTarget::LINKED_SPAWN`]: a child with its parent, an
	/// attribute with its element.
	pub fn linked_spawn(&self) -> bool { self.linked_spawn }
}

impl<T: Relationship> CreateTypeData<T> for ReflectRelationship {
	fn create_type_data(_input: ()) -> Self {
		Self {
			linked_spawn:
				<T::RelationshipTarget as RelationshipTarget>::LINKED_SPAWN,
		}
	}
}
