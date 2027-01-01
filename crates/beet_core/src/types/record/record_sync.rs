//! Bidirectional record synchronization for field values.
//!
//! This module keeps [`Value`] components in sync with their associated
//! [`Record`] fields through [`FieldRef`], in both directions:
//!
//! - `sync_record_to_local` (record → [`Value`]): the read path.
//! - `sync_local_to_record` ([`Value`] → record): the symmetric write-back.
//!
//! Both directions gate on inequality, so once the two sides agree neither
//! writes and the loop settles. The read path is chained before the write-back,
//! so on initial insert the record's real value lands in the seeded [`Value`]
//! before write-back runs, and a same-pass conflict resolves record-wins.
//!
//! `Changed<Record>` is whole-record granularity, but the read path needs
//! per-field granularity: a write to one field dirties the record every other
//! field is bound to, and clobbering all of them would silently discard an edit
//! a sibling field was holding. [`SyncedValue`] records what the record last
//! held for each field, so the read path can tell a change to *this* field from
//! a change to its neighbour and only wins the former.
//!
//! It also breaks the echo. The read path's own write marks the local [`Value`]
//! changed, which the write-back would otherwise propagate straight back; once
//! the record has moved on that echo is a *stale* value overwriting a newer
//! one, and two fields bound to one list will undo each other's appends. A local
//! equal to its [`SyncedValue`] is exactly what the record already knows, so
//! the write-back has nothing to say about it.
//!
//! # Architecture
//!
//! The synchronization works through a relationship system:
//!
//! 1. When a [`FieldRef`] is inserted, an observer creates a [`FieldOf`]
//!    relationship pointing to the resolved record entity.
//!
//! 2. The [`Fields`] component on record entities tracks all field
//!    references that depend on it.
//!
//! 3. When a [`Record`] changes, the `sync_record_to_local` system iterates
//!    through all related [`FieldRef`] entities and updates their [`Value`].
//!
//! 4. When a synced [`Value`] changes, the `sync_local_to_record` system
//!    writes it back into the resolved record field.
//!
//! # Example
//!
//! ```ignore
//! use beet_core::prelude::*;
//!
//! let mut world = RecordPlugin::world();
//!
//! // Create a record with a value child
//! world.spawn((
//!     Record::inline(value!({ "score": 100i64 })),
//!     children![(Value::default(), FieldRef::new("score"))],
//! ));
//!
//! // After update, Value contains Str("100")
//! world.update_local();
//! ```

use crate::prelude::*;

/// Tracks every [`FieldRef`] associated with this [`Record`] entity.
///
/// This component is automatically managed through Bevy's relationship system.
/// The entity may or may not have been initialized with a [`Record`] -
/// the relationship is established based on [`RecordPath`] resolution.
#[derive(Component)]
#[relationship_target(relationship = FieldOf)]
pub struct Fields(Vec<Entity>);

/// What the record last held for this field, in either sync direction.
///
/// Runtime bookkeeping, deliberately not [`Reflect`](bevy::reflect::Reflect): it
/// is derived from the record and must not ride a scene round trip. Public
/// only because it appears in [`sync_record_to_local`]'s signature, which
/// external systems order against; nothing outside this module and the
/// write-back seam ([`RecordQuery::write_back`]) inserts it.
///
/// Without it the read path cannot distinguish "the record changed *this*
/// field" from "the record changed *some* field", and a self-bound action's
/// write is discarded whenever any neighbour dirtied the record in the same
/// window.
#[derive(Component)]
pub struct SyncedValue(pub(in crate::types::record) Value);

/// Attached to a [`FieldRef`] to track its associated [`Record`] entity.
///
/// This relationship is created when a [`FieldRef`] is inserted and allows
/// the record to find all text fields that depend on it for updates.
///
/// As [`FieldRef`] is immutable, this relationship is only added on insert
/// and removed when the [`FieldRef`] is removed.
///
/// `allow_self_referential` so a [`FieldRef`] co-located with its [`Record`]
/// (ie `(Record, FieldRef)` on one entity, as [`BlobStoreList`] does) still
/// links and syncs.
#[derive(Component)]
#[relationship(relationship_target = Fields, allow_self_referential)]
pub struct FieldOf {
	/// The entity holding the record or props this field references.
	#[relationship]
	pub record: Entity,
}

impl FieldOf {
	/// The resolved `record` when a field on `subject` may link to it now,
	/// `None` when linking must wait.
	///
	/// A self-link only forms when the entity actually owns a [`Record`] (ie a
	/// co-located `(Record, FieldRef)`, as [`BlobStoreList`] does). A
	/// self-resolving ref with no record yet (eg [`RecordPath::This`] with an
	/// [`OnMissing::Default`]) defers creation to write-back and must not link
	/// prematurely, else the read path would clobber its value.
	///
	/// Shared by the insert-time [`link_field_to_record`] and the reactive
	/// [`update_field_bindings`], so both establish the same link.
	pub(super) fn linkable(
		subject: Entity,
		field: &FieldRef,
		record: Entity,
		records: &RecordResolver,
	) -> Option<Entity> {
		(record != subject || records.holds(record, &field.record))
			.then_some(record)
	}
}

/// Observer that creates the [`FieldOf`] relationship when a [`FieldRef`] is
/// inserted, unless a disabling component ([`Held`]) holds it.
///
/// Resolves the [`RecordPath`] to find the actual record entity and
/// establishes the relationship so record changes can efficiently propagate to this field.
pub(super) fn link_field_to_record(
	ev: On<Insert<FieldRef>>,
	mut commands: Commands,
	fields: Query<&FieldRef>,
	records: RecordResolver,
) -> Result {
	// a held entity, a prefab's content cloned into another's, never binds:
	// its clone links as it lands
	let Ok(field) = fields.get(ev.entity) else {
		return Ok(());
	};
	let record = records.entity(ev.entity, &field.record);
	let Some(record) = FieldOf::linkable(ev.entity, field, record, &records)
	else {
		return Ok(());
	};
	commands.entity(ev.entity).insert(FieldOf { record });
	Ok(())
}

