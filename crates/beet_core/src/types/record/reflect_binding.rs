//! Reflect-field binding: a [`FieldRef`] targeting a field of an arbitrary
//! component, bidirectionally, the generalization of the `Value`-component bind.
//!
//! A `<ExampleComponent value=$record:path>` writes the document value into `ExampleComponent.value`
//! and reads it back. The [`FieldRef`]'s synced [`Value`] is the intermediary: the
//! document sync keeps `Value` in step with the document, and this layer keeps
//! `Value` in step with a reflected component field, so the full chain is
//! `document <-> Value <-> ExampleComponent.field`.
//!
//! The bound component lives on the [`BindingTarget`]: the binding entity itself
//! by default, or another entity (eg an attribute `Value` binding to its
//! element). A [`BindingTarget::Reserved`] target re-resolves each pass to the
//! nearest self-or-ancestor carrying the named marker component (the lazy
//! reserved refs `$entity:PageRoot/`/`$entity:Router/`), staying silent until
//! the marker is reachable and forcing a read-back when it first resolves. The
//! `Value` always stays on the binding entity.
//!
//! Both directions are change-detected:
//!
//! - read (`Value` -> component): when the [`Value`] changes (the document drove
//!   it, or a local edit), reflect-write the field.
//! - write-back (component -> `Value`): when the target's component change tick
//!   fired since the last sync pass, reflect-read the field back, guarded on
//!   inequality ([`set_if_neq`](core::cmp)). Like [`ResourceFieldRef`], the
//!   ticks are compared against a manually tracked `last_run` snapshot (the
//!   sync is exclusive, so bevy does not track it for us).
//!
//! A [`ReflectSourceRef`] is the one-way counterpart, reading a component
//! field into the binding entity's [`Value`] where the sink is another
//! component field, ie `<Show when=$entity:Instance/DateRange.end>`. A
//! [`BindingTarget::Instance`] target is settled to an entity as its document
//! builds, and reads nothing until it is.
//!
//! A component a scene declares by its schema alone ([`DynamicComponents`])
//! holds a [`Value`] already, so both directions reach its field by path.
//!
//! Gated behind `serde`: the bridge between a [`Value`] and a reflected field
//! goes through reflect serde.

use crate::prelude::*;
use bevy::ecs::change_detection::Tick;
use bevy::ecs::component::ComponentId;
use bevy::ecs::reflect::ReflectComponent;

/// Binds this entity's [`Value`] to a field of a component on the [`BindingTarget`]
/// entity, by the component's [`DefId`] and a field path within it.
///
/// Co-locate with a [`FieldRef`] (which supplies the [`Value`] and the document
/// link): `(ExampleComponent::default(), FieldRef::new("path"), ReflectFieldRef::of::<ExampleComponent>("value")?)`
/// binds document field `path` to `ExampleComponent.value`, both ways. Use
/// [`with_target`](Self::with_target) to bind a component on another entity.
#[derive(Debug, Clone, PartialEq, Eq, Component, Reflect, MapEntities)]
#[reflect(Component, MapEntities)]
#[cfg_attr(feature = "serde", reflect(NeedsRuntime))]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct ReflectFieldRef {
	/// The target component's def id, which a lowering resolves from the
	/// name markup wrote, eg `ExampleComponent`.
	pub component: DefId,
	/// The field path within the component, eg `value` or `style.width`. Empty
	/// binds the whole component value.
	pub field: SmolStr,
	/// The entity carrying the bound component.
	#[entities]
	pub target: BindingTarget,
	/// Whether the [`Value`] it binds is another binding's beside it, the
	/// sink of a component field bound through an attribute entity
	/// ([`as_sink`](Self::as_sink)), rather than its own.
	#[reflect(default)]
	#[cfg_attr(feature = "serde", serde(default))]
	pub sink: bool,
}

/// A component binding follows the component in a live world, but the
/// components of an instance are fixed per instance, as its props are, and a
/// sink leaves the need to the source beside it, which it makes a full
/// runtime's: what a component does with its field is no text.
#[cfg(feature = "serde")]
impl NeedsRuntime for ReflectFieldRef {
	fn need(&self) -> RuntimeNeed {
		match (self.sink, &self.target) {
			(true, _) | (_, BindingTarget::Instance) => RuntimeNeed::NEVER,
			_ => RuntimeNeed::full(BootPolicy::Immediate),
		}
	}
	fn follows(&self) -> bool { self.sink }
}

