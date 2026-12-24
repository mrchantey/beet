//! Per-item field-path scoping for [`FieldRef`].
//!
//! Adds a third axis to record resolution, orthogonal to record identity
//! ([`FieldOf`]) and the authored path ([`FieldRef::field_path`]): a field-path
//! *prefix* accumulated from the entity hierarchy.
//!
//! A [`FieldScope`] on an ancestor contributes path segments to every
//! descendant [`FieldRef`]. The accumulated prefix is materialized as
//! [`ResolvedFieldPath`] (the component the sync systems read) by the
//! [`resolve_field_path`] observer on insert and the
//! [`update_field_bindings`] system on ancestor scope changes.
//!
//! The canonical use is [`ReactiveChildren`]: each spawned child carries its
//! fully-resolved absolute item path as a terminating scope, so a
//! `FieldRef("name")` authored inside child N resolves to `items[N].name`.

use crate::prelude::*;

/// A field-path prefix contributed to every [`FieldRef`] *beneath* this entity
/// that reads the record the scope was opened on.
///
/// Contributes only path segments, never decides which document a [`FieldRef`]
/// resolves against (that stays [`FieldRef::record`] / [`FieldOf`]). A
/// binding to any other record is untouched, so an `$prop:name` in a row over
/// `$record:items` reads the prop.
#[derive(Debug, Default, Clone, PartialEq, Component, Reflect)]
#[reflect(Component, Default)]
#[cfg_attr(feature = "serde", reflect(NeedsRuntime))]
pub struct FieldScope {
	/// Segments prepended to descendant field paths.
	pub path: FieldPath,
	/// When true, scope collection stops here (this scope is still collected).
	pub terminate: bool,
	/// The record the scope is opened on, resolved from this entity.
	#[entities]
	pub record: RecordPath,
}

/// A stored record is read and written by a runtime, a thin one where what is
/// scoped is one's to serve.
#[cfg(feature = "serde")]
impl NeedsRuntime for FieldScope {
	fn need(&self) -> RuntimeNeed { RuntimeNeed::thin(BootPolicy::Immediate) }
}

impl FieldScope {
	/// A scope at `path` of the nearest record.
	pub fn new(path: impl Into<FieldPath>) -> Self {
		Self {
			path: path.into(),
			..default()
		}
	}

	/// The scope of the list item at `path`, its absolute path in `record`,
	/// so no scope further out is added to it.
	pub fn item(path: impl Into<FieldPath>, record: RecordPath) -> Self {
		Self {
			path: path.into(),
			terminate: true,
			record,
		}
	}
}

/// Derived from [`FieldRef::field_path`] plus the accumulated ancestor
/// [`FieldScope`] prefix.
///
/// Recomputed reactively; the authored [`FieldRef`] is never mutated. Holds
/// **only a path** — record identity stays in [`FieldOf`] and `on_missing`
/// stays in [`FieldRef`]. The sync systems consume this component instead of
/// the authored `field_path`.
#[derive(Debug, Default, Clone, PartialEq, Component, Reflect)]
#[reflect(Component, Derived)]
pub struct ResolvedFieldPath {
	/// scope prefix (outermost first) ++ authored field_path.
	pub field_path: FieldPath,
}

/// Shared upward resolver for the [`FieldScope`] prefix.
///
/// A slim [`SystemParam`] reused by both [`update_field_bindings`] and
/// [`RecordQuery`] (which holds it as a field), so read and write resolution
/// share one walk. Splitting it out avoids borrowing all of [`RecordQuery`]
/// (with its [`Commands`]) in the resolve system.
#[derive(SystemParam)]
pub struct FieldScopeQuery<'w, 's> {
	scopes: Query<'w, 's, &'static FieldScope>,
	documents: RecordResolver<'w, 's>,
}

