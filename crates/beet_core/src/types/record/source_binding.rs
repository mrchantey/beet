//! One-way document-source binding: mirrors a field of another document into
//! this entity's [`Value`], the source half of a props binding chain.
//!
//! A binding-valued prop (`props={title:$record:field}`) lowers to a binding entity
//! carrying `(Value, SourceFieldRef, FieldRef)`: this component pulls the
//! caller's record field into the [`Value`], and the co-located [`FieldRef`]
//! syncs the `Value` with the instance's props, so the full chain is
//! `source field -> Value <-> props.title -> body bindings`. The record sync
//! handles the fan-out from the store to the body.
//!
//! Unlike [`FieldRef`] this binding never writes back to the source record,
//! and an entity carries at most one [`FieldRef`], which is what makes the
//! co-location possible: the `FieldRef` slot stays free for the sink.

use crate::prelude::*;
use bevy::ecs::component::ComponentId;
use bevy::platform::sync::atomic::AtomicBool;
use bevy::platform::sync::atomic::Ordering;

/// The entity a binding resolves against, mirroring [`RecordPath`] naming.
///
/// Shared by [`SourceFieldRef`] (the record resolution subject) and
/// [`ReflectFieldRef`](crate::prelude::ReflectFieldRef) (the bound component's
/// entity).
#[derive(Debug, Default, Clone, PartialEq, Eq, Reflect, MapEntities)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum BindingTarget {
	/// The binding entity itself.
	#[default]
	This,
	/// A specific entity, eg the element an attribute `Value` binds to.
	Entity(#[entities] Entity),
	/// A lazily resolved target: the nearest self-or-ancestor entity carrying
	/// the component named by this short type path, re-resolved each sync pass.
	///
	/// Produced by the lazy reserved BSX places (`$entity:PageRoot/`,
	/// `$entity:Router/`), whose marker entities may not exist or be attached at
	/// build time. Unresolvable targets are silently skipped until the marker
	/// appears in the ancestry.
	Reserved(SmolStr),
	/// The nearest self-or-ancestor entity carrying `ancestor`, as
	/// [`Self::Reserved`], then down through each of `steps` to the one
	/// descendant carrying it, ie `$entity:AlvikRobot/LeftWheel/WheelState`
	/// reaching a wheel beside the scene that reads it. A step matching no
	/// descendant is skipped until one appears, one matching several warns
	/// and resolves nothing. Re-resolved each sync pass, a caller keeping the
	/// last target checks it with [`Self::still_resolves`] first.
	Descendant {
		/// The short type path of the component the ancestor carries.
		ancestor: SmolStr,
		/// The short type path of the component each step down carries.
		steps: Vec<SmolStr>,
	},
	/// The instance of the document the binding is written in, the reserved
	/// `$entity:Instance/` place, settled to its entity as the document builds
	/// so content slotted into another document reads its own author's. A
	/// document nothing instantiates has none, and its binding reads nothing.
	Instance,
}

impl From<Entity> for BindingTarget {
	fn from(entity: Entity) -> Self { Self::Entity(entity) }
}

impl BindingTarget {
	/// The fixed target entity, `binding_entity` for [`Self::This`]. `None` for
	/// a [`Self::Reserved`] target, which needs [`Self::resolve`], and for an
	/// [`Self::Instance`] never settled.
	pub fn fixed(&self, binding_entity: Entity) -> Option<Entity> {
		match self {
			Self::This => Some(binding_entity),
			Self::Entity(entity) => Some(*entity),
			Self::Reserved(_) | Self::Descendant { .. } | Self::Instance => {
				None
			}
		}
	}