impl ReflectFieldRef {
	/// Bind to `component`'s `field` on this entity.
	pub fn new(component: DefId, field: impl Into<SmolStr>) -> Self {
		Self {
			component,
			field: field.into(),
			target: BindingTarget::This,
			sink: false,
		}
	}

	/// Bind to `T`'s `field` on this entity, naming the component by the type
	/// rather than by a string a rename would leave behind.
	///
	/// The typed counterpart of [`new`](Self::new): the name is
	/// [`DefId::of`] `T`.
	///
	/// # Errors
	/// Errors when `T` declares no such field. A field ref naming a field that
	/// does not exist is a dead binding that syncs nothing, so it fails where it
	/// is written rather than going quiet at render.
	pub fn of<T: bevy::reflect::Typed + TypePath>(
		field: impl Into<SmolStr>,
	) -> Result<Self> {
		let field = field.into();
		reflect_value_ext::validate_field_path(T::type_info(), &field)?;
		Self::new(DefId::of::<T>(), field).xok()
	}

	/// Retarget the bound component: an entity, or a lazily resolved
	/// [`BindingTarget::Reserved`] name.
	pub fn with_target(mut self, target: impl Into<BindingTarget>) -> Self {
		self.target = target.into();
		self
	}

	/// Bind as the sink of a component field bound through an attribute
	/// entity, whose [`Value`] the source beside it supplies, so the runtime
	/// it needs is that source's.
	pub fn as_sink(mut self) -> Self {
		self.sink = true;
		self
	}

	/// Writes each binding's [`Value`] into the field it binds where its
	/// target is among `written`, entities whose components a load just
	/// replaced whole with what their scene holds, ie a scene plan showing
	/// another body, an edit or a timeline's sample, where a bound field is
	/// held as authored. So a bound field keeps its binding's value through a
	/// load, and the next sync reads that value back, never the authored one
	/// into the record. A binding not yet valued is left alone.
	pub fn restore(world: &mut World, written: &HashSet<Entity>) {
		if written.is_empty() {
			return;
		}
		let registry = world.resource::<AppTypeRegistry>().clone();
		let registry = registry.read();
		let def_ids = world.resource::<DefIds>().clone();
		let bindings = world
			.query::<(Entity, &Value, &ReflectFieldRef)>()
			.iter(world)
			.filter(|(_, value, _)| !value.is_null())
			.map(|(entity, _, binding)| (entity, binding.clone()))
			.collect::<Vec<_>>();
		for (entity, binding) in bindings {
			let Some(target) = binding
				.target
				.resolve(world, entity)
				.filter(|target| written.contains(target))
			else {
				continue;
			};
			let Some(component) = BoundComponent::resolve(
				world,
				&registry,
				&def_ids,
				&mut default(),
				&binding.component,
			) else {
				continue;
			};
			component.write(world, entity, target, &binding.field);
		}
	}
}

/// One-way component-source binding: mirrors a field of a component on the
/// [`BindingTarget`] entity into this entity's [`Value`], the component
/// counterpart of [`SourceFieldRef`].
///
/// The source half of a binding whose sink is itself a component field: a
/// tag's bound field read off another component, ie
/// `<Show when=$entity:Instance/DateRange>`, lowers to an attribute entity
/// carrying this beside the sink's [`ReflectFieldRef`], since an entity holds
/// one of each. It never writes back to the source.
#[derive(Debug, Clone, PartialEq, Eq, Component, Reflect, MapEntities)]
#[reflect(Component, MapEntities)]
#[cfg_attr(feature = "serde", reflect(NeedsRuntime))]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct ReflectSourceRef {
	/// The source component's def id.
	pub component: DefId,
	/// The field path within the component, empty for the whole component.
	pub field: SmolStr,
	/// The entity carrying the source component.
	#[entities]
	pub target: BindingTarget,
}

/// A component binding follows the component in a live world, but the
/// components of an instance are fixed per instance, as its props are.
#[cfg(feature = "serde")]
impl NeedsRuntime for ReflectSourceRef {
	fn need(&self) -> RuntimeNeed {
		match self.target {
			BindingTarget::Instance => RuntimeNeed::NEVER,
			_ => RuntimeNeed::full(BootPolicy::Immediate),
		}
	}
}

