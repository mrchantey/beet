use crate::prelude::*;
use bevy::reflect::Typed;

/// Read-only resolver of a [`RecordPath`] to the entity owning (or destined
/// to own) the record or props.
///
/// Split from [`RecordQuery`] so syncs holding their own [`Record`] access
/// (eg [`sync_source_field_refs`](super::sync_source_field_refs)) can resolve
/// paths without conflicting borrows.
#[derive(SystemParam)]
pub struct RecordResolver<'w, 's> {
	traverse: ElementTraverseQuery<'w, 's>,
	/// the walk a record is inherited along, through any [`ScopeOf`], and
	/// the [`RecordRef`] ending it
	record_refs: AncestorQuery<'w, 's, &'static RecordRef>,
	/// whether each record is an [`ImpliedRecord`]
	records: Query<'w, 's, Has<ImpliedRecord>, With<Record>>,
	/// each element a [`RecordProducer`] produces the record of
	producers: Query<'w, 's, (), With<RecordProducer>>,
	/// the element an attribute entity belongs to
	attributes: Query<'w, 's, &'static AttributeOf>,
	props: Query<'w, 's, (), With<Props>>,
	/// each element's attribute entities, one of a root holding the props
	/// of a document nothing instantiates
	attributes_of: Query<'w, 's, &'static Attributes>,
	homes: Query<'w, 's, &'static InlineHome>,
}

impl RecordResolver<'_, '_> {
	/// `entity` then each entity a record is inherited from, nearest first:
	/// [`AncestorQuery`]'s walk, the global entity never appended.
	pub fn ancestors_inclusive(
		&self,
		entity: Entity,
	) -> impl '_ + Iterator<Item = Entity> {
		self.record_refs.ancestors_inclusive(entity)
	}

	/// The record `entity`'s [`RecordRef`] binds, if it holds one.
	pub fn record_ref(&self, entity: Entity) -> Option<Entity> {
		self.record_refs
			.query()
			.get(entity)
			.ok()
			.map(RecordRef::record)
	}

	/// Resolve a [`RecordPath`] to the actual entity that owns the record.
	pub fn entity(&self, subject: Entity, path: &RecordPath) -> Entity {
		match path {
			RecordPath::Root => self.traverse.root(subject),
			// nearest ancestor record along the inherited walk, an instance's
			// props being no record and another document's implied one not
			// ours. A `RecordRef` ends the walk at the record it targets, and
			// wins over a `Record` on the same entity: the redirect is
			// deliberate, the storage incidental.
			RecordPath::Ancestor => {
				let home = self
					.ancestors_inclusive(subject)
					.find_map(|entity| self.homes.get(entity).ok())
					.map(|home| home.0);
				// a producer's own fields read the record above it
				let producer = self
					.attributes
					.get(subject)
					.map(|attribute| **attribute)
					.unwrap_or(subject)
					.xmap(|element| {
						self.producers.contains(element).then_some(element)
					});
				self.ancestors_inclusive(subject)
					.filter(|entity| Some(*entity) != producer)
					.find_map(|entity| match self.record_ref(entity) {
						Some(record) => Some(record),
						None => self
							.records
							.get(entity)
							.is_ok_and(|implied| {
								!implied
									|| home.is_none_or(|home| home == entity)
							})
							.then_some(entity),
					})
					.or(home)
					.unwrap_or_else(|| self.traverse.root(subject))
			}
			// nearest instance above, ie what its [`Instance`] passed, else
			// the props a document nothing instantiates holds in an
			// attribute of its root, its fields' defaults
			RecordPath::Props => self
				.traverse
				.ancestors_inclusive(subject)
				.find(|entity| self.props.contains(*entity))
				.unwrap_or_else(|| {
					let root = self.traverse.root(subject);
					self.attributes_of
						.get(root)
						.into_iter()
						.flat_map(|attributes| attributes.iter())
						.find(|attribute| self.props.contains(*attribute))
						.unwrap_or(root)
				}),
			RecordPath::PropsOf(entity) | RecordPath::Entity(entity) => *entity,
			RecordPath::This => subject,
		}
	}

	/// Whether `entity` holds what a binding to `path` is to, its [`Props`] or
	/// its [`Record`].
	pub(super) fn holds(&self, entity: Entity, path: &RecordPath) -> bool {
		match path.is_props() {
			true => self.props.contains(entity),
			false => self.records.contains(entity),
		}
	}

	/// Resolve a [`RecordPath`] starting *above* `subject` (its parent), for
	/// tag-site bindings whose subject entity carries the template's own
	/// props. A parentless subject resolves from itself.
	pub fn entity_above(&self, subject: Entity, path: &RecordPath) -> Entity {
		self.traverse
			.parent(subject)
			.unwrap_or(subject)
			.xmap(|start| self.entity(start, path))
	}
}