	/// Fully resolve the target: fixed targets directly, a [`Self::Reserved`]
	/// target to the nearest self-or-ancestor entity carrying the named
	/// component, `None` when no such ancestor exists (yet). The walk follows
	/// [`ChildOf`], hopping an [`AttributeOf`] relation when no parent exists,
	/// so an attribute or props binding entity (outside the `ChildOf` tree)
	/// resolves through its owning element/store.
	///
	/// A matched marker carrying a [`ContentRef`] (a layout root linked to its
	/// transcluded route content, installed by the router's layout wrap) resolves
	/// to that content instead ([`ContentRef::terminal`], so nested layouts
	/// resolve to the page rather than to each other), letting a layout-head
	/// `$entity:PageRoot/` binding read the route's `DocMeta` across the
	/// transclusion boundary. A render root that is its own content has no
	/// such link and resolves to itself.
	pub fn resolve(
		&self,
		world: &World,
		binding_entity: Entity,
	) -> Option<Entity> {
		match self {
			Self::Reserved(name) => {
				Self::nearest_holder(world, binding_entity, name)
			}
			Self::Descendant { ancestor, steps } => {
				let mut current =
					Self::nearest_holder(world, binding_entity, ancestor)?;
				for step in steps {
					current = Self::sole_descendant(world, current, step)?;
				}
				Some(current)
			}
			_ => self.fixed(binding_entity),
		}
	}

	/// Whether `last`, the target this binding resolved to before, is still
	/// where a [`Self::Descendant`] leads: it carries the last step's
	/// component below the ancestor the binding reaches now. A caller keeps
	/// such a target rather than searching the subtree again. Always `false`
	/// for every other target.
	pub fn still_resolves(
		&self,
		world: &World,
		binding_entity: Entity,
		last: Entity,
	) -> bool {
		let Self::Descendant { ancestor, steps } = self else {
			return false;
		};
		let Some(last_step) = steps.last() else {
			return false;
		};
		let (Some(component_id), Some(ancestor)) = (
			component_id_by_short_path(world, last_step),
			Self::nearest_holder(world, binding_entity, ancestor),
		) else {
			return false;
		};
		world
			.get_entity(last)
			.is_ok_and(|entity| entity.contains_id(component_id))
			&& AncestorQuery::world_lineage(world, last).contains(&ancestor)
	}

	/// The nearest self-or-ancestor of `entity` holding the component `name`
	/// names, the global entity's where none nearer holds one.
	fn nearest_holder(
		world: &World,
		entity: Entity,
		name: &str,
	) -> Option<Entity> {
		let component_id = component_id_by_short_path(world, name)?;
		AncestorQuery::world_lineage(world, entity)
			.into_iter()
			.find_map(|entity| {
				world
					.get_entity(entity)
					.ok()?
					.contains_id(component_id)
					// a render root linked to detached content (the layout case)
					// resolves into the content; a self-referential one stays put.
					.then(|| ContentRef::terminal(world, entity).ok())
					.flatten()
			})
	}

	/// The one strict descendant of `entity` holding the component `name`
	/// names, `None` for none, or for several, warning.
	fn sole_descendant(
		world: &World,
		entity: Entity,
		name: &str,
	) -> Option<Entity> {
		let component_id = component_id_by_short_path(world, name)?;
		let mut found = None;
		let mut stack = vec![entity];
		while let Some(next) = stack.pop() {
			let Some(children) = world.get::<Children>(next) else {
				continue;
			};
			for child in children.iter() {
				if world
					.get_entity(child)
					.is_ok_and(|child| child.contains_id(component_id))
				{
					if found.replace(child).is_some() {
						// warned once, since each sync pass resolves it again
						static WARNED: AtomicBool = AtomicBool::new(false);
						if !WARNED.swap(true, Ordering::Relaxed) {
							warn!(
								"a binding step `{name}` matches several \
								 descendants, and a step names exactly one"
							);
						}
						return None;
					}
				}
				stack.push(child);
			}
		}
		found
	}
}