impl ReflectSourceRef {
	/// Read `component`'s `field` on `target`.
	pub fn new(
		component: DefId,
		field: impl Into<SmolStr>,
		target: impl Into<BindingTarget>,
	) -> Self {
		Self {
			component,
			field: field.into(),
			target: target.into(),
		}
	}
}

/// Mirror every [`ReflectSourceRef`]'s source field into its [`Value`]
/// where the source component changed since the last pass or its target
/// resolved anew, so the sink beside it writes the field on.
fn sync_reflect_sources(
	world: &mut World,
	registry: &bevy::reflect::TypeRegistry,
	def_ids: &DefIds,
	cache: &mut ComponentBindingCache,
	last_run: Tick,
	this_run: Tick,
) {
	let sources = world
		.query::<(Entity, &ReflectSourceRef)>()
		.iter(world)
		.map(|(entity, source)| (entity, source.clone()))
		.collect::<Vec<_>>();
	for (entity, source) in sources {
		let Some(component) = BoundComponent::resolve(
			world,
			registry,
			def_ids,
			&mut cache.ticks,
			&source.component,
		) else {
			continue;
		};
		// a descendant target found before is kept while it still holds
		let Some(target) = cache
			.source_targets
			.get(&entity)
			.copied()
			.filter(|last| source.target.still_resolves(world, entity, *last))
			.or_else(|| source.target.resolve(world, entity))
		else {
			continue;
		};
		if world.get_entity(target).is_err() {
			continue;
		}
		let resolved =
			cache.source_targets.insert(entity, target) != Some(target);
		if resolved
			|| world
				.entity(target)
				.get_change_ticks_by_id(component.id())
				.is_some_and(|ticks| ticks.is_changed(last_run, this_run))
		{
			component.read(world, entity, target, &source.field);
		}
	}
}

/// Bidirectionally sync every [`ReflectFieldRef`]'s [`Value`] with its bound
/// component field on the target entity.
///
/// An exclusive system: it reflects into arbitrary component types via the
/// [`AppTypeRegistry`], which a non-exclusive system cannot do over a dynamic
/// type. Runs in the document sync chain after the document drives [`Value`].
/// A missing component or target is silently skipped.
pub(crate) fn sync_reflect_field_bindings(world: &mut World) {
	let registry = world.resource::<AppTypeRegistry>().clone();
	let registry = registry.read();
	let def_ids = world.resource::<DefIds>().clone();
	let this_run = world.change_tick();
	world.init_resource::<ComponentBindingCache>();
	// sources first, so a sink beside one writes what it read this pass
	world.resource_scope(|world, mut cache: Mut<ComponentBindingCache>| {
		cache
			.source_targets
			.retain(|entity, _| world.get_entity(*entity).is_ok());
		let last_run = cache.ticks.last_run;
		sync_reflect_sources(
			world, &registry, &def_ids, &mut cache, last_run, this_run,
		);
	});
	// collect the bindings and each Value's change state this pass.
	let bindings = world
		.query::<(Entity, Ref<Value>, &ReflectFieldRef)>()
		.iter(world)
		.map(|(entity, value, binding)| {
			// a freshly spawned Null Value carries no signal, let the component seed it.
			let value_changed =
				value.is_changed() && !(value.is_added() && value.is_null());
			(entity, value_changed, value.is_added(), binding.clone())
		})
		.collect::<Vec<_>>();
	if bindings.is_empty() {
		world.resource_mut::<ComponentBindingCache>().ticks.last_run = this_run;
		return;
	}
	world.resource_scope(|world, mut cache: Mut<ComponentBindingCache>| {
		let last_run = cache.ticks.last_run;
		cache.ticks.last_run = this_run;
		// bindings live in page trees that come and go (one per terminal session),
		// so entries keyed by a despawned binding outlive it unless dropped here.
		cache
			.reserved_targets
			.retain(|entity, _| world.get_entity(*entity).is_ok());
		for (entity, value_changed, value_added, binding) in bindings {
			let Some(component) = BoundComponent::resolve(
				world,
				&registry,
				&def_ids,
				&mut cache.ticks,
				&binding.component,
			) else {
				continue;
			};
			// silently skipped until a lazy reserved target resolves, a
			// descendant target found before kept while it still holds
			let Some(target) = cache
				.reserved_targets
				.get(&entity)
				.copied()
				.filter(|last| {
					binding.target.still_resolves(world, entity, *last)
				})
				.or_else(|| binding.target.resolve(world, entity))
			else {
				continue;
			};
			if world.get_entity(target).is_err() {
				continue;
			}
			// a reserved target resolving for the first time (or to a new
			// entity, eg a reparent) forces a read-back: the component's change
			// tick may have fired long before the marker became reachable.
			let target_resolved = matches!(
				binding.target,
				BindingTarget::Reserved(_) | BindingTarget::Descendant { .. }
			) && cache
				.reserved_targets
				.insert(entity, target)
				!= Some(target);
			if value_changed {
				// read direction: the Value (document-driven or edited) writes the field.
				component.write(world, entity, target, &binding.field);
			} else if value_added
				|| target_resolved
				|| world
					.entity(target)
					.get_change_ticks_by_id(component.id())
					.is_some_and(|ticks| ticks.is_changed(last_run, this_run))
			{
				// write-back: only when the component change tick fired (or first sync).
				component.read(world, entity, target, &binding.field);
			}
		}
	});
}