/// System parameter for working with records and props.
///
/// Provides convenient methods for accessing and modifying the value a
/// [`FieldRef`] binds, with automatic entity resolution based on
/// [`RecordPath`].
#[derive(SystemParam)]
pub struct RecordQuery<'w, 's> {
	resolver: RecordResolver<'w, 's>,
	records: Query<'w, 's, &'static mut Record>,
	props: Query<'w, 's, &'static mut Props>,
	/// Each record's default, which an `=init` joins as it lands.
	defaults: Query<'w, 's, &'static mut RecordDefault>,
	schemas: Query<'w, 's, &'static DocumentSchema>,
	/// Entities a [`RecordRef`] declared to *be* a record, so a write to one
	/// that answered none fails naming the relation instead of creating a
	/// stray record there.
	declared: Query<'w, 's, (), With<RecordRefs>>,
	/// Shared upward resolver for the [`FieldScope`] prefix, so reads and
	/// writes scope through the same walk.
	scopes: FieldScopeQuery<'w, 's>,
	/// The shapes a reference resolves to, so a record naming
	/// its shape indirectly type-checks a write like an inline one.
	schema_registry: Option<Res<'w, SchemaRegistry>>,
	commands: Commands<'w, 's>,
}

impl<'w, 's> RecordQuery<'w, 's> {
	/// Resolve a [`RecordPath`] to the actual entity that owns the record.
	pub fn entity(&self, subject: Entity, path: &RecordPath) -> Entity {
		self.resolver.entity(subject, path)
	}

	/// The value of the record or props at `path` from `entity`.
	pub fn get(&self, entity: Entity, path: &RecordPath) -> Result<&Value> {
		self.value(self.entity(entity, path), path)
	}