impl FieldScopeQuery<'_, '_> {
	/// Accumulate the prefix of every [`FieldScope`] opened on the record or
	/// props `record` resolved to, `document`, walking `subject`'s ancestors inclusive. Outermost scope leads; a
	/// `terminate` scope is collected, then the walk stops.
	///
	/// The walk ends at the record's entity (its own scope is still
	/// collected), and at a [`RecordRef`] re-rooting the subtree into it, above
	/// which any scope names paths of the host's namespace.
	pub fn scope_prefix(
		&self,
		subject: Entity,
		record: &RecordPath,
		document: Entity,
	) -> FieldPath {
		// innermost -> outermost as we walk up
		let mut collected: Vec<FieldPath> = Vec::new();
		for ancestor in self.documents.ancestors_inclusive(subject) {
			if let Ok(scope) = self.scopes.get(ancestor)
				&& scope.record.is_props() == record.is_props()
				&& self.documents.entity(ancestor, &scope.record) == document
			{
				collected.push(scope.path.clone());
				// a terminate scope is collected, then seals off outer scopes
				if scope.terminate {
					break;
				}
			}
			if document == ancestor
				|| self.documents.record_ref(ancestor) == Some(document)
			{
				break;
			}
		}
		collected
			.into_iter()
			.rev() // outermost -> innermost
			.flat_map(FieldPath::into_inner)
			.collect::<Vec<_>>()
			.into()
	}

	/// `scope_prefix(subject, record, document)` ++ `authored`.
	pub fn resolved_path(
		&self,
		subject: Entity,
		authored: &FieldPath,
		record: &RecordPath,
		document: Entity,
	) -> FieldPath {
		let mut path = self.scope_prefix(subject, record, document);
		path.extend(authored.iter().cloned());
		path
	}
}

/// Observer that computes [`ResolvedFieldPath`] when a [`FieldRef`] is
/// inserted, unless a disabling component ([`Held`]) holds it.
///
/// Mirrors [`link_field_to_record`](super::link_field_to_record), which
/// computes [`FieldOf`] on the same insert. Bundle inserts apply all components
/// before observers fire, so a child's own [`FieldScope`] and [`ChildOf`] are
/// present when this runs. Handles every newly-inserted ref, including each
/// [`ReactiveChildren`] generation.
pub(super) fn resolve_field_path(
	ev: On<Insert<FieldRef>>,
	mut commands: Commands,
	fields: Query<&FieldRef>,
	docs: RecordResolver,
	resolver: FieldScopeQuery,
) -> Result {
	// a held entity, a prefab's content cloned into another's, never binds:
	// its clone resolves as it lands
	let Ok(field) = fields.get(ev.entity) else {
		return Ok(());
	};
	let document = docs.entity(ev.entity, &field.record);
	let field_path = resolver.resolved_path(
		ev.entity,
		&field.field_path,
		&field.record,
		document,
	);
	commands
		.entity(ev.entity)
		.insert(ResolvedFieldPath { field_path });
	Ok(())
}

/// Run condition gating [`update_field_bindings`] to frames where an ancestor
/// scope or [`RecordRef`] was added, mutated or removed, a record, props or
/// an [`InlineHome`] landed, or an entity reparented, so the subtree descent
/// does not run on quiet frames.
pub(super) fn field_bindings_need_update(
	changed_scopes: Query<(), Changed<FieldScope>>,
	changed_refs: Query<(), Changed<RecordRef>>,
	added_hosts: Query<
		(),
		Or<(Added<Record>, Added<Props>, Added<InlineHome>)>,
	>,
	reparented: Query<(), Changed<ChildOf>>,
	removed_scopes: RemovedComponents<FieldScope>,
	removed_refs: RemovedComponents<RecordRef>,
) -> bool {
	!changed_scopes.is_empty()
		|| !changed_refs.is_empty()
		|| !added_hosts.is_empty()
		|| !reparented.is_empty()
		|| !removed_scopes.is_empty()
		|| !removed_refs.is_empty()
}