/// Observer that removes the [`FieldOf`] relationship and the derived
/// [`ResolvedFieldPath`] and [`SyncedValue`] when a [`FieldRef`] is removed.
///
/// All three are derived from the binding, so none outlives it. [`SyncedValue`]
/// in particular records what the record held for *that* field, and a record
/// of a field nothing points at any more is stale by construction.
pub(super) fn unlink_field_from_record(
	ev: On<Remove<FieldRef>>,
	mut commands: Commands,
) -> Result {
	commands
		.entity(ev.entity)
		.try_remove::<(FieldOf, ResolvedFieldPath, SyncedValue)>();
	Ok(())
}

/// Read path: when a [`Record`] or [`Props`] (`Host`) changes, update the
/// [`Value`] of every [`FieldRef`] bound to it, reading the scope-resolved
/// [`ResolvedFieldPath`]. The symmetric counterpart of
/// [`sync_local_to_record`].
///
/// Runs in `PreUpdate` to ensure values are synchronized before user systems run.
pub(crate) fn sync_record_to_local<Host: BoundHost>(
	mut commands: Commands,
	query: Populated<(&Host, &Fields), Changed<Host>>,
	mut text_fields: Query<(
		&FieldRef,
		&ResolvedFieldPath,
		&mut Value,
		Option<&mut SyncedValue>,
	)>,
) -> Result {
	for (doc, doc_fields) in query {
		for field in doc_fields.iter() {
			let Ok((field_ref, resolved, mut text, synced)) =
				text_fields.get_mut(field)
			else {
				continue;
			};
			// the entity's other host is another binding's
			if !Host::binds(&field_ref.record) {
				continue;
			}
			// skip if field not yet present (record may be uninitialized)
			let Ok(field_val) = doc.field_ref(&resolved.field_path) else {
				continue;
			};
			match synced {
				// the record holds what it held at the last sync, so this
				// `Changed<Record>` belongs to another field. Leave this one
				// alone: it may be carrying an edit write-back has yet to deliver.
				Some(synced) if synced.0 == *field_val => continue,
				Some(mut synced) => synced.0 = field_val.clone(),
				// no record yet, ie a freshly seeded field: the record wins, which
				// is what the read-before-write chaining has always given it.
				None => {
					commands
						.entity(field)
						.insert(SyncedValue(field_val.clone()));
				}
			}
			if *text != *field_val {
				// only clone if we have to
				*text = field_val.clone();
			}
		}
	}
	Ok(())
}

/// Second record → local sync, gated on a rebound field instead of a changed
/// record.
///
/// Rebinding recomputes a field's derived halves — its [`ResolvedFieldPath`]
/// (a scope change) or its [`FieldOf`] (a [`RecordRef`] change or a reparent) —
/// **without** dirtying any record, so [`sync_record_to_local`]'s `Fields`
/// fan-out never fires for it. This re-syncs those fields, reading each field's
/// record via [`FieldOf`].
///
/// What the record holds is noted as [`SyncedValue`] as it is there, so the
/// next write to a neighbour is not taken for news of this field, discarding
/// an edit it is holding.
pub(super) fn sync_rebound_fields(
	mut commands: Commands,
	changed: Populated<
		(Entity, &FieldRef, &FieldOf, &ResolvedFieldPath, &mut Value),
		Or<(Changed<ResolvedFieldPath>, Changed<FieldOf>)>,
	>,
	hosts: Query<HostRef>,
) -> Result {
	for (entity, field, field_of, resolved, mut value) in changed {
		let Some(host) = hosts
			.get(field_of.record)
			.ok()
			.and_then(|host| host_value(&field.record, host))
		else {
			continue;
		};
		let Ok(field_val) = host.field_ref(&resolved.field_path) else {
			continue;
		};
		commands
			.entity(entity)
			.insert(SyncedValue(field_val.clone()));
		if *value != *field_val {
			*value = field_val.clone();
		}
	}
	Ok(())
}

/// Schema read path: reconcile each field's local [`ValueSchema`] with its
/// document's [`DocumentSchema`], the schema-side analog of
/// [`sync_record_to_local`].
///
/// One-directional and lazy: schemas are effectively static after construction,
/// so this resolves a field's schema only on first link (`Added<FieldOf>`) or
/// when the record schema changes, never writing back.
///
/// - a field with no local schema is seeded from the record.
/// - a field with a local schema is asserted to match, erroring on mismatch so a
///   [`TypedFieldRef`] pointed at a differently-typed field is caught rather than
///   silently diverging.
///
/// A document with no [`DocumentSchema`], or a field whose path the schema does
/// not describe, leaves the field-local schema authoritative, mirroring how a
/// record with no value defers to the seeded [`Value`].
/// Run condition gating [`sync_schema`] to frames with a freshly-linked field or
/// a changed record schema, so it does not iterate every frame.
pub(super) fn schema_needs_sync(
	new_links: Query<(), Added<FieldOf>>,
	changed_schemas: Query<(), Changed<DocumentSchema>>,
) -> bool {
	!new_links.is_empty() || !changed_schemas.is_empty()
}