	/// The value of the record or props at `path` from `subject`, mutably.
	pub fn get_mut(
		&mut self,
		subject: Entity,
		path: &RecordPath,
	) -> Result<Mut<'_, Value>> {
		let entity = self.entity(subject, path);
		self.value_mut(entity, path)
	}

	/// The entity `field` of `subject` binds, and the path of the field there,
	/// every [`FieldScope`] between them applied.
	fn resolve(
		&self,
		subject: Entity,
		field: &FieldRef,
	) -> (Entity, FieldPath) {
		let entity = self.entity(subject, &field.record);
		let path = self.scopes.resolved_path(
			subject,
			&field.field_path,
			&field.record,
			entity,
		);
		(entity, path)
	}

	/// The value of the record or props on `entity`, whichever `path` names.
	fn value(&self, entity: Entity, path: &RecordPath) -> Result<&Value> {
		match path.is_props() {
			true => self.props.get(entity)?.value(),
			false => self.records.get(entity)?.value(),
		}
		.xok()
	}

	/// The value of the record or props on `entity`, whichever `path` names,
	/// mutably, its change marking the component holding it.
	fn value_mut(
		&mut self,
		entity: Entity,
		path: &RecordPath,
	) -> Result<Mut<'_, Value>> {
		match path.is_props() {
			true => self
				.props
				.get_mut(entity)?
				.map_unchanged(|props| &mut props.0),
			false => self
				.records
				.get_mut(entity)?
				.map_unchanged(|record| &mut record.value),
		}
		.xok()
	}

	/// The schema `entity` declares for what a binding to `path` is to: its
	/// props' where it is an instance, whatever record it also holds, and its
	/// record's otherwise.
	fn schema(
		&self,
		entity: Entity,
		path: &RecordPath,
	) -> Option<&DocumentSchema> {
		(path.is_props() == self.props.contains(entity))
			.then(|| self.schemas.get(entity).ok())
			.flatten()
	}

	/// Clone a field's [`Value`] out of its record, the read twin of
	/// [`Self::with_field`]: same record resolution, same scope prefix, same
	/// [`FieldRef::on_missing`] policy, but the record is never touched so a
	/// read cannot dirty it.
	///
	/// A record or field that does not exist answers with the
	/// [`OnMissing::Default`] seed, ie `[]` for a list field, without writing
	/// it back.
	pub fn field_value(
		&mut self,
		subject: Entity,
		field: &FieldRef,
	) -> Result<Value> {
		let (record_entity, field_path) = self.resolve(subject, field);
		match self
			.value(record_entity, &field.record)
			.ok()
			.and_then(|doc| doc.field_ref(&field_path).ok())
		{
			Some(value) => value.clone().xok(),
			None => match &field.on_missing {
				OnMissing::Default(value) => value.clone().xok(),
				// a read holds no schema for a zero, and an error policy is
				// an error
				OnMissing::Error | OnMissing::Zero => {
					Err(RecordError::ObjectKeyNotFound {
						key: format!("{field_path}"),
						path: field_path,
					}
					.into())
				}
			},
		}
	}

	/// Execute a function with a mutable reference to a field.
	///
	/// If the record or field doesn't exist and [`FieldRef::on_missing`] is set to initialize,
	/// they will be initialized with the specified value. Otherwise an error is returned.
	pub fn with_field<Out>(
		&mut self,
		subject: Entity,
		field: &FieldRef,
		func: impl FnOnce(&mut Value) -> Out,
	) -> Result<Out> {
		self.with_slot(subject, field, true, func)
	}

	/// Write `value` at `field`, creating its record and the path to it where
	/// they are missing.
	///
	/// The write of a caller that declares no default, ie a script naming a
	/// field nothing binds: unlike [`Self::with_field`] the
	/// [`RecordDefault`] is left as it was, so the first write of such a
	/// field differs from it and is stored as any other.
	pub fn write_field(
		&mut self,
		subject: Entity,
		field: &FieldRef,
		value: Value,
	) -> Result {
		self.with_slot(subject, field, false, |slot| *slot = value)
	}

	/// Put back what the record's default holds at `field`, nothing where it
	/// holds nothing, so the record stores nothing there and an author's later
	/// default shows. A record that is not there is left so.
	///
	/// ## Errors
	/// Errors at an item of a list, which has no key to unset.
	pub fn unset_field(&mut self, subject: Entity, field: &FieldRef) -> Result {
		let (record_entity, field_path) = self.resolve(subject, field);
		let base = self.defaults.get(record_entity).ok().cloned();
		if self.value(record_entity, &field.record).is_err() {
			return Ok(());
		}
		self.value_mut(record_entity, &field.record)?
			.unset_field(&field_path, base.as_ref().map(|base| &base.0))
	}

	/// Run `func` over the slot `field` names, created from its
	/// [`FieldRef::on_missing`] where missing, which `declares` that init the
	/// record's default as well.
	fn with_slot<Out>(
		&mut self,
		subject: Entity,
		field: &FieldRef,
		declares: bool,
		func: impl FnOnce(&mut Value) -> Out,
	) -> Result<Out> {
		// resolve the scope prefix fresh, so writes are reactive by construction
		let (record_entity, field_path) = self.resolve(subject, field);

		// an init is the record's default, never what was written over it
		if declares
			&& let OnMissing::Default(init_value) = &field.on_missing
			&& !field.record.is_props()
			&& self
				.value(record_entity, &field.record)
				.is_ok_and(|value| value.field_ref(&field_path).is_err())
			&& let Ok(mut default) = self.defaults.get_mut(record_entity)
		{
			default.0.init_field(&field_path, init_value).ok();
		}

		if let Ok(mut doc) = self.value_mut(record_entity, &field.record) {
			let value = if let Ok(value) = doc.field_ref_mut(&field_path) {
				value
			} else if let OnMissing::Default(init_value) = &field.on_missing {
				doc.init_field(&field_path, init_value)?
			} else {
				return Err(RecordError::ObjectKeyNotFound {
					path: field_path.clone(),
					key: format!("{:?}", field_path),
				}
				.into());
			};
			Ok(func(value))
		} else if field.record.is_props() {
			bevybail!(
				"entity {record_entity} holds no `Props`, so the prop \
				 {field_path} has nowhere to be written"
			)
		} else if self.declared.contains(record_entity) {
			// a `RecordRef` names a record that must already exist; creating one
			// here would silently answer the widget with an empty record while
			// the real one sits elsewhere.
			bevybail!(
				"`RecordRef` targets entity {record_entity}, which has no `Record`. \
				 Give the targeted entity a record, or point the relation at \
				 the entity that carries one.\nWriting field {}",
				field_path
			)
		} else if let OnMissing::Default(init_value) = &field.on_missing {
			// create an inline record and run the method with it
			let mut record = Record::default();
			record.init_field(&field_path, init_value)?;
			let default = RecordDefault(match declares {
				true => record.value.clone(),
				false => Record::default().value,
			});
			let out = func(record.field_ref_mut(&field_path)?);
			// a tree released before the queue applies (a per-request layout
			// once rendered) takes the record with it, and one another field
			// created in the same pass is joined rather than replaced
			self.commands.entity(record_entity).queue_silenced(
				move |mut entity: EntityWorldMut| {
					if let Some(mut existing) = entity.get_mut::<Record>() {
						existing.value.merge(record.value);
						if let Some(mut existing) =
							entity.get_mut::<RecordDefault>()
						{
							existing.0.merge(default.0);
						}
					} else {
						entity.insert((record, default, ImpliedRecord));
					}
				},
			);
			Ok(out)
		} else {
			Err(RecordError::ObjectKeyNotFound {
				path: field_path.clone(),
				key: format!("{:?}", field_path),
			}
			.into())
		}
	}

	/// Land a bound entity's local `value` in the field it binds, unless the
	/// record already holds it: the write-back for one entity, the body
	/// `sync_local_to_record` runs per changed local and what a released
	/// [`WritePolicy::Blur`] edit runs at once, before whatever took the focus
	/// reads the record.
	///
	/// `synced` is the entity's [`SyncedValue`]: a local equal to it is the read
	/// path's own write echoing back, which propagated would push a stale value
	/// over whatever the record has since gained. A field the record lacks
	/// is created per [`FieldRef::on_missing`], and a record that does not
	/// exist only when the ref initializes on missing.
	pub fn write_back(
		&mut self,
		entity: Entity,
		field: &FieldRef,
		value: &Value,
		synced: Option<&SyncedValue>,
	) -> Result {
		if synced.is_some_and(|synced| synced.0 == *value) {
			return OK;
		}
		let (record_entity, field_path) = self.resolve(entity, field);
		// equality guard + policy, computed while the read borrow is live;
		// the guard reads the scope-resolved path, the write scopes internally
		let should_write = match self.value(record_entity, &field.record) {
			Ok(doc) => match doc.field_ref(&field_path) {
				// field exists: write only when the value differs
				Ok(field_val) => *field_val != *value,
				// field missing: create it unless the ref opts out
				Err(_) => !matches!(field.on_missing, OnMissing::Error),
			},
			// no record: create one only when the ref initializes on missing,
			// props being an instance's to create
			Err(_) => {
				!field.record.is_props()
					&& matches!(field.on_missing, OnMissing::Default(_))
			}
		};
		if should_write {
			let new = value.clone();
			self.with_field(entity, field, move |slot| *slot = new)?;
			// record what the record now holds, so the next read path can tell
			// this write apart from a neighbour's; tolerant, since a released
			// `Blur` write may be the last act of a despawning control
			self.commands
				.entity(entity)
				.try_insert(super::record_sync::SyncedValue(value.clone()));
		}
		OK
	}

	/// The schema the record declares at `field`, or `None` when it declares
	/// none, cannot resolve it yet, or does not describe that path.
	///
	/// The read twin of [`assert_field_type`](Self::assert_field_type), for a
	/// widget generated *from* a schema: the record is the one authority on
	/// the shape of its own value, so a widget that names no schema reads the
	/// one it is bound to rather than restating it. `None` is the ordinary
	/// still-arriving case, not a failure.
	pub fn field_schema(
		&self,
		subject: Entity,
		field: &FieldRef,
	) -> Option<ValueSchema> {
		let (record_entity, field_path) = self.resolve(subject, field);
		let resolver = self.resolver();
		let schema = self
			.schema(record_entity, &field.record)?
			.schema
			.resolve(resolver)
			.ok()?;
		schema
			.get_field_schema_in(resolver, &field_path)
			.ok()
			.map(|schema| schema.into_owned())
	}

	/// The resolver a record schema resolves its indirections through.
	fn resolver(&self) -> SchemaResolver<'_> {
		match &self.schema_registry {
			Some(registry) => SchemaResolver::default().with_schemas(registry),
			None => SchemaResolver::default(),
		}
	}

	/// Type-check a write of `T` against the document's [`DocumentSchema`].
	///
	/// Passes silently when the record has no schema.
	fn assert_field_type<T: Typed>(
		&mut self,
		subject: Entity,
		field: &FieldRef,
	) -> Result {
		// schema paths are authored against the resolved (absolute) path
		let (record_entity, field_path) = self.resolve(subject, field);
		if let Some(schema) = self.schema(record_entity, &field.record) {
			schema.assert_field_type::<T>(self.resolver(), &field_path)?;
		}
		Ok(())
	}

	/// Type-check a list-item write of `T` against the record's
	/// [`DocumentSchema`]. Passes silently when the document has no schema.
	fn assert_list_item_type<T: Typed>(
		&mut self,
		subject: Entity,
		field: &FieldRef,
	) -> Result {
		// schema paths are authored against the resolved (absolute) path
		let (record_entity, field_path) = self.resolve(subject, field);
		if let Some(schema) = self.schema(record_entity, &field.record) {
			schema.assert_list_item_type::<T>(self.resolver(), &field_path)?;
		}
		Ok(())
	}

	/// Set a field to a typed value, type-checked against the record schema.
	pub fn set_field_typed<T>(
		&mut self,
		subject: Entity,
		field: &FieldRef,
		value: &T,
	) -> Result
	where
		T: Serialize + Typed,
	{
		self.assert_field_type::<T>(subject, field)?;
		let new_value = Value::from_serde(value)?;
		self.with_field(subject, field, move |slot| *slot = new_value)
	}

	/// Append a typed value to a list field, type-checked against the record
	/// schema. Coerces a missing or null field into an empty list first.
	pub fn push_field<T>(
		&mut self,
		subject: Entity,
		field: &FieldRef,
		value: &T,
	) -> Result
	where
		T: Serialize + Typed,
	{
		self.assert_list_item_type::<T>(subject, field)?;
		let value = Value::from_serde(value)?;
		self.with_field(subject, field, move |slot| -> Result {
			slot.as_list_mut_or_init()?.push(value);
			Ok(())
		})?
	}

	/// Insert a typed value at an index of a list field, clamping out-of-range
	/// indices to the list length. Type-checked against the record schema and
	/// coerces a missing or null field into an empty list first.
	pub fn insert_at_field<T>(
		&mut self,
		subject: Entity,
		field: &FieldRef,
		index: usize,
		value: &T,
	) -> Result
	where
		T: Serialize + Typed,
	{
		self.assert_list_item_type::<T>(subject, field)?;
		let value = Value::from_serde(value)?;
		self.with_field(subject, field, move |slot| -> Result {
			let list = slot.as_list_mut_or_init()?;
			let index = index.min(list.len());
			list.insert(index, value);
			Ok(())
		})?
	}
}


