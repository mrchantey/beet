use crate::prelude::*;
use bevy::reflect::Typed;

/// Read-only resolver of a [`DocumentPath`] to the entity owning (or destined
/// to own) the document.
///
/// Split from [`DocumentQuery`] so syncs holding their own `Document` access
/// (eg [`sync_source_field_refs`](super::sync_source_field_refs)) can resolve
/// paths without conflicting borrows.
#[derive(SystemParam)]
pub struct DocumentResolver<'w, 's> {
	traverse: ElementTraverseQuery<'w, 's>,
	docs: Query<'w, 's, (), With<Document>>,
	props: Query<'w, 's, (), With<PropsDocument>>,
	doc_refs: Query<'w, 's, &'static DocRef>,
}

impl DocumentResolver<'_, '_> {
	/// Resolve a [`DocumentPath`] to the actual entity that owns the document.
	pub fn entity(&self, subject: Entity, path: &DocumentPath) -> Entity {
		match path {
			DocumentPath::Root => self.traverse.root(subject),
			// nearest ancestor document, skipping use sites' props so user document
			// scoping inside a template body is unaffected. A `DocRef` ends the
			// walk at the document it targets, and wins over a `Document` on the
			// same entity: the redirect is deliberate, the storage incidental.
			DocumentPath::Ancestor => self
				.traverse
				.ancestors_inclusive(subject)
				.find_map(|entity| match self.doc_refs.get(entity) {
					Ok(doc_ref) => Some(doc_ref.document()),
					Err(_) => (self.docs.contains(entity)
						&& !self.props.contains(entity))
					.then_some(entity),
				})
				.unwrap_or_else(|| self.traverse.root(subject)),
			// nearest use site above, ie what its [`Instance`] passed
			DocumentPath::Props => self
				.traverse
				.ancestors_inclusive(subject)
				.find(|entity| self.props.contains(*entity))
				.unwrap_or_else(|| self.traverse.root(subject)),
			DocumentPath::Entity(entity) => *entity,
			DocumentPath::This => subject,
		}
	}

	/// Resolve a [`DocumentPath`] starting *above* `subject` (its parent), for
	/// tag-site bindings whose subject entity carries the template's own props
	/// store. A parentless subject resolves from itself.
	pub fn entity_above(&self, subject: Entity, path: &DocumentPath) -> Entity {
		self.traverse
			.parent(subject)
			.unwrap_or(subject)
			.xmap(|start| self.entity(start, path))
	}
}

/// System parameter for working with documents.
///
/// Provides convenient methods for accessing and modifying documents
/// on entities, with automatic entity resolution based on [`DocumentPath`].
#[derive(SystemParam)]
pub struct DocumentQuery<'w, 's> {
	resolver: DocumentResolver<'w, 's>,
	doc_query: Query<'w, 's, &'static mut Document>,
	schemas: Query<'w, 's, &'static DocumentSchema>,
	/// Entities a [`DocRef`] declared to *be* a document, so a write to one that
	/// answered none fails naming the relation instead of creating a stray
	/// document there.
	declared: Query<'w, 's, (), With<DocConsumers>>,
	/// Shared upward resolver for the [`DocumentScope`] prefix, so reads and
	/// writes scope through the same walk.
	scopes: DocumentScopeQuery<'w, 's>,
	/// The one by-name and by-location schema namespace, so a document naming
	/// its shape indirectly type-checks a write like an inline one.
	schema_registry: Option<Res<'w, SchemaRegistry>>,
	commands: Commands<'w, 's>,
}

impl<'w, 's> DocumentQuery<'w, 's> {
	/// Resolve a [`DocumentPath`] to the actual entity that owns the document.
	pub fn entity(&self, subject: Entity, path: &DocumentPath) -> Entity {
		self.resolver.entity(subject, path)
	}

	/// Returns the query item for the document.
	pub fn get(
		&mut self,
		entity: Entity,
		path: &DocumentPath,
	) -> Result<&Document> {
		let doc_entity = self.entity(entity, path);
		self.doc_query.get(doc_entity)?.xok()
	}