pub(super) fn sync_schema(
	mut commands: Commands,
	registry: Option<Res<SchemaRegistry>>,
	fields: Query<(
		Entity,
		&FieldRef,
		&FieldOf,
		&ResolvedFieldPath,
		Option<&ValueSchema>,
	)>,
	new_links: Query<(), Added<FieldOf>>,
	changed_schemas: Query<(), Changed<DocumentSchema>>,
	schemas: Query<(&DocumentSchema, Has<Props>)>,
) -> Result {
	let resolver = match registry.as_deref() {
		Some(registry) => SchemaResolver::default().with_schemas(registry),
		None => SchemaResolver::default(),
	};
	for (entity, field, field_of, resolved, local) in fields.iter() {
		// lazy: skip unless the field just linked or its record schema changed
		if !new_links.contains(entity)
			&& !changed_schemas.contains(field_of.record)
		{
			continue;
		}
		// a schema that does not resolve (a document still arriving, a def
		// id no registry in hand knows) leaves the field unseeded
		// nor does an instance's, its props', describe a record beside them
		let Some(schema) = schemas
			.get(field_of.record)
			.ok()
			.filter(|(_, is_instance)| *is_instance == field.record.is_props())
			.and_then(|(schema, _)| schema.schema.resolve(resolver).ok())
		else {
			continue;
		};
		// a path the schema does not describe leaves the local schema authoritative
		let Ok(field_schema) =
			schema.get_field_schema_in(resolver, &resolved.field_path)
		else {
			continue;
		};
		match local {
			Some(local) => {
				local.assert_matches(&field_schema, &resolved.field_path)?
			}
			None => {
				commands.entity(entity).insert(field_schema.into_owned());
			}
		}
	}
	Ok(())
}

/// Write-back: when a field-bound entity's local [`Value`] changes, propagate it
/// into the resolved record field. The symmetric counterpart of
/// [`sync_record_to_local`]; the equality guard on both directions is what
/// breaks the otherwise-infinite sync loop.
///
/// Gated by the control's [`WritePolicy`]: an [`Action`](WritePolicy::Action)
/// control is written by its action and never here, and a
/// [`Blur`](WritePolicy::Blur) control is left alone while its write is
/// [held](WriteHeld), the blur that releases it writing at once through
/// [`RecordQuery::write_back`].
pub(super) fn sync_local_to_record(
	changed: Populated<
		(
			Entity,
			&FieldRef,
			Ref<Value>,
			Option<&SyncedValue>,
			Option<&WritePolicy>,
		),
		(Changed<Value>, Without<WriteHeld>),
	>,
	mut records: RecordQuery,
) -> Result {
	for (entity, field, value, synced, policy) in changed.iter() {
		// a freshly added Null carries no signal: it must neither clobber a
		// field another binding wrote this pass, nor race a sibling's deferred
		// record creation (the write-back is iteration-order independent).
		if value.is_added() && value.is_null() {
			continue;
		}
		if policy == Some(&WritePolicy::Action) {
			continue;
		}
		records.write_back(entity, field, &value, synced)?;
	}
	Ok(())
}

#[cfg(test)]
mod test {
	use super::*;

	#[crate::test]
	fn link_creates_relationship() {
		let mut world = RecordPlugin::world();

		let card = world.spawn(Record::inline(value!({ "x": "value" }))).id();
		let text = world
			.spawn((ChildOf(card), Value::default(), FieldRef::new("x")))
			.id();

		world.update_local();

		// FieldOf should point to the card
		let field_of = world.entity(text).get::<FieldOf>().unwrap();
		field_of.record.xpect_eq(card);

		// Record entity should have Fields tracking the text entity
		let fields = world.entity(card).get::<Fields>().unwrap();
		fields
			.iter()
			.collect::<Vec<_>>()
			.contains(&text)
			.xpect_true();
	}

	/// A record landing after the binding beside it resolved elsewhere, as a
	/// body's components land in key order (`fieldRef` before `record`), is
	/// the one it binds (regression: a `bx:for` list built no rows).
	#[crate::test]
	fn a_record_landing_late_is_bound() {
		let mut world = RecordPlugin::world();
		let list = world.spawn((Value::default(), FieldRef::new("x"))).id();
		world.update_local();
		world
			.entity_mut(list)
			.insert(Record::inline(value!({ "x": "late" })));
		world.update_local();
		world
			.entity(list)
			.get::<FieldOf>()
			.unwrap()
			.record
			.xpect_eq(list);
		world
			.entity(list)
			.get::<Value>()
			.unwrap()
			.clone()
			.xpect_eq(Value::Str("late".into()));
	}

	/// A binding with no record in reach writes an inline one onto its home,
	/// the root of the document that wrote it, never its tree's root.
	#[crate::test]
	fn an_inline_record_lands_on_its_home() {
		let mut world = RecordPlugin::world();
		let tree = world.spawn_empty().id();
		let home = world.spawn(ChildOf(tree)).id();
		let field = world
			.spawn((
				ChildOf(home),
				InlineHome(home),
				FieldRef::new("count").with_init(0),
			))
			.id();
		world.update_local();
		world.entity(tree).contains::<Record>().xpect_false();
		world
			.entity(home)
			.get::<Record>()
			.unwrap()
			.value
			.clone()
			.xpect_eq(value!({ "count": 0 }));
		world
			.entity(field)
			.get::<FieldOf>()
			.unwrap()
			.record
			.xpect_eq(home);
	}