#[cfg(all(test, feature = "json"))]
mod test {
	use super::*;

	/// A field written where no record exists yet creates one, and an
	/// entity released before that lands (a per-request layout once
	/// rendered) takes it with it rather than failing the queue.
	#[crate::test]
	fn a_released_entity_takes_its_new_record() {
		let mut world = CorePlugin::world();
		let entity = world.spawn_empty().id();
		world
			.run_system_cached_with(
				|In(entity): In<Entity>,
				 mut commands: Commands,
				 mut docs: RecordQuery| {
					commands.entity(entity).despawn();
					docs.with_field(
						entity,
						&FieldRef::new("open").with_init(false),
						|_| {},
					)
					.unwrap();
				},
				entity,
			)
			.unwrap();
		world.get_entity(entity).is_err().xpect_true();
	}

	#[crate::test]
	fn record_query_get_and_get_mut() {
		let mut world = CorePlugin::world();
		let entity =
			world.spawn(Record::inline(value!({ "value": 42i64 }))).id();

		// Test get
		world
			.run_system_cached_with(
				|In(entity): In<Entity>, query: RecordQuery| {
					let doc = query.get(entity, &RecordPath::Ancestor).unwrap();
					doc.field_ref(&[FieldSegment::key("value")])
						.unwrap()
						.as_i64()
						.unwrap()
						.xpect_eq(42);
				},
				entity,
			)
			.unwrap();

		// Test get_mut
		world
			.run_system_cached_with(
				|In(entity): In<Entity>, mut query: RecordQuery| {
					let mut doc =
						query.get_mut(entity, &RecordPath::Ancestor).unwrap();
					let val = doc
						.field_ref_mut(&[FieldSegment::key("value")])
						.unwrap();
					*val = Value::Int(100);
				},
				entity,
			)
			.unwrap();

		// Verify mutation
		world
			.run_system_cached_with(
				|In(entity): In<Entity>, query: RecordQuery| {
					let doc = query.get(entity, &RecordPath::Ancestor).unwrap();
					doc.read_field::<i64>(&[FieldSegment::key("value")])
						.unwrap()
						.xpect_eq(100);
				},
				entity,
			)
			.unwrap();
	}