/// On a render-root entity: a one-directional link to the per-request route
/// content it transcludes, the seam a layout-head `$entity:PageRoot/` binding
/// follows to reach the route's metadata.
///
/// This is the **beet_core-side** transclusion edge, and the only one the
/// binding resolver here can follow: the structural `Portal` is a beet_ui type
/// sitting on a descendant slot child (the wrong direction), and the router's
/// `RequestContext` is a beet_router type invisible to this crate, so neither can
/// serve the head binding's content hop. The edge stays because the binding
/// re-resolves each sync pass to keep the `<title>` live and per-route across
/// client-side navigation; it would only be removable if the title never needed
/// to update live, which contradicts the live-page feature.
///
/// A layout builds detached and transcludes the route content by reference (a
/// `Portal` slot child), so the content carries no [`ChildOf`] edge to the
/// layout. The layout root is itself a render root (it drives serialization
/// of the layout tree), so this is a distinct edge installed beside it (in the
/// router's layout wrap). The reverse [`ContentRefs`] gives content ->
/// render-root traversal.
///
/// A render root that is its own content (a fixed or per-request route)
/// carries no [`ContentRef`]: the reserved walk resolves to the marker entity
/// itself.
///
/// Layouts nest, so a wrap resolves [`terminal`](Self::terminal) before linking:
/// every layout in a chain points at the PAGE, not at the layout it structurally
/// wraps (which the `Portal` already names).
#[derive(Debug, Clone, PartialEq, Eq, Reflect, Component)]
#[reflect(Component, Relationship)]
#[relationship(relationship_target = ContentRefs)]
pub struct ContentRef(#[entities] pub Entity);

impl ContentRef {
	/// Link a render root to the `content` entity its reserved bindings read.
	pub fn new(content: Entity) -> Self { Self(content) }

	/// The content at the end of `entity`'s layout chain: follows
	/// [`ContentRef`] until an entity carries none, returning `entity` itself
	/// when it is not a layout root.
	///
	/// Layouts nest, so what a layout root links to may be another layout root,
	/// while every consumer wants the page at the end: the route's own components
	/// (`DocMeta`) live there, never on an intermediate shell.
	///
	/// # Errors
	/// Errors when the chain does not terminate within [`MAX_LAYOUT_DEPTH`] hops,
	/// which a wrap can only produce by linking a layout back into its own chain.
	pub fn terminal(world: &World, entity: Entity) -> Result<Entity> {
		let mut entity = entity;
		for _ in 0..MAX_LAYOUT_DEPTH {
			match world.get::<ContentRef>(entity) {
				Some(content) => entity = content.get(),
				None => return Ok(entity),
			}
		}
		bevybail!(
			"`ContentRef` chain from {entity} exceeded {MAX_LAYOUT_DEPTH} \
			 hops, so a layout links back into its own chain"
		)
	}
}

/// The hop budget [`ContentRef::terminal`] walks before calling a chain
/// cyclic. Far above any real nesting: a record layout, a section layout and
/// a page is three.
const MAX_LAYOUT_DEPTH: usize = 32;

/// On route content: the render roots transcluding it, the reverse edge of
/// [`ContentRef`]. Gives content -> render-root traversal for free.
#[derive(Debug, Clone, PartialEq, Eq, Reflect, Component)]
#[reflect(Component)]
#[relationship_target(relationship = ContentRef)]
pub struct ContentRefs(Vec<Entity>);

impl ContentRefs {
	/// The render roots transcluding this content.
	pub fn holders(&self) -> &[Entity] { &self.0 }
}

/// The [`ComponentId`] of the component with this short type path: the type
/// registry first ([`AppTypeRegistry`]), falling back to a registered
/// component-info scan for unreflected types. `None` until the component has
/// been registered with the world (eg inserted at least once).
pub(crate) fn component_id_by_short_path(
	world: &World,
	name: &str,
) -> Option<ComponentId> {
	world
		.get_resource::<AppTypeRegistry>()
		.and_then(|registry| {
			registry.read().get_with_short_type_path(name).and_then(
				|registration| {
					world.components().get_id(registration.type_id())
				},
			)
		})
		.or_else(|| {
			world
				.components()
				.iter_registered()
				.find(|(_, info)| info.name().shortname().to_string() == name)
				.map(|(id, _)| id)
		})
}

/// One-way source binding: mirrors a record field into this entity's
/// [`Value`], never writing back.
///
/// The [`document`](Self::document) resolves from the [`subject`](Self::subject)
/// entity rather than the binding entity, since a props binding entity lives
/// outside the `ChildOf` hierarchy (related to its template via `AttributeOf`):
/// the subject is the instance, so [`RecordPath::Ancestor`]
/// finds the caller's record (an instance's props are skipped, including the subject
/// itself).
#[derive(Debug, Clone, PartialEq, Eq, Component, Reflect, MapEntities)]
#[reflect(Component, MapEntities)]
#[cfg_attr(feature = "serde", reflect(NeedsRuntime))]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct SourceFieldRef {
	/// The source record, resolved from [`subject`](Self::subject).
	#[entities]
	pub record: RecordPath,
	/// The path to the field within the source record.
	pub field_path: FieldPath,
	/// The entity the record resolves from, the binding entity by default.
	#[entities]
	pub subject: BindingTarget,
}