	/// A record a binding made is its own document's: one of a document built
	/// beneath it later makes its own, as it would had they been built
	/// together, while a record authored above both is shared.
	#[crate::test]
	fn an_implied_record_is_its_documents() {
		let mut world = RecordPlugin::world();
		let outer = world.spawn_empty().id();
		// a document's root and a count bound within it
		let build = |world: &mut World, init: i64| {
			let home = world.spawn(ChildOf(outer)).id();
			world.spawn((
				ChildOf(home),
				InlineHome(home),
				FieldRef::new("count").with_init(init),
			));
			home
		};
		world.spawn((
			ChildOf(outer),
			InlineHome(outer),
			FieldRef::new("count").with_init(1),
		));
		world.update_local();
		let inner = build(&mut world, 2);
		world.update_local();
		for (entity, count) in [(outer, 1), (inner, 2)] {
			world
				.get::<Record>(entity)
				.unwrap()
				.value
				.xpect_eq(value!({ "count": count }));
		}
		// authored above, it is in reach of both
		world
			.entity_mut(outer)
			.remove::<ImpliedRecord>()
			.insert(Record::inline(value!({ "count": 7 })));
		let late = build(&mut world, 3);
		world.update_local();
		world.entity(late).contains::<Record>().xpect_false();
	}

	/// Fields initialized in one pass share the record they create, each
	/// `=init` its default, so a later write is told from one (regression:
	/// the last to land replaced the record the others had made).
	#[crate::test]
	fn inits_share_the_record_they_create() {
		let mut world = RecordPlugin::world();
		let home = world
			.spawn(children![
				FieldRef::new("count").with_init(0),
				FieldRef::new(FieldPath::parse("user.name")).with_init("Ada"),
			])
			.id();
		world.update_local();
		let both = value!({ "count": 0, "user": { "name": "Ada" } });
		world
			.get::<Record>(home)
			.unwrap()
			.value
			.xpect_eq(both.clone());
		world.get::<RecordDefault>(home).unwrap().0.xpect_eq(both);
		// one landing later joins the default too
		world.spawn((ChildOf(home), FieldRef::new("late").with_init(5)));
		world
			.get_mut::<Record>(home)
			.unwrap()
			.value
			.set_path(&[FieldSegment::key("count")], 2)
			.unwrap();
		world.update_local();
		let record = world.get::<Record>(home).unwrap();
		record.value.field("late").unwrap().xpect_eq(Value::Int(5));
		record
			.value
			.diff(&world.get::<RecordDefault>(home).unwrap().0)
			.xpect_eq(Some(value!({ "count": 2 })));
	}

	#[crate::test]
	fn unlink_removes_relationship() {
		let mut world = RecordPlugin::world();

		let card = world.spawn(Record::inline(value!({ "x": "value" }))).id();
		let text = world
			.spawn((ChildOf(card), Value::default(), FieldRef::new("x")))
			.id();

		world.update_local();

		// Verify relationship exists
		world.entity(text).contains::<FieldOf>().xpect_true();

		// Remove the FieldRef
		world.entity_mut(text).remove::<FieldRef>();
		world.update_local();

		// FieldOf should be gone
		world.entity(text).contains::<FieldOf>().xpect_false();
	}

	#[crate::test]
	fn resolves_root_document_path() {
		let mut world = RecordPlugin::world();

		let root = world
			.spawn(Record::inline(value!({ "root_val": "from_root" })))
			.id();
		let child = world.spawn(ChildOf(root)).id();
		let text = world
			.spawn((
				ChildOf(child),
				Value::default(),
				FieldRef::new("root_val").with_record(RecordPath::Root),
			))
			.id();

		world.update_local();

		// Should resolve to root, not immediate parent
		let field_of = world.entity(text).get::<FieldOf>().unwrap();
		field_of.record.xpect_eq(root);

		// Value should be updated
		let content = world.entity(text).get::<Value>().unwrap().clone();
		content.xpect_eq(Value::Str("from_root".into()));
	}

	#[crate::test]
	fn resolves_card_document_path() {
		let mut world = RecordPlugin::world();

		// Root record
		let root = world.spawn(Record::default()).id();
		// Nested record in the middle
		let card = world
			.spawn((
				ChildOf(root),
				Record::inline(value!({ "card_val": "from_card" })),
			))
			.id();
		// Nested child
		let child = world.spawn(ChildOf(card)).id();
		let text = world
			.spawn((
				ChildOf(child),
				Value::default(),
				FieldRef::new("card_val"), // Default is RecordPath::Ancestor
			))
			.id();

		world.update_local();

		// Should resolve to card, not root
		let field_of = world.entity(text).get::<FieldOf>().unwrap();
		field_of.record.xpect_eq(card);

		let content = world.entity(text).get::<Value>().unwrap().clone();
		content.xpect_eq(Value::Str("from_card".into()));
	}

	#[crate::test]
	fn ancestor_skips_props_document() {
		let mut world = RecordPlugin::world();
		let doc = world
			.spawn(Record::inline(value!({ "name": "user_doc" })))
			.id();
		// props between the record and the field
		let store = world
			.spawn((ChildOf(doc), Props(value!({ "name": "props_doc" }))))
			.id();
		let text = world
			.spawn((ChildOf(store), Value::default(), FieldRef::new("name")))
			.id();
		world.update_local();

		// Ancestor resolution passed the props by
		let field_of = world.entity(text).get::<FieldOf>().unwrap();
		field_of.record.xpect_eq(doc);
		world
			.entity(text)
			.get::<Value>()
			.unwrap()
			.clone()
			.xpect_eq(Value::Str("user_doc".into()));
	}

	#[crate::test]
	fn resolves_props_document_path() {
		let mut world = RecordPlugin::world();
		let doc = world
			.spawn(Record::inline(value!({ "name": "user_doc" })))
			.id();
		let store = world
			.spawn((ChildOf(doc), Props(value!({ "name": "props_doc" }))))
			.id();
		let text = world
			.spawn((
				ChildOf(store),
				Value::default(),
				FieldRef::new("name").with_record(RecordPath::Props),
			))
			.id();
		world.update_local();

		// Props resolution targeted the store, not the user doc
		let field_of = world.entity(text).get::<FieldOf>().unwrap();
		field_of.record.xpect_eq(store);
		world
			.entity(text)
			.get::<Value>()
			.unwrap()
			.clone()
			.xpect_eq(Value::Str("props_doc".into()));
	}