	#[crate::test]
	fn record_query_with_field() {
		let mut world = CorePlugin::world();
		let entity =
			world.spawn(Record::inline(value!({ "count": 5i64 }))).id();

		let field = FieldRef::new("count");

		world
			.run_system_cached_with(
				|In((entity, field)): In<(Entity, FieldRef)>,
				 mut query: RecordQuery| {
					query
						.with_field(entity, &field, |value| {
							let current = value.as_i64().unwrap();
							*value = Value::Int(current + 1);
						})
						.unwrap();
				},
				(entity, field.clone()),
			)
			.unwrap();

		world
			.run_system_cached_with(
				|In(entity): In<Entity>, query: RecordQuery| {
					let doc = query.get(entity, &RecordPath::Ancestor).unwrap();
					doc.read_field::<i64>(&[FieldSegment::key("count")])
						.unwrap()
						.xpect_eq(6);
				},
				entity,
			)
			.unwrap();
	}

	#[crate::test]
	fn record_query_with_field_initializes() {
		let mut world = CorePlugin::world();
		let entity = world.spawn_empty().id();

		let field = FieldRef::new("new_field");

		world
			.run_system_cached_with(
				|In((entity, field)): In<(Entity, FieldRef)>,
				 mut query: RecordQuery| {
					query
						.with_field(entity, &field, |value| {
							*value = Value::Str("created".into());
						})
						.unwrap();
				},
				(entity, field.clone()),
			)
			.unwrap();

		world
			.run_system_cached_with(
				|In(entity): In<Entity>, query: RecordQuery| {
					let doc = query.get(entity, &RecordPath::Ancestor).unwrap();
					doc.read_field::<String>(&[FieldSegment::key("new_field")])
						.unwrap()
						.xpect_eq("created");
				},
				entity,
			)
			.unwrap();
	}

