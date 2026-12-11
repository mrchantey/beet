//! Per-item field-path scoping for [`FieldRef`].
//!
//! Adds a third axis to document resolution, orthogonal to document identity
//! ([`FieldOf`]) and the authored path ([`FieldRef::field_path`]): a field-path
//! *prefix* accumulated from the entity hierarchy.
//!
//! A [`DocumentScope`] on an ancestor contributes path segments to every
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
/// that reads the document the scope was opened on.
///
/// Contributes only path segments, never decides which document a [`FieldRef`]
/// resolves against (that stays [`FieldRef::document`] / [`FieldOf`]). A
/// binding to any other document is untouched, so an `$prop:name` in a row over
/// `$doc:items` reads the prop.
#[derive(Debug, Default, Clone, PartialEq, Component, Reflect)]
#[reflect(Component, Default)]
#[cfg_attr(feature = "serde", reflect(NeedsRuntime))]
pub struct DocumentScope {
	/// Segments prepended to descendant field paths.
	pub path: FieldPath,
	/// When true, scope collection stops here (this scope is still collected).
	pub terminate: bool,
	/// The document the scope is opened on, resolved from this entity.
	#[entities]
	pub document: DocumentPath,
}

/// A stored document is read and written by a live world.
#[cfg(feature = "serde")]
impl NeedsRuntime for DocumentScope {}

impl DocumentScope {
	/// A scope at `path` of the nearest document.
	pub fn new(path: impl Into<FieldPath>) -> Self {
		Self {
			path: path.into(),
			..default()
		}
	}

	/// The scope of the list item at `path`, its absolute path in `document`,
	/// so no scope further out is added to it.
	pub fn item(path: impl Into<FieldPath>, document: DocumentPath) -> Self {
		Self {
			path: path.into(),
			terminate: true,
			document,
		}
	}
}

/// Derived from [`FieldRef::field_path`] plus the accumulated ancestor
/// [`DocumentScope`] prefix.
///
/// Recomputed reactively; the authored [`FieldRef`] is never mutated. Holds
/// **only a path** — document identity stays in [`FieldOf`] and `on_missing`
/// stays in [`FieldRef`]. The sync systems consume this component instead of
/// the authored `field_path`.
#[derive(Debug, Default, Clone, PartialEq, Component, Reflect)]
#[reflect(Component, Derived)]
pub struct ResolvedFieldPath {
	/// scope prefix (outermost first) ++ authored field_path.
	pub field_path: FieldPath,
}

/// Shared upward resolver for the [`DocumentScope`] prefix.
///
/// A slim [`SystemParam`] reused by both [`update_field_bindings`] and
/// [`DocumentQuery`] (which holds it as a field), so read and write resolution
/// share one walk. Splitting it out avoids borrowing all of [`DocumentQuery`]
/// (with its [`Commands`]) in the resolve system.
#[derive(SystemParam)]
pub struct DocumentScopeQuery<'w, 's> {
	traverse: ElementTraverseQuery<'w, 's>,
	scopes: Query<'w, 's, &'static DocumentScope>,
	doc_refs: Query<'w, 's, &'static DocRef>,
	documents: DocumentResolver<'w, 's>,
}