	#[crate::test]
	fn nested_props_documents_do_not_leak() {
		let mut world = RecordPlugin::world();
		// outer store -> inner store: each Props ref resolves its nearest store
		let outer = world.spawn(Props(value!({ "name": "outer" }))).id();
		let inner = world
			.spawn((ChildOf(outer), Props(value!({ "name": "inner" }))))
			.id();
		let inner_field = world
			.spawn((
				ChildOf(inner),
				Value::default(),
				FieldRef::new("name").with_record(RecordPath::Props),
			))
			.id();
		let outer_field = world
			.spawn((
				ChildOf(outer),
				Value::default(),
				FieldRef::new("name").with_record(RecordPath::Props),
			))
			.id();
		world.update_local();

		world
			.entity(inner_field)
			.get::<Value>()
			.unwrap()
			.clone()
			.xpect_eq(Value::Str("inner".into()));
		world
			.entity(outer_field)
			.get::<Value>()
			.unwrap()
			.clone()
			.xpect_eq(Value::Str("outer".into()));
	}

	#[crate::test]
	fn resolves_entity_document_path() {
		let mut world = RecordPlugin::world();

		// Explicit entity reference
		let target = world
			.spawn(Record::inline(value!({ "explicit": "target_doc" })))
			.id();

		// Unrelated entity with value
		let text = world
			.spawn((
				Value::default(),
				FieldRef::new("explicit")
					.with_record(RecordPath::Entity(target)),
			))
			.id();

		world.update_local();

		let field_of = world.entity(text).get::<FieldOf>().unwrap();
		field_of.record.xpect_eq(target);

		let content = world.entity(text).get::<Value>().unwrap().clone();
		content.xpect_eq(Value::Str("target_doc".into()));
	}

	#[crate::test]
	fn handles_null_field_value() {
		let mut world = RecordPlugin::world();

		world.spawn((Record::inline(value!({ "nullable": null })), children![
			(Value::Str("initial".into()), FieldRef::new("nullable"))
		]));

		world.update_local();

		let synced: Vec<_> = world
			.query_once::<(&Value, &FieldRef)>()
			.iter()
			.map(|(val, _)| (*val).clone())
			.collect();
		synced[0].xpect_eq(Value::Null);
	}

	#[crate::test]
	fn handles_array_field_value() {
		let mut world = RecordPlugin::world();

		world.spawn((
			Record::inline(value!({ "items": [1i64, 2i64, 3i64] })),
			children![(Value::default(), FieldRef::new("items"))],
		));

		world.update_local();

		let synced: Vec<_> = world
			.query_once::<(&Value, &FieldRef)>()
			.iter()
			.map(|(val, _)| (*val).clone())
			.collect();
		synced[0].xpect_eq(Value::new_list([1, 2, 3]));
	}

	#[crate::test]
	fn handles_bool_field_value() {
		let mut world = RecordPlugin::world();

		world.spawn((Record::inline(value!({ "flag": true })), children![(
			Value::default(),
			FieldRef::new("flag")
		)]));

		world.update_local();

		let synced: Vec<_> = world
			.query_once::<(&Value, &FieldRef)>()
			.iter()
			.map(|(val, _)| (*val).clone())
			.collect();
		synced[0].xpect_eq(Value::Bool(true));
	}

	/// Read the resolved record field of `field` as seen from `entity`.
	fn read_field(
		world: &mut World,
		entity: Entity,
		field: &FieldRef,
	) -> Value {
		world
			.run_system_cached_with(
				|In((entity, field)): In<(Entity, FieldRef)>,
				 docs: RecordQuery| {
					docs.get(entity, &field.record)
						.unwrap()
						.field_ref(&field.field_path)
						.unwrap()
						.clone()
				},
				(entity, field.clone()),
			)
			.unwrap()
	}

	/// Read the local [`Value`] of `entity`.
	fn read_value(world: &mut World, entity: Entity) -> Value {
		world.entity(entity).get::<Value>().unwrap().clone()
	}

	#[crate::test]
	fn value_change_writes_document() {
		let mut world = RecordPlugin::world();
		let doc = world.spawn(Record::inline(value!({ "name": "old" }))).id();
		let child = world
			.spawn((ChildOf(doc), Value::default(), FieldRef::new("name")))
			.id();
		world.update_local();

		// read path loaded the record value into the local Value
		read_value(&mut world, child).xpect_eq(Value::Str("old".into()));

		// mutate the local Value, write-back should reach the record
		*world.entity_mut(child).get_mut::<Value>().unwrap() =
			Value::Str("new".into());
		world.update_local();

		read_field(&mut world, child, &FieldRef::new("name"))
			.xpect_eq(Value::Str("new".into()));
	}

	#[crate::test]
	fn converges_in_one_pass_no_loop() {
		let mut world = RecordPlugin::world();
		let doc = world.spawn(Record::inline(value!({ "name": "old" }))).id();
		let child = world
			.spawn((ChildOf(doc), Value::default(), FieldRef::new("name")))
			.id();
		world.update_local();

		*world.entity_mut(child).get_mut::<Value>().unwrap() =
			Value::Str("new".into());
		world.update_local();

		// after a single pass both sides agree
		let field = FieldRef::new("name");
		read_field(&mut world, child, &field)
			.xpect_eq(Value::Str("new".into()));
		read_value(&mut world, child).xpect_eq(Value::Str("new".into()));

		// further passes must not drift or oscillate
		for _ in 0..3 {
			world.update_local();
			read_field(&mut world, child, &field)
				.xpect_eq(Value::Str("new".into()));
			read_value(&mut world, child).xpect_eq(Value::Str("new".into()));
		}
	}