/// System that recomputes both derived halves of a binding — the scoped
/// [`ResolvedFieldPath`] and the [`FieldOf`] record link — for existing refs
/// whose *ancestor* declarations changed, a change the descendant's own change
/// ticks cannot see.
///
/// For each changed entity (scope or [`RecordRef`] add/mutate/removal, a
/// record, props or home landing, or a reparent), descend its subtree, each
/// element's [`Attributes`] with its children, and recompute every
/// [`FieldRef`] found. A record landing after a binding beneath it
/// resolved elsewhere, as a body's components land in key order, is so found.
/// Nothing beneath is sealed off: a terminating scope and a [`RecordRef`] each
/// bound one record, and a ref may bind another.
/// The descent only *selects* refs; both facts are always produced by the shared
/// resolvers, and the equality guards absorb redundant recomputes.
///
/// The link half matters as much as the path half: a stale [`FieldOf`] is a
/// widget quietly writing its edits into the record it used to be under.
pub(super) fn update_field_bindings(
	mut commands: Commands,
	changed_scopes: Query<Entity, Changed<FieldScope>>,
	changed_refs: Query<Entity, Changed<RecordRef>>,
	added_hosts: Query<
		Entity,
		Or<(Added<Record>, Added<Props>, Added<InlineHome>)>,
	>,
	reparented: Query<Entity, Changed<ChildOf>>,
	mut removed_scopes: RemovedComponents<FieldScope>,
	mut removed_refs: RemovedComponents<RecordRef>,
	children: Query<&Children>,
	attributes: Query<&Attributes>,
	records: RecordResolver,
	resolver: FieldScopeQuery,
	has_ref: Query<&FieldRef>,
	links: Query<&FieldOf>,
	mut resolved: Query<&mut ResolvedFieldPath>,
) -> Result {
	let roots = changed_scopes
		.iter()
		.chain(changed_refs.iter())
		.chain(added_hosts.iter())
		.chain(reparented.iter())
		.chain(removed_scopes.read())
		.chain(removed_refs.read());
	// a document's entities land together, each in the subtree of the last
	let mut visited = HashSet::<Entity>::default();
	for root in roots {
		let mut stack = vec![root];
		while let Some(node) = stack.pop() {
			if !visited.insert(node) {
				continue;
			}
			if let (Ok(field), Ok(mut slot)) =
				(has_ref.get(node), resolved.get_mut(node))
			{
				let record = records.entity(node, &field.record);
				let next = resolver.resolved_path(
					node,
					&field.field_path,
					&field.record,
					record,
				);
				// equality guard: only dirty when the path actually changed
				if slot.field_path != next {
					slot.field_path = next;
				}
				// equality guard: only relink when the record actually changed
				if let Some(record) =
					FieldOf::linkable(node, field, record, &records)
					&& links.get(node).ok().map(|link| link.record)
						!= Some(record)
				{
					commands.entity(node).insert(FieldOf { record });
				}
			}
			if let Ok(kids) = children.get(node) {
				stack.extend(kids.iter());
			}
			// an attribute's binding, ie a component field's, is beneath too
			if let Ok(attributes) = attributes.get(node) {
				stack.extend(attributes.iter());
			}
		}
	}
	Ok(())
}

#[cfg(all(test, feature = "json"))]
mod test {
	use super::*;

	/// Read the local [`Value`] of `entity`.
	fn read_value(world: &mut World, entity: Entity) -> Value {
		world.entity(entity).get::<Value>().unwrap().clone()
	}

	/// Read the [`ResolvedFieldPath`] of `entity`.
	fn resolved_path(world: &mut World, entity: Entity) -> FieldPath {
		world
			.entity(entity)
			.get::<ResolvedFieldPath>()
			.unwrap()
			.field_path
			.clone()
	}

	#[crate::test]
	fn scope_prepends_prefix() {
		let mut world = RecordPlugin::world();
		let doc = world
			.spawn(Record::inline(value!({ "user": { "name": "Alice" } })))
			.id();
		// a FieldScope ancestor scoping descendants into "user"
		let scope = world
			.spawn((ChildOf(doc), FieldScope::new(FieldPath::new(["user"]))))
			.id();
		let field = world
			.spawn((ChildOf(scope), Value::default(), FieldRef::new("name")))
			.id();
		world.update_local();

		resolved_path(&mut world, field)
			.xpect_eq(FieldPath::new(["user", "name"]));
		read_value(&mut world, field).xpect_eq(Value::Str("Alice".into()));
	}