	#[crate::test]
	fn record_query_resolve_card() {
		let mut world = CorePlugin::world();
		let card = world
			.spawn(Record::inline(value!({ "card_data": "test" })))
			.id();
		let child = world.spawn(ChildOf(card)).id();

		world
			.run_system_cached_with(
				|In(entity): In<Entity>, query: RecordQuery| {
					let doc = query.get(entity, &RecordPath::Ancestor).unwrap();
					doc.read_field::<String>(&[FieldSegment::key("card_data")])
						.unwrap()
						.xpect_eq("test");
				},
				child,
			)
			.unwrap();
	}

	#[crate::test]
	fn record_query_resolve_root() {
		let mut world = CorePlugin::world();
		let root = world
			.spawn(Record::inline(value!({ "root_data": "root_test" })))
			.id();
		let child = world.spawn(ChildOf(root)).id();

		world
			.run_system_cached_with(
				|In(entity): In<Entity>, query: RecordQuery| {
					let doc = query.get(entity, &RecordPath::Root).unwrap();
					doc.read_field::<String>(&[FieldSegment::key("root_data")])
						.unwrap()
						.xpect_eq("root_test");
				},
				child,
			)
			.unwrap();
	}

	/// A palette whose swatch names its tone by `tone`, over a tone holding a
	/// depth, a list, a list named by id and the tone beneath it. The swatch
	/// is named by id itself, as a collection names the schema of its rows.
	fn palette(tone: ValueSchema) -> (SchemaRegistry, DocumentSchema) {
		let layers = def_id!("com.example.palette#layers");
		let shape = ValueSchema::Struct(StructSchema {
			fields: vec![
				NamedFieldSchema::new("depth", ValueSchema::of::<i64>()),
				NamedFieldSchema::new(
					"layers",
					ValueSchema::Ref(SchemaRef::Def(layers.clone())),
				),
				NamedFieldSchema::new(
					"notes",
					ValueSchema::of::<Option<Vec<String>>>(),
				),
				NamedFieldSchema::new(
					"beneath",
					ValueSchema::Optional(Box::new(tone.clone())),
				),
			],
			..default()
		});
		let swatch = def_id!("com.example.palette#swatch");
		let mut registry = SchemaRegistry::default();
		registry
			.insert(layers, ValueSchema::of::<Vec<String>>())
			.insert(def_id!("com.example.palette#tone"), shape.clone())
			.insert(
				swatch.clone(),
				ValueSchema::Struct(StructSchema {
					fields: vec![NamedFieldSchema::new("tone", tone)],
					..default()
				}),
			);
		registry.insert_located(fwd_path!("Tone.bsx"), shape);
		(
			registry,
			DocumentSchema::new(ValueSchema::Ref(SchemaRef::Def(swatch))),
		)
	}