	#[crate::test]
	fn document_wins_same_pass_conflict() {
		let mut world = RecordPlugin::world();
		let doc = world
			.spawn(Record::inline(value!({ "name": "start" })))
			.id();
		let child = world
			.spawn((ChildOf(doc), Value::default(), FieldRef::new("name")))
			.id();
		world.update_local();

		// mutate both sides to different values in the same pass
		world.entity_mut(doc).get_mut::<Record>().unwrap().value =
			value!({ "name": "from_doc" });
		*world.entity_mut(child).get_mut::<Value>().unwrap() =
			Value::Str("from_value".into());
		world.update_local();

		// read-first ordering: the record write wins
		read_field(&mut world, child, &FieldRef::new("name"))
			.xpect_eq(Value::Str("from_doc".into()));
		read_value(&mut world, child).xpect_eq(Value::Str("from_doc".into()));
	}

	/// A write to one field dirties the record every other field is bound to.
	/// The neighbour must not lose the edit it is holding, which is what the
	/// whole-record `Changed` filter used to cost it.
	#[crate::test]
	fn a_neighbours_write_does_not_discard_a_local_edit() {
		let mut world = RecordPlugin::world();
		let doc = world
			.spawn(Record::inline(value!({ "a": "a0", "b": "b0" })))
			.id();
		let field_a = world
			.spawn((ChildOf(doc), Value::default(), FieldRef::new("a")))
			.id();
		let field_b = world
			.spawn((ChildOf(doc), Value::default(), FieldRef::new("b")))
			.id();
		world.update_local();

		// a lands first, leaving the record dirty
		*world.entity_mut(field_a).get_mut::<Value>().unwrap() =
			Value::Str("a1".into());
		world.update_local();
		// b is edited while that dirt is still fresh, which is the whole trap
		*world.entity_mut(field_b).get_mut::<Value>().unwrap() =
			Value::Str("b1".into());
		world.update_local();
		world.update_local();

		read_field(&mut world, field_a, &FieldRef::new("a"))
			.xpect_eq(Value::Str("a1".into()));
		read_field(&mut world, field_b, &FieldRef::new("b"))
			.xpect_eq(Value::Str("b1".into()));
	}

	/// A field bound once its record had settled holds its edit over the first
	/// write to a neighbour, as one bound beside the record does.
	#[crate::test]
	fn a_neighbours_write_leaves_a_late_fields_edit() {
		let mut world = RecordPlugin::world();
		let doc = world
			.spawn(Record::inline(value!({ "a": "a0", "b": "b0" })))
			.id();
		let field_a = world
			.spawn((ChildOf(doc), Value::default(), FieldRef::new("a")))
			.id();
		world.update_local();
		world.update_local();
		let field_b = world
			.spawn((
				ChildOf(doc),
				Value::default(),
				FieldRef::new("b"),
				WritePolicy::Blur,
				WriteHeld,
			))
			.id();
		world.update_local();
		let value = |world: &World| {
			world.entity(field_b).get::<Value>().unwrap().clone()
		};
		value(&world).xpect_eq(Value::str("b0"));

		*world.entity_mut(field_b).get_mut::<Value>().unwrap() =
			Value::str("b1");
		*world.entity_mut(field_a).get_mut::<Value>().unwrap() =
			Value::str("a1");
		world.update_local();
		world.update_local();
		value(&world).xpect_eq(Value::str("b1"));
	}

	/// Two appends to one list, one pass apart, both land. A guestbook signed
	/// twice in quick succession used to keep only the first entry.
	#[crate::test]
	fn successive_writes_all_land() {
		let mut world = RecordPlugin::world();
		let doc = world.spawn(Record::inline(value!({ "list": [] }))).id();
		let field = world
			.spawn((ChildOf(doc), Value::default(), FieldRef::new("list")))
			.id();
		world.update_local();

		for entry in ["one", "two", "three"] {
			world
				.entity_mut(field)
				.get_mut::<Value>()
				.unwrap()
				.as_list_mut_or_init()
				.unwrap()
				.push(Value::str(entry));
			world.update_local();
		}

		read_field(&mut world, field, &FieldRef::new("list"))
			.xpect_eq(value!(["one", "two", "three"]));
	}

	/// Two bindings on one field, one writing and one only reading, as a route
	/// that appends beside a route that lists. The reader is updated by the read
	/// path, which marks its local changed; if the write-back then echoes that
	/// value it lands *after* the writer's next append and silently undoes it.
	#[crate::test]
	fn a_reader_does_not_echo_a_stale_value_over_a_writer() {
		let mut world = RecordPlugin::world();
		let doc = world.spawn(Record::inline(value!({ "list": [] }))).id();
		let writer = world
			.spawn((ChildOf(doc), Value::default(), FieldRef::new("list")))
			.id();
		let reader = world
			.spawn((ChildOf(doc), Value::default(), FieldRef::new("list")))
			.id();
		world.update_local();

		for entry in ["one", "two", "three"] {
			world
				.entity_mut(writer)
				.get_mut::<Value>()
				.unwrap()
				.as_list_mut_or_init()
				.unwrap()
				.push(Value::str(entry));
			world.update_local();
		}
		world.update_local();

		let expected = value!(["one", "two", "three"]);
		read_field(&mut world, writer, &FieldRef::new("list"))
			.xpect_eq(expected.clone());
		read_value(&mut world, reader).xpect_eq(expected);
	}