	#[crate::test]
	fn scopes_compose() {
		let mut world = RecordPlugin::world();
		let doc = world
			.spawn(Record::inline(
				value!({ "user": { "address": { "city": "NYC" } } }),
			))
			.id();
		let outer = world
			.spawn((ChildOf(doc), FieldScope::new(FieldPath::new(["user"]))))
			.id();
		let inner = world
			.spawn((
				ChildOf(outer),
				FieldScope::new(FieldPath::new(["address"])),
			))
			.id();
		let field = world
			.spawn((ChildOf(inner), Value::default(), FieldRef::new("city")))
			.id();
		world.update_local();

		resolved_path(&mut world, field)
			.xpect_eq(FieldPath::new(["user", "address", "city"]));
		read_value(&mut world, field).xpect_eq(Value::Str("NYC".into()));
	}

	#[crate::test]
	fn terminate_seals_outer_scope() {
		let mut world = RecordPlugin::world();
		let doc = world.spawn(Record::inline(value!({ "name": "top" }))).id();
		// an outer scope that would otherwise prefix "outer"
		let outer = world
			.spawn((ChildOf(doc), FieldScope::new(FieldPath::new(["outer"]))))
			.id();
		// a terminating scope with an empty prefix seals off "outer"
		let sealed = world
			.spawn((ChildOf(outer), FieldScope {
				terminate: true,
				..default()
			}))
			.id();
		let field = world
			.spawn((ChildOf(sealed), Value::default(), FieldRef::new("name")))
			.id();
		world.update_local();

		// "outer" is sealed off, so the path is just ["name"]
		resolved_path(&mut world, field).xpect_eq(FieldPath::new(["name"]));
		read_value(&mut world, field).xpect_eq(Value::Str("top".into()));
	}

	#[crate::test]
	fn scope_change_recomputes() {
		let mut world = RecordPlugin::world();
		let doc = world
			.spawn(Record::inline(value!({
				"a": { "name": "from_a" },
				"b": { "name": "from_b" }
			})))
			.id();
		let scope = world
			.spawn((ChildOf(doc), FieldScope::new(FieldPath::new(["a"]))))
			.id();
		let field = world
			.spawn((ChildOf(scope), Value::default(), FieldRef::new("name")))
			.id();
		world.update_local();
		read_value(&mut world, field).xpect_eq(Value::Str("from_a".into()));

		// mutate the ancestor scope, no record change
		world
			.entity_mut(scope)
			.get_mut::<FieldScope>()
			.unwrap()
			.path = FieldPath::new(["b"]);
		world.update_local();

		// the descendant re-syncs to the new scoped path
		resolved_path(&mut world, field)
			.xpect_eq(FieldPath::new(["b", "name"]));
		read_value(&mut world, field).xpect_eq(Value::Str("from_b".into()));
	}

	#[crate::test]
	fn scope_removed_recomputes() {
		let mut world = RecordPlugin::world();
		let doc = world
			.spawn(Record::inline(value!({
				"name": "root_name",
				"a": { "name": "from_a" }
			})))
			.id();
		let scope = world
			.spawn((ChildOf(doc), FieldScope::new(FieldPath::new(["a"]))))
			.id();
		let field = world
			.spawn((ChildOf(scope), Value::default(), FieldRef::new("name")))
			.id();
		world.update_local();
		read_value(&mut world, field).xpect_eq(Value::Str("from_a".into()));

		// remove the scope: the ref resolves to the bare path
		world.entity_mut(scope).remove::<FieldScope>();
		world.update_local();

		resolved_path(&mut world, field).xpect_eq(FieldPath::new(["name"]));
		read_value(&mut world, field).xpect_eq(Value::Str("root_name".into()));
	}

