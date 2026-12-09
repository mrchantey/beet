//! Resource-field binding: binds a co-located [`Value`] to a field of a
//! reflected resource, the resource counterpart of [`ReflectFieldRef`].
//!
//! A `{@res:PackageConfig.title}` keeps the binding entity's [`Value`] in step
//! with `PackageConfig.title`, both ways:
//!
//! - read (`Value` -> resource): when the [`Value`] changes, reflect-write the
//!   resource field.
//! - write-back (resource -> `Value`): when the resource's change tick fired
//!   since the last sync pass, reflect-read the field back, guarded on
//!   inequality ([`set_if_neq`](core::cmp)).
//!
//! Unlike the same-entity component bind, the write-back is gated on real
//! change detection: the resource's [`ComponentId`] ticks are compared against
//! a manually tracked `last_run` snapshot (the sync is exclusive, so bevy does
//! not track it for us), and the reflect-serde read only runs for
//! actually-changed resources.
//!
//! Gated behind `serde` like [`ReflectFieldRef`]: the `Value`-field bridge goes
//! through reflect serde.

use crate::prelude::*;
use bevy::ecs::component::ComponentId;
use bevy::ecs::reflect::ReflectComponent;
use bevy::ecs::reflect::ReflectResource;

/// Binds this entity's [`Value`] to a field of a reflected resource, by the
/// resource's [`DefId`] and a field path within it.
///
/// Standalone `(Value::default(), ResourceFieldRef::of::<Theme>("contrast")?)`
/// mirrors the resource field into the [`Value`]; co-locate a [`FieldRef`] to
/// also link it to a document field, chaining `resource <-> Value <-> document`.
#[derive(Debug, Clone, PartialEq, Eq, Component, Reflect)]
#[reflect(Component)]
#[cfg_attr(feature = "serde", reflect(NeedsRuntime))]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct ResourceFieldRef {
	/// The target resource's def id, which a lowering resolves from the name
	/// markup wrote, eg `PackageConfig`.
	pub resource: DefId,
	/// The field path within the resource, eg `title` or `style.width`. Empty
	/// binds the whole resource value.
	pub field: SmolStr,
}

/// A resource binding follows the resource in a live world.
#[cfg(feature = "serde")]
impl NeedsRuntime for ResourceFieldRef {}

impl ResourceFieldRef {
	/// Bind to `resource`'s `field`.
	pub fn new(resource: DefId, field: impl Into<SmolStr>) -> Self {
		Self {
			resource,
			field: field.into(),
		}
	}

	/// Bind to `T`'s `field`, naming the resource by the type itself, so a
	/// rename follows and a misspelt field fails here rather than syncing
	/// nothing.
	///
	/// # Errors
	/// Errors when `field` is not a field path of `T`.
	pub fn of<T: bevy::reflect::Typed + TypePath>(
		field: impl Into<SmolStr>,
	) -> Result<Self> {
		let field = field.into();
		reflect_value_ext::validate_field_path(T::type_info(), &field)?;
		Self::new(DefId::of::<T>(), field).xok()
	}

	/// The `GetPath` access string for the bound field, ie `.field.path` (empty
	/// for the whole resource).
	fn access(&self) -> String { reflect_value_ext::field_access(&self.field) }
}

/// Bidirectionally sync every [`ResourceFieldRef`]'s [`Value`] with its bound
/// resource field.
///
/// An exclusive system, like [`sync_reflect_field_bindings`]: it reflects into
/// arbitrary resource types via the [`AppTypeRegistry`]. Runs in the document
/// sync chain after the document drives [`Value`]. A missing or unregistered
/// resource is silently skipped, like a missing component.
pub(crate) fn sync_resource_field_bindings(world: &mut World) {
	// collect the bindings and each Value's change state this pass.
	let bindings = world
		.query::<(Entity, Ref<Value>, &ResourceFieldRef)>()
		.iter(world)
		.map(|(entity, value, binding)| {
			// a freshly spawned Null Value carries no signal, let the resource seed it.
			let value_changed =
				value.is_changed() && !(value.is_added() && value.is_null());
			(entity, value_changed, value.is_added(), binding.clone())
		})
		.collect::<Vec<_>>();
	if bindings.is_empty() {
		return;
	}
	let registry = world.resource::<AppTypeRegistry>().clone();
	let registry = registry.read();
	let def_ids = world.resource::<DefIds>().clone();
	let this_run = world.change_tick();
	world.init_resource::<ResourceBindingCache>();
	world.resource_scope(|world, mut cache: Mut<ResourceBindingCache>| {
		let last_run = cache.last_run;
		cache.last_run = this_run;
		for (entity, value_changed, value_added, binding) in bindings {
			let Some((reflect_component, component_id)) = resolve_resource(
				world,
				&registry,
				&def_ids,
				cache.as_mut(),
				&binding.resource,
			) else {
				continue;
			};
			let Some(resource_entity) =
				world.resource_entities().get(component_id)
			else {
				continue;
			};
			let access = binding.access();
			if value_changed {
				// read direction: the Value (document-driven or edited) writes the field.
				reflect_value_ext::write_field_from_value(
					world,
					entity,
					resource_entity,
					&access,
					reflect_component,
				);
			} else if value_added
				|| world
					.get_resource_change_ticks_by_id(component_id)
					.is_some_and(|ticks| ticks.is_changed(last_run, this_run))
			{
				// write-back: only when the resource change tick fired (or first sync).
				reflect_value_ext::read_field_into_value(
					world,
					entity,
					resource_entity,
					&access,
					reflect_component,
				);
			}
		}
	});
}