	/// Re-pointing an entity at a different field loads the new field, rather
	/// than leaving it showing the old one's value.
	#[crate::test]
	fn repointing_a_field_loads_the_new_one() {
		let mut world = RecordPlugin::world();
		let doc = world
			.spawn(Record::inline(value!({ "a": "a0", "b": "b0" })))
			.id();
		let field = world
			.spawn((ChildOf(doc), Value::default(), FieldRef::new("a")))
			.id();
		world.update_local();
		read_value(&mut world, field).xpect_eq(Value::Str("a0".into()));

		world.entity_mut(field).remove::<FieldRef>();
		world.entity_mut(field).insert(FieldRef::new("b"));
		world.update_local();
		world.update_local();

		read_value(&mut world, field).xpect_eq(Value::Str("b0".into()));
	}

	#[crate::test]
	fn value_seeds_missing_field() {
		let mut world = RecordPlugin::world();
		// record present but missing the "name" field
		let doc = world.spawn(Record::inline(value!({ "other": 1i64 }))).id();
		let child = world
			.spawn((ChildOf(doc), Value::default(), FieldRef::new("name")))
			.id();
		// settle the seed so the record's changed flag ages out before the edit
		world.update_local();
		world.update_local();

		*world.entity_mut(child).get_mut::<Value>().unwrap() =
			Value::Str("seeded".into());
		world.update_local();

		read_field(&mut world, child, &FieldRef::new("name"))
			.xpect_eq(Value::Str("seeded".into()));
	}

	#[crate::test]
	fn emit_error_missing_field_skipped() {
		let mut world = RecordPlugin::world();
		let doc = world.spawn(Record::inline(value!({ "other": 1i64 }))).id();
		let child = world
			.spawn((
				ChildOf(doc),
				Value::default(),
				FieldRef::new("name").error_on_missing(),
			))
			.id();
		world.update_local();

		// mutating the local Value must not error or touch the record
		*world.entity_mut(child).get_mut::<Value>().unwrap() =
			Value::Str("ignored".into());
		world.update_local();

		let record = world.entity(doc).get::<Record>().unwrap().value.clone();
		record.xpect_eq(value!({ "other": 1i64 }));
	}

	#[crate::test]
	fn no_document_init_creates() {
		let mut world = RecordPlugin::world();
		// a lone FieldRef child with Init resolving via This, no ancestor Record
		let child = world
			.spawn((
				Value::default(),
				FieldRef::new("name").with_record(RecordPath::This),
			))
			.id();
		world.update_local();

		*world.entity_mut(child).get_mut::<Value>().unwrap() =
			Value::Str("created".into());
		world.update_local();

		// write-back materialized a Record on the resolved entity
		world.entity(child).contains::<Record>().xpect_true();
		read_field(
			&mut world,
			child,
			&FieldRef::new("name").with_record(RecordPath::This),
		)
		.xpect_eq(Value::Str("created".into()));
	}

	#[crate::test]
	fn no_document_emit_error_skips() {
		let mut world = RecordPlugin::world();
		let child = world
			.spawn((
				Value::default(),
				FieldRef::new("name")
					.with_record(RecordPath::This)
					.error_on_missing(),
			))
			.id();
		world.update_local();

		*world.entity_mut(child).get_mut::<Value>().unwrap() =
			Value::Str("ignored".into());
		world.update_local();

		// no Record conjured anywhere
		world.entity(child).contains::<Record>().xpect_false();
		world.query_once::<&Record>().is_empty().xpect_true();
	}

	#[crate::test]
	fn bidirectional_round_trip() {
		let mut world = RecordPlugin::world();
		let doc = world
			.spawn(Record::inline(value!({ "name": "start" })))
			.id();
		let child = world
			.spawn((ChildOf(doc), Value::default(), FieldRef::new("name")))
			.id();

		// record → Value (read path)
		world.update_local();
		read_value(&mut world, child).xpect_eq(Value::Str("start".into()));

		// Value → record (write-back)
		*world.entity_mut(child).get_mut::<Value>().unwrap() =
			Value::Str("edited".into());
		world.update_local();
		read_field(&mut world, child, &FieldRef::new("name"))
			.xpect_eq(Value::Str("edited".into()));

		// record → Value again, proving the loop is alive in both directions
		world.entity_mut(doc).get_mut::<Record>().unwrap().value =
			value!({ "name": "reloaded" });
		world.update_local();
		read_value(&mut world, child).xpect_eq(Value::Str("reloaded".into()));
	}

	/// Clearing a bound field reaches the record: a widget that empties its
	/// value writes `null`, it does not silently keep the old one.
	///
	/// The write-back's one exception is the *freshly added* null every field is
	/// seeded with, which carries no signal and must not clobber the record
	/// before the read path has filled it. A later null is a real edit.
	#[crate::test]
	fn clearing_a_field_reaches_the_document() {
		let mut world = RecordPlugin::world();
		let doc = world.spawn(Record::inline(value!({ "name": "old" }))).id();
		let child = world
			.spawn((ChildOf(doc), Value::default(), FieldRef::new("name")))
			.id();
		world.update_local();
		// the seeded null was inert: the read path won
		read_field(&mut world, child, &FieldRef::new("name"))
			.xpect_eq(Value::Str("old".into()));

		// clearing the local value reaches the record as a real null
		*world.entity_mut(child).get_mut::<Value>().unwrap() = Value::Null;
		world.update_local();
		read_field(&mut world, child, &FieldRef::new("name"))
			.xpect_eq(Value::Null);

		// and it stays cleared: nothing restores the old value
		world.update_local();
		read_value(&mut world, child).xpect_eq(Value::Null);
	}