/// A prop bound to a record follows it in a runtime, a thin one where what
/// reads the prop is one's to serve, and one bound to the props of the record
/// writing it is fixed per instance.
#[cfg(feature = "serde")]
impl NeedsRuntime for SourceFieldRef {
	fn need(&self) -> RuntimeNeed {
		match self.record {
			RecordPath::Props | RecordPath::PropsOf(_) => RuntimeNeed::NEVER,
			_ => RuntimeNeed::thin(BootPolicy::Immediate),
		}
	}
}

impl SourceFieldRef {
	/// Mirror the [`RecordPath::Ancestor`] record's field into this entity's
	/// [`Value`].
	pub fn new<M>(field_path: impl IntoFieldPath<M>) -> Self {
		Self {
			record: RecordPath::default(),
			field_path: field_path.into_field_path(),
			subject: BindingTarget::default(),
		}
	}

	/// Resolve the source record from another entity, eg the instance a
	/// prop is passed at.
	pub fn with_subject(mut self, subject: Entity) -> Self {
		self.subject = BindingTarget::Entity(subject);
		self
	}

	/// Resolve against a specific [`RecordPath`] instead of the default
	/// [`RecordPath::Ancestor`].
	pub fn with_record(mut self, record: RecordPath) -> Self {
		self.record = record;
		self
	}
}

/// The host a [`SourceFieldRef`] last read, so a binding retargeted onto
/// another host (a [`RecordRef`] moved, a record landing nearer) reads it
/// though the host itself is unchanged. Runtime only, inserted by
/// [`sync_source_field_refs`].
#[derive(Component)]
pub(crate) struct SourceHost(Entity);