	/// Returns the mutable query item for the document.
	pub fn get_mut(
		&mut self,
		subject: Entity,
		path: &DocumentPath,
	) -> Result<Mut<'_, Document>> {
		let doc_entity = self.entity(subject, path);
		self.doc_query.get_mut(doc_entity)?.xok()
	}

	/// Clone a field's [`Value`] out of its document, the read twin of
	/// [`Self::with_field`]: same document resolution, same scope prefix, same
	/// [`FieldRef::on_missing`] policy, but the document is never touched so a
	/// read cannot dirty it.
	///
	/// A document or field that does not exist answers with the
	/// [`OnMissing::Default`] seed, ie `[]` for a list field, without writing
	/// it back.
	pub fn field_value(
		&mut self,
		subject: Entity,
		field: &FieldRef,
	) -> Result<Value> {
		let doc_entity = self.entity(subject, &field.document);
		let field_path =
			self.scopes
				.resolved_path(subject, &field.field_path, doc_entity);
		match self
			.doc_query
			.get(doc_entity)
			.ok()
			.and_then(|doc| doc.get_field_ref(&field_path).ok())
		{
			Some(value) => value.clone().xok(),
			None => match &field.on_missing {
				OnMissing::Default(value) => value.clone().xok(),
				// a sync read runs no script, holds no schema for a zero, and
				// an error policy is an error
				OnMissing::Error
				| OnMissing::Zero
				| OnMissing::Computed { .. } => Err(DocumentError::ObjectKeyNotFound {
					key: format!("{field_path}"),
					path: field_path,
				}
				.into()),
			},
		}
	}

	/// Execute a function with a mutable reference to a field.
	///
	/// If the document or field doesn't exist and [`FieldRef::on_missing`] is set to initialize,
	/// they will be initialized with the specified value. Otherwise an error is returned.
	pub fn with_field<Out>(
		&mut self,
		subject: Entity,
		field: &FieldRef,
		func: impl FnOnce(&mut Value) -> Out,
	) -> Result<Out> {
		let doc_entity = self.entity(subject, &field.document);
		// resolve the scope prefix fresh, so writes are reactive by construction
		let field_path =
			self.scopes
				.resolved_path(subject, &field.field_path, doc_entity);

		if let Ok(mut doc) = self.doc_query.get_mut(doc_entity) {
			let value = if let Ok(value) = doc.get_field_mut(&field_path) {
				value
			} else if let OnMissing::Default(init_value) = &field.on_missing {
				doc.insert(&field_path, init_value)?
			} else {
				return Err(DocumentError::ObjectKeyNotFound {
					path: field_path.clone(),
					key: format!("{:?}", field_path),
				}
				.into());
			};
			Ok(func(value))
		} else if self.declared.contains(doc_entity) {
			// a `DocRef` names a document that must already exist; creating one
			// here would silently answer the widget with an empty document while
			// the real one sits elsewhere.
			bevybail!(
				"`DocRef` targets entity {doc_entity}, which has no `Document`. \
				 Give the targeted entity a document, or point the relation at \
				 the entity that carries one.\nWriting field {}",
				field_path
			)
		} else if let OnMissing::Default(init_value) = &field.on_missing {
			// create the document and run the method with it
			let mut doc = Document::default();
			let value = doc.insert(&field_path, init_value)?;
			let out = func(value);
			// a tree released before the queue applies (a per-request layout
			// once rendered) takes the document with it
			self.commands.entity(doc_entity).try_insert(doc);
			Ok(out)
		} else {
			Err(DocumentError::ObjectKeyNotFound {
				path: field_path.clone(),
				key: format!("{:?}", field_path),
			}
			.into())
		}
	}

	/// Land a bound entity's local `value` in the field it binds, unless the
	/// document already holds it: the write-back for one entity, the body
	/// `sync_local_to_document` runs per changed local and what a released
	/// [`WritePolicy::Blur`] edit runs at once, before whatever took the focus
	/// reads the document.
	///
	/// `synced` is the entity's [`SyncedValue`]: a local equal to it is the read
	/// path's own write echoing back, which propagated would push a stale value
	/// over whatever the document has since gained. A field the document lacks
	/// is created per [`FieldRef::on_missing`], and a document that does not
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
		let doc_entity = self.entity(entity, &field.document);
		let field_path =
			self.scopes
				.resolved_path(entity, &field.field_path, doc_entity);
		// equality guard + policy, computed while the read borrow is live;
		// the guard reads the scope-resolved path, the write scopes internally
		let should_write = match self.doc_query.get(doc_entity) {
			Ok(doc) => match doc.get_field_ref(&field_path) {
				// field exists: write only when the value differs
				Ok(field_val) => *field_val != *value,
				// field missing: create it unless the ref opts out
				Err(_) => !matches!(field.on_missing, OnMissing::Error),
			},
			// no document: create one only when the ref initializes on missing
			Err(_) => matches!(field.on_missing, OnMissing::Default(_)),
		};
		if should_write {
			let new = value.clone();
			self.with_field(entity, field, move |slot| *slot = new)?;
			// record what the document now holds, so the next read path can tell
			// this write apart from a neighbour's; tolerant, since a released
			// `Blur` write may be the last act of a despawning control
			self.commands
				.entity(entity)
				.try_insert(super::document_sync::SyncedValue(value.clone()));
		}
		OK
	}

	/// The schema the document declares at `field`, or `None` when it declares
	/// none, cannot resolve it yet, or does not describe that path.
	///
	/// The read twin of [`assert_field_type`](Self::assert_field_type), for a
	/// widget generated *from* a schema: the document is the one authority on
	/// the shape of its own value, so a widget that names no schema reads the
	/// one it is bound to rather than restating it. `None` is the ordinary
	/// still-arriving case, not a failure.
	pub fn field_schema(
		&self,
		subject: Entity,
		field: &FieldRef,
	) -> Option<ValueSchema> {
		let doc_entity = self.entity(subject, &field.document);
		let field_path =
			self.scopes
				.resolved_path(subject, &field.field_path, doc_entity);
		let resolver = self.resolver();
		let schema = self
			.schemas
			.get(doc_entity)
			.ok()?
			.schema
			.resolve(resolver)
			.ok()?;
		schema
			.get_field_schema_in(resolver, &field_path)
			.ok()
			.map(|schema| schema.into_owned())
	}

	/// The resolver a document schema resolves its indirections through.
	fn resolver(&self) -> SchemaResolver<'_> {
		match &self.schema_registry {
			Some(registry) => SchemaResolver::default().with_schemas(registry),
			None => SchemaResolver::default(),
		}
	}

	/// Type-check a write of `T` against the document's [`DocumentSchema`].
	///
	/// Passes silently when the document has no schema.
	fn assert_field_type<T: Typed>(
		&mut self,
		subject: Entity,
		field: &FieldRef,
	) -> Result {
		let doc_entity = self.entity(subject, &field.document);
		// schema paths are authored against the resolved (absolute) path
		let field_path =
			self.scopes
				.resolved_path(subject, &field.field_path, doc_entity);
		if let Ok(schema) = self.schemas.get(doc_entity) {
			schema.assert_field_type::<T>(self.resolver(), &field_path)?;
		}
		Ok(())
	}

	/// Type-check a list-item write of `T` against the document's
	/// [`DocumentSchema`]. Passes silently when the document has no schema.
	fn assert_list_item_type<T: Typed>(
		&mut self,
		subject: Entity,
		field: &FieldRef,
	) -> Result {
		let doc_entity = self.entity(subject, &field.document);
		// schema paths are authored against the resolved (absolute) path
		let field_path =
			self.scopes
				.resolved_path(subject, &field.field_path, doc_entity);
		if let Ok(schema) = self.schemas.get(doc_entity) {
			schema.assert_list_item_type::<T>(self.resolver(), &field_path)?;
		}
		Ok(())
	}

	/// Set a field to a typed value, type-checked against the document schema.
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

	/// Append a typed value to a list field, type-checked against the document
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
	/// indices to the list length. Type-checked against the document schema and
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

	/// A field written where no document exists yet creates one, and an
	/// entity released before that lands (a per-request layout once
	/// rendered) takes it with it rather than failing the queue.
	#[crate::test]
	fn a_released_entity_takes_its_new_document() {
		let mut world = World::new();
		let entity = world.spawn_empty().id();
		world
			.run_system_cached_with(
				|In(entity): In<Entity>,
				 mut commands: Commands,
				 mut docs: DocumentQuery| {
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
	fn document_query_get_and_get_mut() {
		let mut world = World::new();
		let entity =
			world.spawn(Document::new(value!({ "value": 42i64 }))).id();

		// Test get
		world
			.run_system_cached_with(
				|In(entity): In<Entity>, mut query: DocumentQuery| {
					let doc =
						query.get(entity, &DocumentPath::Ancestor).unwrap();
					doc.get_field_ref(&[FieldSegment::key("value")])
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
				|In(entity): In<Entity>, mut query: DocumentQuery| {
					let mut doc =
						query.get_mut(entity, &DocumentPath::Ancestor).unwrap();
					let val = doc
						.get_field_mut(&[FieldSegment::key("value")])
						.unwrap();
					*val = Value::Int(100);
				},
				entity,
			)
			.unwrap();

		// Verify mutation
		world
			.run_system_cached_with(
				|In(entity): In<Entity>, mut query: DocumentQuery| {
					let doc =
						query.get(entity, &DocumentPath::Ancestor).unwrap();
					doc.get_field::<i64>(&[FieldSegment::key("value")])
						.unwrap()
						.xpect_eq(100);
				},
				entity,
			)
			.unwrap();
	}

	#[crate::test]
	fn document_query_with_field() {
		let mut world = World::new();
		let entity = world.spawn(Document::new(value!({ "count": 5i64 }))).id();

		let field = FieldRef::new("count");

		world
			.run_system_cached_with(
				|In((entity, field)): In<(Entity, FieldRef)>,
				 mut query: DocumentQuery| {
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
				|In(entity): In<Entity>, mut query: DocumentQuery| {
					let doc =
						query.get(entity, &DocumentPath::Ancestor).unwrap();
					doc.get_field::<i64>(&[FieldSegment::key("count")])
						.unwrap()
						.xpect_eq(6);
				},
				entity,
			)
			.unwrap();
	}

	#[crate::test]
	fn document_query_with_field_initializes() {
		let mut world = World::new();
		let entity = world.spawn_empty().id();

		let field = FieldRef::new("new_field");

		world
			.run_system_cached_with(
				|In((entity, field)): In<(Entity, FieldRef)>,
				 mut query: DocumentQuery| {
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
				|In(entity): In<Entity>, mut query: DocumentQuery| {
					let doc =
						query.get(entity, &DocumentPath::Ancestor).unwrap();
					doc.get_field::<String>(&[FieldSegment::key("new_field")])
						.unwrap()
						.xpect_eq("created");
				},
				entity,
			)
			.unwrap();
	}

	#[crate::test]
	fn document_query_resolve_card() {
		let mut world = World::new();
		let card = world
			.spawn(Document::new(value!({ "card_data": "test" })))
			.id();
		let child = world.spawn(ChildOf(card)).id();

		world
			.run_system_cached_with(
				|In(entity): In<Entity>, mut query: DocumentQuery| {
					let doc =
						query.get(entity, &DocumentPath::Ancestor).unwrap();
					doc.get_field::<String>(&[FieldSegment::key("card_data")])
						.unwrap()
						.xpect_eq("test");
				},
				child,
			)
			.unwrap();
	}

	#[crate::test]
	fn document_query_resolve_root() {
		let mut world = World::new();
		let root = world
			.spawn(Document::new(value!({ "root_data": "root_test" })))
			.id();
		let child = world.spawn(ChildOf(root)).id();

		world
			.run_system_cached_with(
				|In(entity): In<Entity>, mut query: DocumentQuery| {
					let doc = query.get(entity, &DocumentPath::Root).unwrap();
					doc.get_field::<String>(&[FieldSegment::key("root_data")])
						.unwrap()
						.xpect_eq("root_test");
				},
				child,
			)
			.unwrap();
	}
}