	/// Reparenting a bound field under a different record rebinds it. The link
	/// is derived from ancestry, so a stale one is a widget quietly writing its
	/// edits into the record it used to be under.
	#[crate::test]
	fn reparenting_rebinds_the_document() {
		let mut world = RecordPlugin::world();
		let first = world
			.spawn(Record::inline(value!({ "name": "first" })))
			.id();
		let second = world
			.spawn(Record::inline(value!({ "name": "second" })))
			.id();
		let child = world
			.spawn((ChildOf(first), Value::default(), FieldRef::new("name")))
			.id();
		world.update_local();
		read_value(&mut world, child).xpect_eq(Value::Str("first".into()));

		world.entity_mut(child).insert(ChildOf(second));
		world.update_local();

		world
			.entity(child)
			.get::<FieldOf>()
			.unwrap()
			.record
			.xpect_eq(second);
		read_value(&mut world, child).xpect_eq(Value::Str("second".into()));

		// an edit lands in the new record, leaving the old one untouched
		*world.entity_mut(child).get_mut::<Value>().unwrap() =
			Value::Str("edited".into());
		world.update_local();
		world
			.entity(second)
			.get::<Record>()
			.unwrap()
			.value
			.clone()
			.xpect_eq(value!({ "name": "edited" }));
		world
			.entity(first)
			.get::<Record>()
			.unwrap()
			.value
			.clone()
			.xpect_eq(value!({ "name": "first" }));
	}

	#[cfg(feature = "json")]
	#[crate::test]
	fn schema_seeds_untyped_field() {
		#[derive(Reflect)]
		#[allow(dead_code)]
		struct SyncCountDoc {
			count: i64,
		}

		let mut world = RecordPlugin::world();
		// an untyped field beneath a schema-bearing record
		world.spawn((
			Record::default(),
			DocumentSchema::of::<SyncCountDoc>(),
			children![(Value::default(), FieldRef::new("count"))],
		));
		world.update_local();

		// sync_schema seeded the field-local ValueSchema from the record schema
		world
			.query_once::<&ValueSchema>()
			.iter()
			.map(|schema| (*schema).clone())
			.collect::<Vec<_>>()
			.xpect_eq(vec![ValueSchema::of::<i64>()]);
	}

	/// A control bound inside a shape its record names by id or by document
	/// takes that field's schema, so an inline edit is of the right type.
	#[cfg(feature = "json")]
	#[crate::test]
	fn schema_seeds_a_field_of_a_named_shape() {
		#[derive(Reflect)]
		#[allow(dead_code)]
		struct SyncTone {
			depth: i64,
		}
		let tone = def_id!("com.example.palette#tone");
		for reference in [
			ValueSchema::Ref(SchemaRef::Def(tone.clone())),
			ValueSchema::document(fwd_path!("Tone.bsx")),
		] {
			let mut world = RecordPlugin::world();
			let mut registry = SchemaRegistry::default();
			registry.insert(tone.clone(), ValueSchema::of::<SyncTone>());
			registry.insert_located(
				fwd_path!("Tone.bsx"),
				ValueSchema::of::<SyncTone>(),
			);
			world.insert_resource(registry);
			world.spawn((
				Record::default(),
				DocumentSchema::new(ValueSchema::Struct(StructSchema {
					fields: vec![NamedFieldSchema::new("tone", reference)],
					..default()
				})),
				children![(
					Value::default(),
					FieldRef::new(FieldPath::parse("tone.depth"))
				)],
			));
			world.update_local();
			world
				.query_once::<&ValueSchema>()
				.iter()
				.map(|schema| (*schema).clone())
				.collect::<Vec<_>>()
				.xpect_eq(vec![ValueSchema::of::<i64>()]);
		}
	}

	/// The write-back gates on the control's [`WritePolicy`]: a held `Blur`
	/// edit stays local until released, when `write_back` lands it at once;
	/// an `Action` control is never written by the sync at all.
	#[crate::test]
	fn the_policy_gates_the_write_back() {
		let mut world = RecordPlugin::world();
		let doc = world
			.spawn(Record::inline(value!({ "count": 1, "key": "a" })))
			.id();
		let held = world
			.spawn((
				ChildOf(doc),
				Value::default(),
				FieldRef::new("count"),
				WritePolicy::Blur,
				WriteHeld,
			))
			.id();
		let action = world
			.spawn((
				ChildOf(doc),
				Value::default(),
				FieldRef::new("key"),
				WritePolicy::Action,
			))
			.id();
		world.update_local();

		*world.entity_mut(held).get_mut::<Value>().unwrap() = Value::Int(2);
		*world.entity_mut(action).get_mut::<Value>().unwrap() = Value::str("b");
		world.update_local();
		world
			.entity(doc)
			.get::<Record>()
			.unwrap()
			.value
			.clone()
			.xpect_eq(value!({ "count": 1, "key": "a" }));

		// the release: what the blur runs, landing the held edit at once
		world.entity_mut(held).remove::<WriteHeld>();
		world
			.run_system_once::<_, Result, _>(
				move |mut docs: RecordQuery,
				      fields: Query<(
					&FieldRef,
					&Value,
					Option<&SyncedValue>,
				)>|
				      -> Result {
					let (field, value, synced) = fields.get(held)?;
					docs.write_back(held, field, value, synced)
				},
			)
			.unwrap()
			.unwrap();
		world
			.entity(doc)
			.get::<Record>()
			.unwrap()
			.value
			.clone()
			.xpect_eq(value!({ "count": 2, "key": "a" }));
		// ...and the next pass has nothing more to say about it
		world.update_local();
		world
			.entity(doc)
			.get::<Record>()
			.unwrap()
			.value
			.clone()
			.xpect_eq(value!({ "count": 2, "key": "a" }));
	}
}