/// Mirror each [`SourceFieldRef`]'s source record field into its co-located
/// [`Value`], gated on the source record's change tick, the initial sync on
/// insert and a retarget onto another host ([`SourceHost`]), then an
/// inequality guard.
///
/// Runs after [`sync_record_to_local`] so a same-pass conflict with the
/// co-located [`FieldRef`]'s read path resolves source-wins, and before
/// [`sync_local_to_record`] so the mirrored value reaches the sink record
/// within the same pass. A missing record or field is silently skipped.
pub(super) fn sync_source_field_refs(
	resolver: RecordResolver,
	scopes: FieldScopeQuery,
	hosts: Query<HostRef>,
	mut sources: Populated<(
		Entity,
		Ref<SourceFieldRef>,
		&mut Value,
		Option<&mut SourceHost>,
	)>,
	mut commands: Commands,
) -> Result {
	for (entity, source, mut value, last) in sources.iter_mut() {
		// a reserved subject never occurs here: the props machinery only
		// produces fixed subjects, and lazy resolution is component-sync only.
		let Some(subject) = source.subject.fixed(entity) else {
			continue;
		};
		// an instance's `$prop` source reads the *caller's* props: the subject is the
		// instance carrying its own, which must not shadow the ones it was
		// authored under.
		let doc_entity = match (&source.record, &source.subject) {
			(RecordPath::Props, BindingTarget::Entity(_)) => {
				resolver.entity_above(subject, &source.record)
			}
			_ => resolver.entity(subject, &source.record),
		};
		let Some(host) = hosts
			.get(doc_entity)
			.ok()
			.and_then(|host| host_value(&source.record, host))
		else {
			continue;
		};
		// only an actually-changed source, a fresh binding or one retargeted
		// onto another host reads
		let retargeted = match last {
			Some(mut last) if last.0 != doc_entity => {
				last.0 = doc_entity;
				true
			}
			Some(_) => false,
			None => {
				commands.entity(entity).insert(SourceHost(doc_entity));
				true
			}
		};
		if !host.is_changed() && !source.is_added() && !retargeted {
			continue;
		}
		// scopes at the subject apply, matching the authored tag site
		let field_path = scopes.resolved_path(
			subject,
			&source.field_path,
			&source.record,
			doc_entity,
		);
		let Ok(field_val) = host.field_ref(&field_path) else {
			continue;
		};
		if *value != *field_val {
			*value = field_val.clone();
		}
	}
	Ok(())
}

#[cfg(test)]
mod test {
	use super::*;

	#[crate::test]
	fn mirrors_source_field() {
		let mut world = RecordPlugin::world();
		let doc = world
			.spawn(Record::inline(value!({ "name": "Alice" })))
			.id();
		let binding = world
			.spawn((
				ChildOf(doc),
				Value::default(),
				SourceFieldRef::new("name"),
			))
			.id();
		world.update_local();

		world
			.entity(binding)
			.get::<Value>()
			.unwrap()
			.clone()
			.xpect_eq(Value::Str("Alice".into()));

		// a source change re-mirrors
		world.entity_mut(doc).get_mut::<Record>().unwrap().value =
			value!({ "name": "Bob" });
		world.update_local();
		world
			.entity(binding)
			.get::<Value>()
			.unwrap()
			.clone()
			.xpect_eq(Value::Str("Bob".into()));
	}

	#[crate::test]
	fn never_writes_back() {
		let mut world = RecordPlugin::world();
		let doc = world
			.spawn(Record::inline(value!({ "name": "Alice" })))
			.id();
		let binding = world
			.spawn((
				ChildOf(doc),
				Value::default(),
				SourceFieldRef::new("name"),
			))
			.id();
		world.update_local();

		// a local edit never reaches the source record
		*world.entity_mut(binding).get_mut::<Value>().unwrap() =
			Value::Str("local".into());
		world.update_local();
		world
			.entity(doc)
			.get::<Record>()
			.unwrap()
			.field_ref(&[FieldSegment::key("name")])
			.unwrap()
			.clone()
			.xpect_eq(Value::Str("Alice".into()));
	}

	/// A binding retargeted onto a record changed while it bound another
	/// reads it, though nothing changes the frame it moves.
	#[crate::test]
	fn follows_a_retargeted_ref() {
		let mut world = RecordPlugin::world();
		let alice = world
			.spawn(Record::inline(value!({ "name": "Alice" })))
			.id();
		let bob = world.spawn(Record::inline(value!({ "name": "Bob" }))).id();
		let holder = world.spawn(RecordRef(alice)).id();
		let binding = world
			.spawn((
				ChildOf(holder),
				Value::default(),
				SourceFieldRef::new("name"),
			))
			.id();
		world.update_local();
		world.entity_mut(bob).get_mut::<Record>().unwrap().value =
			value!({ "name": "Carol" });
		world.update_local();
		world
			.entity(binding)
			.get::<Value>()
			.unwrap()
			.clone()
			.xpect_eq(Value::Str("Alice".into()));

		world.entity_mut(holder).insert(RecordRef(bob));
		world.update_local();
		world
			.entity(binding)
			.get::<Value>()
			.unwrap()
			.clone()
			.xpect_eq(Value::Str("Carol".into()));
	}