	/// The tone of a [`palette`], by its def id.
	fn tone_by_id() -> ValueSchema {
		ValueSchema::Ref(SchemaRef::Def(def_id!("com.example.palette#tone")))
	}

	/// Run `write` against a swatch record, returning how it was answered and
	/// what the record then holds.
	fn write_swatch<M>(
		tone: ValueSchema,
		write: impl 'static + Send + Sync + IntoSystem<In<Entity>, Result, M>,
	) -> (Result, Value) {
		let (registry, schema) = palette(tone);
		let mut world = CorePlugin::world();
		world.insert_resource(registry);
		let entity = world
			.spawn((
				Record::inline(value!({
					"tone": {
						"depth": 1,
						"layers": [],
						"beneath": { "depth": 2, "layers": [] }
					}
				})),
				schema,
			))
			.id();
		let result = world.run_system_once_with(write, entity).unwrap();
		let value = world.get::<Record>(entity).unwrap().value.clone();
		(result, value)
	}

	/// The field at `path` of `value`, a written swatch.
	fn field_at(value: &Value, path: &str) -> Value {
		value.field_ref(&FieldPath::parse(path)).unwrap().clone()
	}

	/// A typed write reaches the field of a shape another schema names by id,
	/// and is still checked against it.
	#[crate::test]
	fn a_typed_write_reaches_a_shape_named_by_id() {
		let (result, value) = write_swatch(
			tone_by_id(),
			|entity: In<Entity>, mut query: RecordQuery| {
				query.set_field_typed(
					*entity,
					&FieldRef::new(FieldPath::parse("tone.depth")),
					&7i64,
				)
			},
		);
		result.unwrap();
		field_at(&value, "tone.depth").xpect_eq(Value::Int(7));

		let (result, value) = write_swatch(
			tone_by_id(),
			|entity: In<Entity>, mut query: RecordQuery| {
				query.set_field_typed(
					*entity,
					&FieldRef::new(FieldPath::parse("tone.depth")),
					&"deep".to_string(),
				)
			},
		);
		result
			.unwrap_err()
			.to_string()
			.xpect_contains("Mismatch at `tone.depth`");
		field_at(&value, "tone.depth").xpect_eq(Value::Int(1));
	}