/// The [`BindingTickCache`](reflect_value_ext::BindingTickCache) for resource
/// bindings, so the tick-gated write-back avoids repeated lookups.
#[derive(Default, Resource, Deref, DerefMut)]
struct ResourceBindingCache(reflect_value_ext::BindingTickCache);

/// Resolve a resource's def id to its backing [`ReflectComponent`]
/// (resources are entity-backed components) and [`ComponentId`], caching the
/// id.
fn resolve_resource<'a>(
	world: &World,
	registry: &'a bevy::reflect::TypeRegistry,
	def_ids: &DefIds,
	cache: &mut ResourceBindingCache,
	resource: &DefId,
) -> Option<(&'a ReflectComponent, ComponentId)> {
	let registration =
		reflect_value_ext::registration(world, registry, def_ids, resource)?;
	// require ReflectResource so a plain component cannot be bound as a resource.
	registration.data::<ReflectResource>()?;
	let reflect_component = registration.data::<ReflectComponent>()?;
	let component_id = cache.component_id(world, registration.type_id())?;
	Some((reflect_component, component_id))
}

#[cfg(test)]
mod test {
	use super::*;

	#[derive(Resource, Reflect, Default, Clone, PartialEq, Debug)]
	#[reflect(Resource, Default)]
	struct Theme {
		contrast: i64,
	}

	/// A world with the document plugin plus a registered `Theme`.
	fn world() -> World {
		let mut world = DocumentPlugin::world();
		world
			.resource_mut::<AppTypeRegistry>()
			.write()
			.register::<Theme>();
		world
	}

	#[crate::test]
	fn seeds_value_from_resource() {
		let mut world = world();
		world.insert_resource(Theme { contrast: 5 });
		let entity = world
			.spawn((
				Value::default(),
				ResourceFieldRef::of::<Theme>("contrast").unwrap(),
			))
			.id();
		world.update_local();

		world
			.entity(entity)
			.get::<Value>()
			.unwrap()
			.clone()
			.xpect_eq(Value::Int(5));
	}

	#[crate::test]
	fn document_writes_resource_field() {
		let mut world = world();
		world.insert_resource(Theme::default());
		let doc = world.spawn(Document::new(value!({ "level": 7i64 }))).id();
		// bind document `level` -> Theme.contrast via the co-located FieldRef Value.
		world.spawn((
			ChildOf(doc),
			Value::default(),
			FieldRef::new("level"),
			ResourceFieldRef::of::<Theme>("contrast").unwrap(),
		));
		world.update_local();

		world.resource::<Theme>().contrast.xpect_eq(7);
	}

	#[crate::test]
	fn resource_field_writes_back_to_document() {
		let mut world = world();
		world.insert_resource(Theme::default());
		let doc = world.spawn(Document::new(value!({ "level": 0i64 }))).id();
		world.spawn((
			ChildOf(doc),
			Value::default(),
			FieldRef::new("level"),
			ResourceFieldRef::of::<Theme>("contrast").unwrap(),
		));
		// settle the initial document -> resource sync.
		world.update_local();
		world.update_local();

		// edit the resource directly; the write-back reaches the document.
		world.resource_mut::<Theme>().contrast = 42;
		world.update_local();
		world.update_local();

		world
			.entity(doc)
			.get::<Document>()
			.unwrap()
			.get_field::<i64>(&[FieldSegment::key("level")])
			.unwrap()
			.xpect_eq(42);
	}

	#[crate::test]
	fn unchanged_resource_skips_read_back() {
		let mut world = world();
		world.insert_resource(Theme { contrast: 5 });
		let entity = world
			.spawn((
				Value::default(),
				ResourceFieldRef::of::<Theme>("contrast").unwrap(),
			))
			.id();
		// settle the initial resource -> Value sync.
		world.update_local();
		world.update_local();

		// diverge the Value without marking it changed: a tick-gated sync leaves
		// it alone, an ungated one would reflect-read the resource back over it.
		*world
			.entity_mut(entity)
			.get_mut::<Value>()
			.unwrap()
			.bypass_change_detection() = Value::Int(99);
		world.update_local();

		world
			.entity(entity)
			.get::<Value>()
			.unwrap()
			.clone()
			.xpect_eq(Value::Int(99));

		// a real resource change resumes the read-back.
		world.resource_mut::<Theme>().contrast = 6;
		world.update_local();

		world
			.entity(entity)
			.get::<Value>()
			.unwrap()
			.clone()
			.xpect_eq(Value::Int(6));
	}

	#[crate::test]
	fn missing_resource_is_silent() {
		let mut world = world();
		// `Theme` registered but never inserted, plus an entirely unknown type.
		let entity = world
			.spawn((
				Value::default(),
				ResourceFieldRef::of::<Theme>("contrast").unwrap(),
			))
			.id();
		world.spawn((
			Value::default(),
			ResourceFieldRef::new(def_id!("org.beet.core#nope"), "field"),
		));
		world.update_local();

		world
			.entity(entity)
			.get::<Value>()
			.unwrap()
			.clone()
			.xpect_eq(Value::Null);
	}
}