impl DocumentScopeQuery<'_, '_> {
	/// Accumulate the prefix of every [`DocumentScope`] opened on `document`,
	/// walking `subject`'s ancestors inclusive. Outermost scope leads; a
	/// `terminate` scope is collected, then the walk stops.
	///
	/// The walk ends at the document's entity (its own scope is still
	/// collected), and at a [`DocRef`] re-rooting the subtree into it, above
	/// which any scope names paths of the host's namespace.
	pub fn scope_prefix(&self, subject: Entity, document: Entity) -> FieldPath {
		// innermost -> outermost as we walk up
		let mut collected: Vec<FieldPath> = Vec::new();
		for ancestor in self.traverse.ancestors_inclusive(subject) {
			if let Ok(scope) = self.scopes.get(ancestor)
				&& self.documents.entity(ancestor, &scope.document) == document
			{
				collected.push(scope.path.clone());
				// a terminate scope is collected, then seals off outer scopes
				if scope.terminate {
					break;
				}
			}
			if document == ancestor
				|| self
					.doc_refs
					.get(ancestor)
					.is_ok_and(|doc_ref| doc_ref.document() == document)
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

	/// `scope_prefix(subject, document)` ++ `authored`.
	pub fn resolved_path(
		&self,
		subject: Entity,
		authored: &FieldPath,
		document: Entity,
	) -> FieldPath {
		let mut path = self.scope_prefix(subject, document);
		path.extend(authored.iter().cloned());
		path
	}
}

/// Observer that computes [`ResolvedFieldPath`] when a [`FieldRef`] is inserted.
///
/// Mirrors [`link_field_to_document`](super::link_field_to_document), which
/// computes [`FieldOf`] on the same insert. Bundle inserts apply all components
/// before observers fire, so a child's own [`DocumentScope`] and [`ChildOf`] are
/// present when this runs. Handles every newly-inserted ref, including each
/// [`ReactiveChildren`] generation.
pub(super) fn resolve_field_path(
	ev: On<Insert<FieldRef>>,
	mut commands: Commands,
	fields: Query<&FieldRef>,
	docs: DocumentResolver,
	resolver: DocumentScopeQuery,
) -> Result {
	let field = fields.get(ev.entity)?;
	let document = docs.entity(ev.entity, &field.document);
	let field_path =
		resolver.resolved_path(ev.entity, &field.field_path, document);
	commands
		.entity(ev.entity)
		.insert(ResolvedFieldPath { field_path });
	Ok(())
}

/// Run condition gating [`update_field_bindings`] to frames where an ancestor
/// scope or [`DocRef`] was added, mutated or removed, or an entity reparented,
/// so the subtree descent does not run on quiet frames.
pub(super) fn field_bindings_need_update(
	changed_scopes: Query<(), Changed<DocumentScope>>,
	changed_refs: Query<(), Changed<DocRef>>,
	reparented: Query<(), Changed<ChildOf>>,
	removed_scopes: RemovedComponents<DocumentScope>,
	removed_refs: RemovedComponents<DocRef>,
) -> bool {
	!changed_scopes.is_empty()
		|| !changed_refs.is_empty()
		|| !reparented.is_empty()
		|| !removed_scopes.is_empty()
		|| !removed_refs.is_empty()
}

/// System that recomputes both derived halves of a binding — the scoped
/// [`ResolvedFieldPath`] and the [`FieldOf`] document link — for existing refs
/// whose *ancestor* declarations changed, a change the descendant's own change
/// ticks cannot see.
///
/// For each changed entity (scope or [`DocRef`] add/mutate/removal, or a
/// reparent), descend its subtree and recompute every [`FieldRef`] found.
/// Nothing beneath is sealed off: a terminating scope and a [`DocRef`] each
/// bound one document, and a ref may bind another.
/// The descent only *selects* refs; both facts are always produced by the shared
/// resolvers, and the equality guards absorb redundant recomputes.
///
/// The link half matters as much as the path half: a stale [`FieldOf`] is a
/// widget quietly writing its edits into the document it used to be under.
pub(super) fn update_field_bindings(
	mut commands: Commands,
	changed_scopes: Query<Entity, Changed<DocumentScope>>,
	changed_refs: Query<Entity, Changed<DocRef>>,
	reparented: Query<Entity, Changed<ChildOf>>,
	mut removed_scopes: RemovedComponents<DocumentScope>,
	mut removed_refs: RemovedComponents<DocRef>,
	children: Query<&Children>,
	has_document: Query<(), With<Document>>,
	docs: DocumentResolver,
	resolver: DocumentScopeQuery,
	has_ref: Query<&FieldRef>,
	links: Query<&FieldOf>,
	mut resolved: Query<&mut ResolvedFieldPath>,
) -> Result {
	let roots = changed_scopes
		.iter()
		.chain(changed_refs.iter())
		.chain(reparented.iter())
		.chain(removed_scopes.read())
		.chain(removed_refs.read());
	for root in roots {
		let mut stack = vec![root];
		while let Some(node) = stack.pop() {
			if let (Ok(field), Ok(mut slot)) =
				(has_ref.get(node), resolved.get_mut(node))
			{
				let document = docs.entity(node, &field.document);
				let next =
					resolver.resolved_path(node, &field.field_path, document);
				// equality guard: only dirty when the path actually changed
				if slot.field_path != next {
					slot.field_path = next;
				}
				// equality guard: only relink when the document actually changed
				if let Some(document) =
					FieldOf::linkable(node, document, &has_document)
					&& links.get(node).ok().map(|link| link.document)
						!= Some(document)
				{
					commands.entity(node).insert(FieldOf { document });
				}
			}
			if let Ok(kids) = children.get(node) {
				stack.extend(kids.iter());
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
		let mut world = DocumentPlugin::world();
		let doc = world
			.spawn(Document::new(value!({ "user": { "name": "Alice" } })))
			.id();
		// a DocumentScope ancestor scoping descendants into "user"
		let scope = world
			.spawn((ChildOf(doc), DocumentScope::new(FieldPath::new(["user"]))))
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
		let mut world = DocumentPlugin::world();
		let doc = world
			.spawn(Document::new(
				value!({ "user": { "address": { "city": "NYC" } } }),
			))
			.id();
		let outer = world
			.spawn((ChildOf(doc), DocumentScope::new(FieldPath::new(["user"]))))
			.id();
		let inner = world
			.spawn((
				ChildOf(outer),
				DocumentScope::new(FieldPath::new(["address"])),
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
		let mut world = DocumentPlugin::world();
		let doc = world.spawn(Document::new(value!({ "name": "top" }))).id();
		// an outer scope that would otherwise prefix "outer"
		let outer = world
			.spawn((
				ChildOf(doc),
				DocumentScope::new(FieldPath::new(["outer"])),
			))
			.id();
		// a terminating scope with an empty prefix seals off "outer"
		let sealed = world
			.spawn((ChildOf(outer), DocumentScope {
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
		let mut world = DocumentPlugin::world();
		let doc = world
			.spawn(Document::new(value!({
				"a": { "name": "from_a" },
				"b": { "name": "from_b" }
			})))
			.id();
		let scope = world
			.spawn((ChildOf(doc), DocumentScope::new(FieldPath::new(["a"]))))
			.id();
		let field = world
			.spawn((ChildOf(scope), Value::default(), FieldRef::new("name")))
			.id();
		world.update_local();
		read_value(&mut world, field).xpect_eq(Value::Str("from_a".into()));

		// mutate the ancestor scope, no document change
		world
			.entity_mut(scope)
			.get_mut::<DocumentScope>()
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
		let mut world = DocumentPlugin::world();
		let doc = world
			.spawn(Document::new(value!({
				"name": "root_name",
				"a": { "name": "from_a" }
			})))
			.id();
		let scope = world
			.spawn((ChildOf(doc), DocumentScope::new(FieldPath::new(["a"]))))
			.id();
		let field = world
			.spawn((ChildOf(scope), Value::default(), FieldRef::new("name")))
			.id();
		world.update_local();
		read_value(&mut world, field).xpect_eq(Value::Str("from_a".into()));

		// remove the scope: the ref resolves to the bare path
		world.entity_mut(scope).remove::<DocumentScope>();
		world.update_local();

		resolved_path(&mut world, field).xpect_eq(FieldPath::new(["name"]));
		read_value(&mut world, field).xpect_eq(Value::Str("root_name".into()));
	}

	/// An attribute entity lives outside the `ChildOf` tree (related to its
	/// element via [`AttributeOf`]). Its scope prefix and document must still
	/// resolve through the owning element, agreeing with a text binding to the
	/// same field under the same scope.
	#[crate::test]
	fn attribute_binding_scopes_through_its_element() {
		let mut world = DocumentPlugin::world();
		let doc = world
			.spawn(Document::new(value!({ "counter": { "count": 5i64 } })))
			.id();
		let scope = world
			.spawn((
				ChildOf(doc),
				DocumentScope::new(FieldPath::new(["counter"])),
			))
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
		// and reads the surrounding document, not an isolated empty one
		read_value(&mut world, text).xpect_eq(Value::Int(5));
		read_value(&mut world, attribute).xpect_eq(Value::Int(5));
	}

	#[crate::test]
	fn reparent_recomputes() {
		let mut world = DocumentPlugin::world();
		let doc = world
			.spawn(Document::new(value!({
				"a": { "name": "from_a" },
				"b": { "name": "from_b" }
			})))
			.id();
		let scope_a = world
			.spawn((ChildOf(doc), DocumentScope::new(FieldPath::new(["a"]))))
			.id();
		let scope_b = world
			.spawn((ChildOf(doc), DocumentScope::new(FieldPath::new(["b"]))))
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
		let mut world = DocumentPlugin::world();
		let doc = world
			.spawn(Document::new(value!({ "user": { "name": "old" } })))
			.id();
		let scope = world
			.spawn((ChildOf(doc), DocumentScope::new(FieldPath::new(["user"]))))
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
				 mut docs: DocumentQuery| {
					docs.with_field(subject, &field_ref, |value| {
						*value = Value::Str("new".into())
					})
					.unwrap();
				},
				(field, field_ref),
			)
			.unwrap();

		let document = world.entity(doc).get::<Document>().unwrap().0.clone();
		document.xpect_eq(value!({ "user": { "name": "new" } }));
	}
}