	/// As by id, for a shape named by the document declaring its fields.
	#[crate::test]
	fn a_typed_write_reaches_a_shape_named_by_its_document() {
		let tone = || ValueSchema::document(fwd_path!("Tone.bsx"));
		let (result, value) = write_swatch(
			tone(),
			|entity: In<Entity>, mut query: RecordQuery| {
				query.set_field_typed(
					*entity,
					&FieldRef::new(FieldPath::parse("tone.depth")),
					&7i64,
				)
			},
		);
		result.unwrap();
		field_at(&value, "tone.depth").xpect_eq(Value::Int(7));

		let (result, _) = write_swatch(
			tone(),
			|entity: In<Entity>, mut query: RecordQuery| {
				query.set_field_typed(
					*entity,
					&FieldRef::new(FieldPath::parse("tone.depth")),
					&"deep".to_string(),
				)
			},
		);
		result
			.unwrap_err()
			.to_string()
			.xpect_contains("Mismatch at `tone.depth`");
	}

	/// A shape naming itself is walked as deep as the path goes.
	#[crate::test]
	fn a_typed_write_reaches_through_a_shape_naming_itself() {
		for tone in [tone_by_id(), ValueSchema::document(fwd_path!("Tone.bsx"))]
		{
			let (result, value) = write_swatch(
				tone,
				|entity: In<Entity>, mut query: RecordQuery| {
					query.set_field_typed(
						*entity,
						&FieldRef::new(FieldPath::parse("tone.beneath.depth")),
						&7i64,
					)
				},
			);
			result.unwrap();
			field_at(&value, "tone.beneath.depth").xpect_eq(Value::Int(7));
		}
	}

	/// A list named by id, or one that may be absent, takes a typed item of
	/// its own type alone.
	#[crate::test]
	fn a_typed_item_lands_in_a_list_named_by_id() {
		let (result, value) = write_swatch(
			tone_by_id(),
			|entity: In<Entity>, mut query: RecordQuery| {
				query.push_field(
					*entity,
					&FieldRef::new(FieldPath::parse("tone.layers")),
					&"wash".to_string(),
				)?;
				query.push_field(
					*entity,
					&FieldRef::new(FieldPath::parse("tone.notes")),
					&"dries dark".to_string(),
				)
			},
		);
		result.unwrap();
		field_at(&value, "tone.layers").xpect_eq(value!(["wash"]));
		field_at(&value, "tone.notes").xpect_eq(value!(["dries dark"]));

		let (result, _) = write_swatch(
			tone_by_id(),
			|entity: In<Entity>, mut query: RecordQuery| {
				query.push_field(
					*entity,
					&FieldRef::new(FieldPath::parse("tone.layers")),
					&7i64,
				)
			},
		);
		result
			.unwrap_err()
			.to_string()
			.xpect_contains("Mismatch at `tone.layers`");
	}
}