	/// An attribute entity lives outside the `ChildOf` tree (related to its
	/// element via [`AttributeOf`]). Its scope prefix and record must still
	/// resolve through the owning element, agreeing with a text binding to the
	/// same field under the same scope.
	#[crate::test]
	fn attribute_binding_scopes_through_its_element() {
		let mut world = RecordPlugin::world();
		let doc = world
			.spawn(Record::inline(value!({ "counter": { "count": 5i64 } })))
			.id();
		let scope = world
			.spawn((ChildOf(doc), FieldScope::new(FieldPath::new(["counter"]))))
			.id();
		let element = world.spawn((ChildOf(scope), Element::new("div"))).id();
		// a text binding under the element (in the ChildOf tree)
		let text = world
			.spawn((ChildOf(element), Value::default(), FieldRef::new("count")))
			.id();
		// an attribute binding on the element (outside the ChildOf tree)
		let attribute = world
			.spawn((
				AttributeOf::new(element),
				Value::default(),
				FieldRef::new("count"),
			))
			.id();
		world.update_local();

		// the attribute resolves to the same scoped absolute path as the text
		let scoped = FieldPath::new(["counter", "count"]);
		resolved_path(&mut world, text).xpect_eq(scoped.clone());
		resolved_path(&mut world, attribute).xpect_eq(scoped);
		// and reads the surrounding record, not an isolated empty one
		read_value(&mut world, text).xpect_eq(Value::Int(5));
		read_value(&mut world, attribute).xpect_eq(Value::Int(5));
	}

	/// A record landing above an attribute binding after it resolved
	/// elsewhere, as a seed's lands after its scene builds, relinks it.
	#[crate::test]
	fn a_record_landing_relinks_an_attribute_binding() {
		let mut world = RecordPlugin::world();
		let outer = world.spawn(Record::inline(value!({ "count": 1i64 }))).id();
		let seed = world.spawn(ChildOf(outer)).id();
		let element = world.spawn((ChildOf(seed), Element::new("div"))).id();
		let attribute = world
			.spawn((
				AttributeOf::new(element),
				Value::default(),
				FieldRef::new("count"),
			))
			.id();
		world.update_local();
		read_value(&mut world, attribute).xpect_eq(Value::Int(1));

		world
			.entity_mut(seed)
			.insert(Record::inline(value!({ "count": 5i64 })));
		world.update_local();
		read_value(&mut world, attribute).xpect_eq(Value::Int(5));
	}

	#[crate::test]
	fn reparent_recomputes() {
		let mut world = RecordPlugin::world();
		let doc = world
			.spawn(Record::inline(value!({
				"a": { "name": "from_a" },
				"b": { "name": "from_b" }
			})))
			.id();
		let scope_a = world
			.spawn((ChildOf(doc), FieldScope::new(FieldPath::new(["a"]))))
			.id();
		let scope_b = world
			.spawn((ChildOf(doc), FieldScope::new(FieldPath::new(["b"]))))
			.id();
		let field = world
			.spawn((ChildOf(scope_a), Value::default(), FieldRef::new("name")))
			.id();
		world.update_local();
		read_value(&mut world, field).xpect_eq(Value::Str("from_a".into()));

		// reparent under the other scope
		world.entity_mut(field).insert(ChildOf(scope_b));
		world.update_local();

		resolved_path(&mut world, field)
			.xpect_eq(FieldPath::new(["b", "name"]));
		read_value(&mut world, field).xpect_eq(Value::Str("from_b".into()));
	}

	#[crate::test]
	fn write_path_is_scoped() {
		let mut world = RecordPlugin::world();
		let doc = world
			.spawn(Record::inline(value!({ "user": { "name": "old" } })))
			.id();
		let scope = world
			.spawn((ChildOf(doc), FieldScope::new(FieldPath::new(["user"]))))
			.id();
		let field = world
			.spawn((ChildOf(scope), Value::default(), FieldRef::new("name")))
			.id();
		world.update_local();

		// a write from the scoped subject lands at user.name, not name
		let field_ref = FieldRef::new("name");
		world
			.run_system_cached_with(
				|In((subject, field_ref)): In<(Entity, FieldRef)>,
				 mut docs: RecordQuery| {
					docs.with_field(subject, &field_ref, |value| {
						*value = Value::Str("new".into())
					})
					.unwrap();
				},
				(field, field_ref),
			)
			.unwrap();

		let record = world.entity(doc).get::<Record>().unwrap().value.clone();
		record.xpect_eq(value!({ "user": { "name": "new" } }));
	}
}
