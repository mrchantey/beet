//! [`RecordRef`]: the relation binding a subtree's fields into a foreign record.
use crate::prelude::*;

/// The record every [`FieldRef`] beneath this entity binds into: the source
/// half of the [`RecordRefs`] relationship.
///
/// [`RecordPath::Ancestor`], the default, walks up until it finds a record.
/// A `RecordRef` on that walk ends it, redirecting the whole subtree at the entity
/// it targets wherever that entity lives in the tree, so a form nested anywhere
/// edits a record it is not under: the schema editor binding the record a
/// schema document is read into, or a row's detail form binding that row's
/// slice of a seed's.
///
/// It is the only markup-authorable way to name a foreign record; the
/// [`RecordPath::Entity`] it resolves to is resolution's output, never an
/// authored input. Target it by `bx:ref`, exactly like `StoreRef`:
///
/// ```html
/// <Entity bx:ref="schema" {schema.bundle()}/>
/// <SchemaEditor {RecordRef($entity:schema)}/>
/// ```
///
/// A `RecordRef` co-located with a [`Record`] wins over it: the redirect is
/// deliberate where the storage is incidental.
///
/// ## Loud, never a fallback
///
/// Ending the walk is the point. Nothing falls back to the ancestor record, so
/// a target that answers no [`Record`] binds a subtree that syncs nothing
/// rather than one that writes its edits into the host record. The moment such
/// a field is written the write fails naming the relation, instead of creating a
/// stray record at the target ([`RecordQuery::with_field`]).
///
/// Reads stay lenient because a record legitimately arrives late (a store read
/// resolving frames after the tree is built); a target that never answers one is
/// caught by the first write.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Reflect, Component)]
#[reflect(Component, Relationship)]
#[relationship(relationship_target = RecordRefs, allow_self_referential)]
pub struct RecordRef(#[entities] pub Entity);

impl RecordRef {
	/// The entity holding the record this subtree is bound to.
	pub fn record(&self) -> Entity { self.0 }
}

/// Every subtree bound to this record: the target half of the [`RecordRef`]
/// relationship, on the record entity.
///
/// Doubles as the mark that makes a missing record loud. An entity nothing
/// declared may have a record created on it by an initializing [`FieldRef`];
/// an entity a `RecordRef` names was declared to already be one, so the same write
/// is an error there.
#[derive(Debug, Default, Reflect, Component)]
#[reflect(Component)]
#[relationship_target(relationship = RecordRef)]
pub struct RecordRefs(Vec<Entity>);

#[cfg(all(test, feature = "json"))]
mod test {
	use crate::prelude::*;

	/// The local [`Value`] of `entity`.
	fn read_value(world: &mut World, entity: Entity) -> Value {
		world.entity(entity).get::<Value>().unwrap().clone()
	}

	/// A world with a `host` record and a detached `foreign` record, the
	/// two-record shape every test here binds across.
	fn worlds() -> (World, Entity, Entity) {
		let mut world = RecordPlugin::world();
		let host = world.spawn(Record::inline(value!({ "name": "host" }))).id();
		let foreign = world
			.spawn(Record::inline(value!({ "name": "foreign" })))
			.id();
		(world, host, foreign)
	}

	#[crate::test]
	fn binds_the_targeted_document() {
		let (mut world, host, foreign) = worlds();
		// the ref sits under the host record, but reads the foreign one
		let subtree = world.spawn((ChildOf(host), RecordRef(foreign))).id();
		let field = world
			.spawn((ChildOf(subtree), Value::default(), FieldRef::new("name")))
			.id();
		world.update_local();

		world
			.entity(field)
			.get::<FieldOf>()
			.unwrap()
			.record
			.xpect_eq(foreign);
		read_value(&mut world, field).xpect_eq(Value::Str("foreign".into()));
	}

	/// The redirect is a write path too: an edit lands in the targeted record
	/// and never touches the host the widget is nested under.
	#[crate::test]
	fn writes_reach_the_targeted_document() {
		let (mut world, host, foreign) = worlds();
		let subtree = world.spawn((ChildOf(host), RecordRef(foreign))).id();
		let field = world
			.spawn((ChildOf(subtree), Value::default(), FieldRef::new("name")))
			.id();
		world.update_local();

		*world.entity_mut(field).get_mut::<Value>().unwrap() =
			Value::Str("edited".into());
		world.update_local();

		world
			.entity(foreign)
			.get::<Record>()
			.unwrap()
			.value
			.clone()
			.xpect_eq(value!({ "name": "edited" }));
		// the host record the subtree is nested under is untouched
		world
			.entity(host)
			.get::<Record>()
			.unwrap()
			.value
			.clone()
			.xpect_eq(value!({ "name": "host" }));
	}

	/// A tree built apart, a scope of a place under a `RecordRef`, binds the
	/// record that relation names, as anything resolved by ancestry is.
	#[crate::test]
	fn binds_through_a_scope() {
		let (mut world, host, foreign) = worlds();
		let place = world.spawn((ChildOf(host), RecordRef(foreign))).id();
		let page = world.spawn(ScopeOf(place)).id();
		let field = world
			.spawn((ChildOf(page), Value::default(), FieldRef::new("name")))
			.id();
		world.update_local();

		world
			.entity(field)
			.get::<FieldOf>()
			.unwrap()
			.record
			.xpect_eq(foreign);
		read_value(&mut world, field).xpect_eq(Value::Str("foreign".into()));
	}

	/// The nearest declaration wins, so a `RecordRef` inside a `RecordRef` subtree
	/// rebinds its own descendants without leaking outward.
	#[crate::test]
	fn nearest_ref_wins() {
		let (mut world, host, foreign) = worlds();
		let inner_doc = world
			.spawn(Record::inline(value!({ "name": "inner" })))
			.id();
		let outer = world.spawn((ChildOf(host), RecordRef(foreign))).id();
		let inner = world.spawn((ChildOf(outer), RecordRef(inner_doc))).id();
		let outer_field = world
			.spawn((ChildOf(outer), Value::default(), FieldRef::new("name")))
			.id();
		let inner_field = world
			.spawn((ChildOf(inner), Value::default(), FieldRef::new("name")))
			.id();
		world.update_local();

		read_value(&mut world, outer_field)
			.xpect_eq(Value::Str("foreign".into()));
		read_value(&mut world, inner_field)
			.xpect_eq(Value::Str("inner".into()));
	}

	/// A `RecordRef` added above existing refs rebinds them: the link is derived,
	/// so a stale one would silently keep writing the host record.
	#[crate::test]
	fn added_ref_rebinds_existing_fields() {
		let (mut world, host, foreign) = worlds();
		let subtree = world.spawn(ChildOf(host)).id();
		let field = world
			.spawn((ChildOf(subtree), Value::default(), FieldRef::new("name")))
			.id();
		world.update_local();
		read_value(&mut world, field).xpect_eq(Value::Str("host".into()));

		world.entity_mut(subtree).insert(RecordRef(foreign));
		world.update_local();

		world
			.entity(field)
			.get::<FieldOf>()
			.unwrap()
			.record
			.xpect_eq(foreign);
		read_value(&mut world, field).xpect_eq(Value::Str("foreign".into()));
	}

	/// Removing the declaration re-resolves the subtree to the ancestor walk.
	#[crate::test]
	fn removed_ref_rebinds_to_the_ancestor() {
		let (mut world, host, foreign) = worlds();
		let subtree = world.spawn((ChildOf(host), RecordRef(foreign))).id();
		let field = world
			.spawn((ChildOf(subtree), Value::default(), FieldRef::new("name")))
			.id();
		world.update_local();
		read_value(&mut world, field).xpect_eq(Value::Str("foreign".into()));

		world.entity_mut(subtree).remove::<RecordRef>();
		world.update_local();

		world
			.entity(field)
			.get::<FieldOf>()
			.unwrap()
			.record
			.xpect_eq(host);
		read_value(&mut world, field).xpect_eq(Value::Str("host".into()));
	}

	/// A scope above the declaration belongs to the host record's namespace,
	/// so it must not prefix paths into the foreign one; a scope beneath it must.
	#[crate::test]
	fn scopes_stop_at_the_declaration() {
		let mut world = RecordPlugin::world();
		let host = world
			.spawn(Record::inline(value!({ "outer": { "name": "host" } })))
			.id();
		let foreign = world
			.spawn(Record::inline(value!({
				"name": "foreign",
				"inner": { "name": "scoped" }
			})))
			.id();
		let outer_scope = world
			.spawn((ChildOf(host), FieldScope::new(FieldPath::new(["outer"]))))
			.id();
		let subtree =
			world.spawn((ChildOf(outer_scope), RecordRef(foreign))).id();
		let unscoped = world
			.spawn((ChildOf(subtree), Value::default(), FieldRef::new("name")))
			.id();
		let inner_scope = world
			.spawn((
				ChildOf(subtree),
				FieldScope::new(FieldPath::new(["inner"])),
			))
			.id();
		let scoped = world
			.spawn((
				ChildOf(inner_scope),
				Value::default(),
				FieldRef::new("name"),
			))
			.id();
		world.update_local();

		// the host's "outer" prefix stopped at the declaration
		read_value(&mut world, unscoped).xpect_eq(Value::Str("foreign".into()));
		// a scope inside the subtree still applies, in the foreign namespace
		read_value(&mut world, scoped).xpect_eq(Value::Str("scoped".into()));
	}

	/// A target that answers no record syncs nothing rather than falling back,
	/// and the first write names the relation instead of creating a stray
	/// record there.
	#[crate::test]
	#[should_panic = "RecordRef"]
	fn a_target_with_no_document_fails_the_write() {
		let mut world = RecordPlugin::world();
		let host = world.spawn(Record::inline(value!({ "name": "host" }))).id();
		// a `bx:ref` naming a node that never carried a record
		let dangling = world.spawn_empty().id();
		let subtree = world.spawn((ChildOf(host), RecordRef(dangling))).id();
		let field = world
			.spawn((ChildOf(subtree), Value::default(), FieldRef::new("name")))
			.id();
		world.update_local();
		// no silent fallback: the host record did not answer the read
		read_value(&mut world, field).xpect_eq(Value::Null);

		*world.entity_mut(field).get_mut::<Value>().unwrap() =
			Value::Str("edited".into());
		world.update_local();
	}
}