/// The component-binding sync cache: the shared
/// [`BindingTickCache`](reflect_value_ext::BindingTickCache) plus the last
/// resolved entity per lazy [`BindingTarget::Reserved`] binding and per
/// [`ReflectSourceRef`], whose change forces a read.
#[derive(Default, Resource)]
struct ComponentBindingCache {
	ticks: reflect_value_ext::BindingTickCache,
	reserved_targets: HashMap<Entity, Entity>,
	/// The last resolved target per [`ReflectSourceRef`], whose change forces
	/// a read.
	source_targets: HashMap<Entity, Entity>,
}

/// The component a binding reads and writes, by what holds its fields.
enum BoundComponent<'a> {
	/// A rust type, reached by reflection.
	Reflected(&'a ReflectComponent, ComponentId),
	/// A type declared by its schema alone, a [`Value`].
	Dynamic(ComponentId),
}

impl<'a> BoundComponent<'a> {
	/// The component `def` names, `None` until the world has one: a
	/// registered type with its [`ComponentId`] cached, else a
	/// [`DynamicComponents`] name.
	fn resolve(
		world: &World,
		registry: &'a bevy::reflect::TypeRegistry,
		def_ids: &DefIds,
		cache: &mut reflect_value_ext::BindingTickCache,
		def: &DefId,
	) -> Option<Self> {
		match reflect_value_ext::registration(world, registry, def_ids, def) {
			Some(registration) => Self::Reflected(
				registration.data::<ReflectComponent>()?,
				cache.component_id(world, registration.type_id())?,
			),
			None => Self::Dynamic(DynamicComponents::get(world, def.as_str())?),
		}
		.xsome()
	}

	fn id(&self) -> ComponentId {
		match self {
			Self::Reflected(_, id) | Self::Dynamic(id) => *id,
		}
	}

	/// Read `field` of the component on `target` into the [`Value`] of
	/// `value_entity`, left alone where they already agree.
	fn read(
		&self,
		world: &mut World,
		value_entity: Entity,
		target: Entity,
		field: &str,
	) {
		match self {
			Self::Reflected(component, _) => {
				reflect_value_ext::read_field_into_value(
					world,
					value_entity,
					target,
					&reflect_value_ext::field_access(field),
					component,
				)
			}
			Self::Dynamic(id) => {
				let Some(found) =
					DynamicComponents::value(world, world.entity(target), *id)
						.and_then(|value| {
							value.get_path(&FieldPath::parse(field)).cloned()
						})
				else {
					return;
				};
				if let Some(mut value) =
					world.entity_mut(value_entity).get_mut::<Value>()
				{
					value.set_if_neq(found);
				}
			}
		}
	}