	#[crate::test]
	fn subject_resolves_from_props_store() {
		let mut world = RecordPlugin::world();
		// user doc -> instance's props; the binding entity is outside the hierarchy
		let doc = world
			.spawn(Record::inline(value!({ "name": "Alice" })))
			.id();
		let store = world.spawn((ChildOf(doc), Props::default())).id();
		let binding = world
			.spawn((
				Value::default(),
				// Ancestor from the store skips the store itself (its `Props`)
				SourceFieldRef::new("name").with_subject(store),
			))
			.id();
		world.update_local();

		world
			.entity(binding)
			.get::<Value>()
			.unwrap()
			.clone()
			.xpect_eq(Value::Str("Alice".into()));
	}

	/// The props chain with the body field spawned *before* the binding entity:
	/// write-back iteration order must not matter, ie the body's freshly added
	/// Null `Value` (no signal) never clobbers the binding's same-pass write
	/// (the `sync_local_to_record` added-null guard).
	#[crate::test]
	fn source_chain_is_iteration_order_independent() {
		let mut world = RecordPlugin::world();
		let doc = world
			.spawn(Record::inline(value!({ "name": "Alice" })))
			.id();
		let store = world
			.spawn((ChildOf(doc), Props(value!({ "title": null }))))
			.id();
		// body first: its archetype (and write-back iteration slot) precedes
		// the binding entity's
		let body = world
			.spawn((
				ChildOf(store),
				Value::default(),
				FieldRef::new("title").with_record(RecordPath::Props),
			))
			.id();
		world.spawn((
			Value::default(),
			SourceFieldRef::new("name").with_subject(store),
			FieldRef::new("title").with_record(RecordPath::PropsOf(store)),
		));
		world.update_local();
		world.update_local();

		world
			.entity(body)
			.get::<Value>()
			.unwrap()
			.clone()
			.xpect_eq(Value::Str("Alice".into()));
	}

	/// The full props chain at the record level:
	/// `user doc -> binding Value <-> instance's props -> body field`.
	#[crate::test]
	fn source_chains_into_props_store() {
		let mut world = RecordPlugin::world();
		let doc = world
			.spawn(Record::inline(value!({ "name": "Alice" })))
			.id();
		// the bound key is pre-seeded (as `resolve.rs` does), so a freshly added
		// body Value (Null) never racily seeds it via write-back
		let store = world
			.spawn((ChildOf(doc), Props(value!({ "title": null }))))
			.id();
		// the binding entity: source `name` -> Value <-> props `title`
		world.spawn((
			Value::default(),
			SourceFieldRef::new("name").with_subject(store),
			FieldRef::new("title").with_record(RecordPath::PropsOf(store)),
		));
		// a body field beneath the store reads props `title`
		let body = world
			.spawn((
				ChildOf(store),
				Value::default(),
				FieldRef::new("title").with_record(RecordPath::Props),
			))
			.id();
		world.update_local();
		world.update_local();

		world
			.entity(body)
			.get::<Value>()
			.unwrap()
			.clone()
			.xpect_eq(Value::Str("Alice".into()));

		// reactive: a source record change reaches the body
		world.entity_mut(doc).get_mut::<Record>().unwrap().value =
			value!({ "name": "Bob" });
		world.update_local();
		world.update_local();
		world
			.entity(body)
			.get::<Value>()
			.unwrap()
			.clone()
			.xpect_eq(Value::Str("Bob".into()));
	}
}