	/// Write the [`Value`] of `value_entity` to `field` of the component on
	/// `target`, one the component's declared schema refuses raised.
	fn write(
		&self,
		world: &mut World,
		value_entity: Entity,
		target: Entity,
		field: &str,
	) {
		match self {
			Self::Reflected(component, _) => {
				reflect_value_ext::write_field_from_value(
					world,
					value_entity,
					target,
					&reflect_value_ext::field_access(field),
					component,
				)
			}
			Self::Dynamic(id) => {
				let Some(value) = world.get::<Value>(value_entity).cloned()
				else {
					return;
				};
				let Some(mut component) =
					DynamicComponents::value(world, world.entity(target), *id)
						.cloned()
				else {
					return;
				};
				if let Err(err) = component
					.set_path(&FieldPath::parse(field), value)
					.and_then(|()| {
						DynamicComponents::set_value(
							world, target, *id, component,
						)
					}) {
					world.handle_command_error::<Value>(err);
				}
			}
		}
	}
}

#[cfg(test)]
mod test {
	use super::*;

	#[derive(Component, Reflect, Default, Clone, PartialEq, Debug)]
	#[reflect(Component, Default)]
	struct Dial {
		value: i64,
	}

	/// A world with the document plugin plus a registered `Dial`.
	fn world() -> World {
		let mut world = RecordPlugin::world();
		world
			.resource_mut::<AppTypeRegistry>()
			.write()
			.register::<Dial>();
		world
	}

	/// The typed constructor names the component by its type and validates the
	/// field, so a rename follows the symbol and a dead binding is loud.
	#[crate::test]
	fn of_validates_the_field() {
		ReflectFieldRef::of::<Dial>("value")
			.unwrap()
			.component
			.xpect_eq(DefId::of::<Dial>());
		// the empty path binds the whole component
		ReflectFieldRef::of::<Dial>("").unwrap();
		ReflectFieldRef::of::<Dial>("nope")
			.unwrap_err()
			.to_string()
			.xpect_contains("declares no field `nope`");
	}

	#[crate::test]
	fn document_writes_component_field() {
		let mut world = world();
		let doc = world.spawn(Record::inline(value!({ "level": 7i64 }))).id();
		// bind document `level` -> Dial.value via the co-located FieldRef Value.
		world.spawn((
			ChildOf(doc),
			Dial::default(),
			Value::default(),
			FieldRef::new("level"),
			ReflectFieldRef::of::<Dial>("value").unwrap(),
		));
		world.update_local();

		let dial = world.query_once::<&Dial>()[0].clone();
		dial.value.xpect_eq(7);
	}

	/// A component only an insert changes is inserted again, its observers
	/// hearing each change and nothing else.
	#[crate::test]
	fn document_replaces_an_immutable_component() {
		#[derive(Component, Reflect, Default, Clone, PartialEq, Debug)]
		#[component(immutable)]
		#[reflect(Component, Default)]
		struct Plate {
			text: SmolStr,
			size: i64,
		}
		#[derive(Resource, Default)]
		struct Inserts(usize);

		let mut world = world();
		world
			.resource_mut::<AppTypeRegistry>()
			.write()
			.register::<Plate>();
		world.init_resource::<Inserts>();
		world.add_observer(
			|_: On<Insert<Plate>>, mut inserts: ResMut<Inserts>| inserts.0 += 1,
		);
		let doc = world.spawn(Record::inline(value!({ "name": "beet" }))).id();
		world.spawn((
			ChildOf(doc),
			Plate {
				text: default(),
				size: 3,
			},
			Value::default(),
			FieldRef::new("name"),
			ReflectFieldRef::of::<Plate>("text").unwrap(),
		));
		world.update_local();
		world.update_local();
		world.query_once::<&Plate>()[0].clone().xpect_eq(Plate {
			text: "beet".into(),
			size: 3,
		});
		world.resource::<Inserts>().0.xpect_eq(2);
	}

	#[crate::test]
	fn component_field_writes_back_to_document() {
		let mut world = world();
		let doc = world.spawn(Record::inline(value!({ "level": 0i64 }))).id();
		let entity = world
			.spawn((
				ChildOf(doc),
				Dial::default(),
				Value::default(),
				FieldRef::new("level"),
				ReflectFieldRef::of::<Dial>("value").unwrap(),
			))
			.id();
		// settle the initial document -> component sync.
		world.update_local();
		world.update_local();

		// edit the component directly; the write-back reaches the document.
		world.entity_mut(entity).get_mut::<Dial>().unwrap().value = 42;
		world.update_local();
		world.update_local();

		world
			.entity(doc)
			.get::<Record>()
			.unwrap()
			.read_field::<i64>(&[FieldSegment::key("level")])
			.unwrap()
			.xpect_eq(42);
	}

	#[crate::test]
	fn cross_entity_syncs_both_directions() {
		let mut world = world();
		let target = world.spawn(Dial::default()).id();
		// Value on the binding entity, component on the target entity.
		let entity = world
			.spawn((
				Value::Int(7),
				ReflectFieldRef::of::<Dial>("value")
					.unwrap()
					.with_target(target),
			))
			.id();
		world.update_local();

		world
			.entity(target)
			.get::<Dial>()
			.unwrap()
			.value
			.xpect_eq(7);

		// edit the target's component; the write-back reaches the binding Value.
		world.entity_mut(target).get_mut::<Dial>().unwrap().value = 42;
		world.update_local();

		world
			.entity(entity)
			.get::<Value>()
			.unwrap()
			.clone()
			.xpect_eq(Value::Int(42));
	}

	#[crate::test]
	fn unchanged_component_skips_read_back() {
		let mut world = world();
		let target = world.spawn(Dial { value: 5 }).id();
		let entity = world
			.spawn((
				Value::default(),
				ReflectFieldRef::of::<Dial>("value")
					.unwrap()
					.with_target(target),
			))
			.id();
		// settle the initial component -> Value sync.
		world.update_local();
		world.update_local();

		world
			.entity(entity)
			.get::<Value>()
			.unwrap()
			.clone()
			.xpect_eq(Value::Int(5));

		// diverge the Value without marking it changed: a tick-gated sync leaves
		// it alone, an ungated one would reflect-read the component back over it.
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

		// a real component change resumes the read-back.
		world.entity_mut(target).get_mut::<Dial>().unwrap().value = 6;
		world.update_local();

		world
			.entity(entity)
			.get::<Value>()
			.unwrap()
			.clone()
			.xpect_eq(Value::Int(6));
	}

	#[crate::test]
	fn missing_component_is_silent() {
		let mut world = world();
		// `Dial` exists in the world but not on the target.
		world.spawn(Dial::default());
		let target = world.spawn_empty().id();
		let entity = world
			.spawn((
				Value::default(),
				ReflectFieldRef::of::<Dial>("value")
					.unwrap()
					.with_target(target),
			))
			.id();
		// an entirely unknown component type is also silent.
		// a name with no type behind it stays stringly, and stays silent
		world.spawn((
			Value::default(),
			ReflectFieldRef::new(def_id!("org.beet.core#nope"), "field"),
		));
		world.update_local();

		world
			.entity(entity)
			.get::<Value>()
			.unwrap()
			.clone()
			.xpect_eq(Value::Null);
	}

	/// An unreflected marker: the reserved resolution falls back to the
	/// component-info scan by short name.
	#[derive(Component)]
	struct Marker;

	#[crate::test]
	fn reserved_target_resolves_nearest_marker_ancestor() {
		let mut world = world();
		let marked = world.spawn((Marker, Dial { value: 3 })).id();
		let mid = world.spawn(ChildOf(marked)).id();
		let entity = world
			.spawn((
				ChildOf(mid),
				Value::default(),
				ReflectFieldRef::of::<Dial>("value")
					.unwrap()
					.with_target(BindingTarget::Reserved("Marker".into())),
			))
			.id();
		world.update_local();

		world
			.entity(entity)
			.get::<Value>()
			.unwrap()
			.clone()
			.xpect_eq(Value::Int(3));

		// reactive both ways: a component edit reaches the Value...
		world.entity_mut(marked).get_mut::<Dial>().unwrap().value = 6;
		world.update_local();
		world
			.entity(entity)
			.get::<Value>()
			.unwrap()
			.clone()
			.xpect_eq(Value::Int(6));

		// ...and a Value edit reaches the marker's component.
		*world.entity_mut(entity).get_mut::<Value>().unwrap() = Value::Int(11);
		world.update_local();
		world
			.entity(marked)
			.get::<Dial>()
			.unwrap()
			.value
			.xpect_eq(11);
	}

	/// Regression: a despawned binding's cached target goes with it. Bindings live
	/// in page trees that come and go (one per terminal session), so a cache keyed
	/// by binding entity grows an entry for every page ever built.
	#[crate::test]
	fn despawned_binding_drops_its_cached_target() {
		let mut world = world();
		let marked = world.spawn((Marker, Dial { value: 3 })).id();
		let binding = |marked| {
			(
				ChildOf(marked),
				Value::default(),
				ReflectFieldRef::of::<Dial>("value")
					.unwrap()
					.with_target(BindingTarget::Reserved("Marker".into())),
			)
		};
		let entity = world.spawn(binding(marked)).id();
		// a second binding outlives the first: the sync skips a world with no
		// bindings at all, so something must keep it running (as a live world
		// does).
		world.spawn(binding(marked));
		world.update_local();
		let cached = |world: &World| {
			world
				.resource::<ComponentBindingCache>()
				.reserved_targets
				.len()
		};
		cached(&world).xpect_eq(2);

		world.entity_mut(entity).despawn();
		world.update_local();

		cached(&world).xpect_eq(1);
	}

	#[crate::test]
	fn reserved_target_silent_until_marker_attaches() {
		let mut world = world();
		// the binding spawns detached: no marker in its ancestry yet.
		let entity = world
			.spawn((
				Value::default(),
				ReflectFieldRef::of::<Dial>("value")
					.unwrap()
					.with_target(BindingTarget::Reserved("Marker".into())),
			))
			.id();
		// register Marker's component id (the world has never seen one).
		world.register_component::<Marker>();
		world.update_local();
		world.update_local();
		world
			.entity(entity)
			.get::<Value>()
			.unwrap()
			.clone()
			.xpect_eq(Value::Null);

		// attaching beneath a marker picks the binding up, even though the
		// component's change tick fired before the marker was reachable.
		let marked = world.spawn((Marker, Dial { value: 9 })).id();
		world.update_local();
		world.entity_mut(entity).insert(ChildOf(marked));
		world.update_local();
		world
			.entity(entity)
			.get::<Value>()
			.unwrap()
			.clone()
			.xpect_eq(Value::Int(9));
	}

	#[crate::test]
	fn target_entity_is_scene_mappable() {
		let mut world = world();
		// the registration carries the entity-mapping type data for scene loads.
		world
			.resource::<AppTypeRegistry>()
			.read()
			.get(core::any::TypeId::of::<ReflectFieldRef>())
			.unwrap()
			.data::<ReflectMapEntities>()
			.is_some()
			.xpect_true();

		// mapping remaps the Entity target variant.
		let old_target = world.spawn_empty().id();
		let new_target = world.spawn_empty().id();
		let mut binding = ReflectFieldRef::of::<Dial>("value")
			.unwrap()
			.with_target(old_target);
		let mut mapping = <bevy::ecs::entity::EntityHashMap<Entity>>::default();
		mapping.insert(old_target, new_target);
		binding.map_entities(&mut mapping);
		binding.target.xpect_eq(BindingTarget::Entity(new_target));
	}

	/// A component declared by its schema alone binds as a rust one does, a
	/// value its schema refuses leaving what was there.
	#[crate::test]
	fn binds_a_declared_component() {
		let mut world = world();
		let gauge = DynamicComponents::register(
			&mut world,
			"org.beetmania.farm#gauge",
			ValueSchema::from_json(
				r#"{"type": "object", "properties": {"level": {"type": "integer"}}}"#,
			)
			.unwrap(),
		)
		.unwrap();
		let doc = world.spawn(Record::inline(value!({ "level": 7i64 }))).id();
		let mut bound = world.spawn((
			ChildOf(doc),
			Value::default(),
			FieldRef::new("level"),
			ReflectFieldRef::new(def_id!("org.beetmania.farm#gauge"), "level"),
		));
		DynamicComponents::insert_value(
			&mut bound,
			gauge,
			value!({ "level": 0i64 }),
		);
		let bound = bound.id();
		world.update_local();
		DynamicComponents::value(&world, world.entity(bound), gauge)
			.unwrap()
			.xpect_eq(value!({ "level": 7i64 }));
		DynamicComponents::set_value(
			&mut world,
			bound,
			gauge,
			value!({ "level": "high" }),
		)
		.unwrap_err();
		DynamicComponents::value(&world, world.entity(bound), gauge)
			.unwrap()
			.xpect_eq(value!({ "level": 7i64 }));
	}
}
