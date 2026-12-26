//! [`SchemaRebuild`]: regenerating a schema-generated subtree when the schema
//! it was generated from changes.
//!
//! [`DynamicForm`] and [`DynamicView`] read their schema once and emit a tree.
//! The values their leaves bind are reactive, and a view's rows are, but the
//! schema is not: a committed schema edit adds a column only if the subtree
//! generated from it is rebuilt. This is that rebuild, and the one place a
//! schema-driven widget's reactivity to its *schema* lives.
//!
//! A schema arrives two ways ([`SchemaSource`]): authored on the widget, or
//! declared by the document it binds into. Both are re-read here every time
//! something that could change them changes, so a widget mounted over a document
//! still being read out of a store generates itself the moment it lands.
use beet_core::prelude::*;
use bevy::platform::sync::Arc;

/// Where a schema-driven widget's schema comes from.
///
/// One or the other, never both: a widget that names a schema means it, and a
/// widget that names none takes the document's, since a document is the one
/// authority on the shape of its own value. Restating it on the widget would be
/// a second copy nothing keeps in step, which is the rule the bindings already
/// follow.
#[derive(Clone)]
pub(in crate::widgets) enum SchemaSource {
	/// The schema authored on the widget.
	Authored(ValueSchema),
	/// The schema the bound document declares at `field`, absent until the
	/// document arrives.
	Record(FieldRef),
}

impl SchemaSource {
	/// The authored schema, or `None` for a document source, whose schema only
	/// the world can answer.
	fn authored(&self) -> Option<&ValueSchema> {
		match self {
			Self::Authored(schema) => Some(schema),
			Self::Record(_) => None,
		}
	}
}

/// Holds the schema a subtree was generated from and the builder that
/// regenerates it, so a schema edit landing in the [`SchemaRegistry`] — or in
/// the bound document — respawns every subtree that schema describes.
///
/// The holder is **element-less**, so it adds a transparent node rather than a
/// wrapper: both renderers pass through a node with no `Element`. Its children
/// are one generation and nothing else, so a rebuild despawns all of them,
/// while a `<slot/>`'s authored children (a form's submit button) are its
/// siblings and survive untouched.
///
/// A rebuild fires exactly when the schema the subtree renders *changed*: the
/// source schema is re-resolved against the registry and compared with what the
/// current generation was built from. A schema naming no [`ValueSchema::Ref`]
/// resolves to itself and so never rebuilds; a reference that was still
/// arriving at build time rebuilds the moment it lands, and a document-sourced
/// widget has no generation at all until its document answers one.
#[derive(Component)]
pub(in crate::widgets) struct SchemaRebuild {
	/// Where the schema comes from, re-read on every pass.
	source: SchemaSource,
	/// The fully resolved schema the current generation was built from, the
	/// fingerprint a rebuild is decided by. `None` before the first generation.
	resolved: Option<ValueSchema>,
	/// Builds one generation from the schema as its source currently reads it.
	build: Arc<
		dyn for<'a> Fn(SchemaResolver<'a>, &ValueSchema) -> Snippet
			+ Send
			+ Sync,
	>,
}

impl SchemaRebuild {
	/// Hold `source` and the `build` that renders it, fingerprinted against
	/// `resolver` as it stands now.
	pub(in crate::widgets) fn new(
		resolver: SchemaResolver,
		source: SchemaSource,
		build: impl 'static
		+ Send
		+ Sync
		+ for<'a> Fn(SchemaResolver<'a>, &ValueSchema) -> Snippet,
	) -> Self {
		Self {
			resolved: source
				.authored()
				.map(|schema| Self::resolve(resolver, schema)),
			source,
			build: Arc::new(build),
		}
	}

	/// The holder node a schema-driven template emits in place of its generated
	/// subtree: this rebuild, carrying the first generation as its only child.
	///
	/// A document-sourced widget has no schema at build time, so it emits the
	/// holder alone and [`rebuild_schema_widgets`] spawns its first generation
	/// when the document answers one — the same shape `ValueRebuild` takes for
	/// a value that has not synced yet.
	pub(in crate::widgets) fn holder(
		self,
		resolver: SchemaResolver,
	) -> Snippet {
		match self
			.source
			.authored()
			.map(|schema| (self.build)(resolver, schema))
		{
			Some(generation) => {
				Snippet::from_bundle((self, children![generation]))
			}
			None => Snippet::from_bundle(self),
		}
	}

	/// The schema as `resolver` currently resolves it, or the schema itself when
	/// there is no registry to resolve against.
	fn resolve(resolver: SchemaResolver, schema: &ValueSchema) -> ValueSchema {
		resolver
			.registry()
			.map(|registry| registry.resolve(schema))
			.unwrap_or_else(|| schema.clone())
	}
}

/// Run condition for [`rebuild_schema_widgets`]: the four ways the schema a
/// holder renders can change, a registry edit, a document declaring a new
/// schema (or arriving with one), a holder built after the document it
/// reads, and a [`RecordRef`] above it retargeted to another document, ie a
/// list's open row.
pub(in crate::widgets) fn schema_widgets_may_rebuild(
	registry: Option<Res<SchemaRegistry>>,
	changed_schemas: Query<(), Changed<DocumentSchema>>,
	new_holders: Query<(), Added<SchemaRebuild>>,
	retargeted: Query<(), Changed<RecordRef>>,
) -> bool {
	registry.is_some_and(|registry| registry.is_changed())
		|| !changed_schemas.is_empty()
		|| !new_holders.is_empty()
		|| !retargeted.is_empty()
}

/// Respawn the generation of every [`SchemaRebuild`] whose schema changed,
/// leaving the rest (and every holder's siblings) alone.
pub(in crate::widgets) fn rebuild_schema_widgets(
	registry: Option<Res<SchemaRegistry>>,
	types: Option<Res<AppTypeRegistry>>,
	def_ids: Option<Res<DefIds>>,
	documents: RecordQuery,
	mut holders: Populated<(Entity, &mut SchemaRebuild, Option<&Children>)>,
	mut commands: Commands,
) {
	let types = types.as_ref().map(|types| types.read());
	let resolver = super::resolver(
		registry.as_deref(),
		types.as_deref(),
		def_ids.as_deref(),
	);
	for (entity, mut rebuild, children) in holders.iter_mut() {
		// the source is re-read rather than remembered: a document's schema is
		// its own, and may arrive, change or be committed long after this holder
		let schema = match &rebuild.source {
			SchemaSource::Authored(schema) => Some(schema.clone()),
			SchemaSource::Record(field) => {
				documents.field_schema(entity, field)
			}
		};
		// a document that has not answered yet leaves the holder empty, which is
		// the still-arriving case rather than a failure
		let Some(schema) = schema else { continue };
		let resolved = SchemaRebuild::resolve(resolver, &schema);
		if rebuild.resolved.as_ref() == Some(&resolved) {
			continue;
		}
		rebuild.resolved = Some(resolved);
		if let Some(children) = children {
			for child in children.iter() {
				commands.entity(child).despawn();
			}
		}
		// built as a template root, so the slots inside the generation resolve
		commands
			.spawn(ChildOf(entity))
			.insert_template((rebuild.build)(resolver, &schema));
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::Button;
	use crate::prelude::*;
	use crate::widgets::schema_ui::test_ext;
	use beet_core::prelude::*;

	#[derive(Reflect)]
	struct RebuildProfile {
		name: String,
	}

	/// A form over a named schema regenerates its controls when that schema is
	/// edited: the rebuild is what grows a field in a form
	/// built before the edit.
	#[beet_core::test]
	fn a_registry_edit_regenerates_the_form() {
		let mut world = world_ext::ui_world();
		world.get_resource_or_init::<SchemaRegistry>().insert(
			def_id!("com.example.team#profile"),
			ValueSchema::of::<RebuildProfile>(),
		);
		let root = world
			.spawn_template(rsx! {
				<DynamicForm schema={ValueSchema::reference(def_id!("com.example.team#profile"))}/>
			})
			.unwrap()
			.id();
		world.update_local();
		test_ext::render_world(&mut world, root)
			.xnot()
			.xpect_contains("type=\"checkbox\"");

		world.get_resource_or_init::<SchemaRegistry>().insert(
			def_id!("com.example.team#profile"),
			ValueSchema::Struct(StructSchema {
				name: Some("RebuildProfile".into()),
				description: None,
				allow_additional: false,
				fields: vec![
					NamedFieldSchema::new(
						"name",
						ValueSchema::String(default()),
					),
					NamedFieldSchema::new("done", ValueSchema::Bool(default())),
				],
			}),
		);
		world.update_local();

		test_ext::render_world(&mut world, root)
			.xpect_contains("type=\"text\"")
			.xpect_contains("type=\"checkbox\"");
	}

	/// REGRESSION: a form whose field takes a shape by its def id kept that
	/// shape's old fields once it was edited, since resolving the form's
	/// schema left the id in place and so answered as before. Shapes naming
	/// themselves, one directly and one through the other, still end.
	#[beet_core::test]
	fn an_edit_to_a_shape_named_by_a_field_regenerates_the_form() {
		let team = def_id!("com.example.team#team");
		let member = def_id!("com.example.team#member");
		let shape = |fields: Vec<NamedFieldSchema>| {
			ValueSchema::Struct(StructSchema {
				fields,
				..default()
			})
		};
		let list_of = |def: &DefId| {
			ValueSchema::List(ListSchema {
				item: Box::new(ValueSchema::reference(def.clone())),
				..default()
			})
		};
		let member_shape = |extra: Option<NamedFieldSchema>| {
			shape(
				[
					NamedFieldSchema::new(
						"name",
						ValueSchema::String(default()),
					),
					NamedFieldSchema::new("mentors", list_of(&member)),
					NamedFieldSchema::new("teams", list_of(&team)),
				]
				.into_iter()
				.chain(extra)
				.collect(),
			)
		};
		let mut world = test_ext::form_world();
		world
			.get_resource_or_init::<SchemaRegistry>()
			.insert(
				team.clone(),
				shape(vec![NamedFieldSchema::new("members", list_of(&member))]),
			)
			.insert(member.clone(), member_shape(None));
		let (mut world, root) = test_ext::build_form_in(
			world,
			shape(vec![NamedFieldSchema::new(
				"lead",
				ValueSchema::reference(member.clone()),
			)]),
			FieldRef::default(),
			value!({ "lead": { "name": "ada", "mentors": [], "teams": [] } }),
		);
		test_ext::render_world(&mut world, root)
			.xpect_contains("name=\"lead.name\"")
			.xnot()
			.xpect_contains("type=\"checkbox\"");

		world.get_resource_or_init::<SchemaRegistry>().insert(
			member.clone(),
			member_shape(Some(NamedFieldSchema::new(
				"away",
				ValueSchema::Bool(default()),
			))),
		);
		test_ext::settle_world(&mut world);
		test_ext::render_world(&mut world, root)
			.xpect_contains("name=\"lead.name\"")
			.xpect_contains("name=\"lead.away\"");
	}

	/// The rebuild replaces exactly one generation: the previous controls are
	/// gone rather than accumulating, so a form does not grow a duplicate field
	/// per edit.
	#[beet_core::test]
	fn a_rebuild_replaces_rather_than_appends() {
		let mut world = world_ext::ui_world();
		world.get_resource_or_init::<SchemaRegistry>().insert(
			def_id!("com.example.team#profile"),
			ValueSchema::of::<RebuildProfile>(),
		);
		world
			.spawn_template(rsx! {
				<DynamicForm schema={ValueSchema::reference(def_id!("com.example.team#profile"))}/>
			})
			.unwrap();
		world.update_local();
		world.get_resource_or_init::<SchemaRegistry>().insert(
			def_id!("com.example.team#profile"),
			ValueSchema::of::<RebuildProfile>(),
		);
		world.update_local();

		world
			.query_once::<(&Element, &FieldRef)>()
			.into_iter()
			.filter(|(element, _)| element.tag() == "input")
			.count()
			// the identical re-registration resolves the same, so nothing rebuilt
			.xpect_eq(1);
	}

	/// A form's slotted children are the holder's siblings, so a rebuild leaves
	/// them in place — and in place *after* the regenerated controls.
	#[beet_core::test]
	fn a_rebuild_keeps_the_slot() {
		let mut world = world_ext::ui_world();
		world.get_resource_or_init::<SchemaRegistry>().insert(
			def_id!("com.example.team#profile"),
			ValueSchema::of::<RebuildProfile>(),
		);
		let root = world
			.spawn_template(rsx! {
				<DynamicForm schema={ValueSchema::reference(def_id!("com.example.team#profile"))}>
					<Button>"Save"</Button>
				</DynamicForm>
			})
			.unwrap()
			.id();
		world.update_local();
		world.get_resource_or_init::<SchemaRegistry>().insert(
			def_id!("com.example.team#profile"),
			ValueSchema::Struct(StructSchema {
				name: Some("RebuildProfile".into()),
				description: None,
				allow_additional: false,
				fields: vec![NamedFieldSchema::new(
					"done",
					ValueSchema::Bool(default()),
				)],
			}),
		);
		world.update_local();

		let html = test_ext::render_world(&mut world, root);
		html.clone()
			.xpect_contains("type=\"checkbox\"")
			.xpect_contains("Save");
		// the regenerated controls still precede the slot content
		html.find("checkbox")
			.unwrap()
			.lt(&html.find("Save").unwrap())
			.xpect_true();
	}

	/// A rebuilt view keeps its rows: the regenerated subtree's own bindings
	/// must be seeded from the document that is already there, since nothing
	/// changes it afterwards to fan out to them.
	#[beet_core::test]
	fn a_rebuilt_view_keeps_its_rows() {
		let mut world = world_ext::ui_world();
		let item = |fields: Vec<NamedFieldSchema>| {
			ValueSchema::Struct(StructSchema {
				name: Some("TodoItem".into()),
				description: None,
				allow_additional: false,
				fields,
			})
		};
		let label =
			NamedFieldSchema::new("label", ValueSchema::String(default()));
		world.get_resource_or_init::<SchemaRegistry>().insert(
			def_id!("com.example.todo#item"),
			item(vec![label.clone()]),
		);
		let root = world
			.spawn((
				Record::inline(value!([{ "label": "buy milk" }])),
				DocumentSchema::new(ValueSchema::List(ListSchema {
					item: Box::new(ValueSchema::reference(def_id!(
						"com.example.todo#item"
					))),
					min_items: None,
					max_items: None,
					unique: false,
				})),
			))
			.id();
		let view = world.spawn_template(rsx! { <DynamicView/> }).unwrap().id();
		world.entity_mut(root).add_child(view);
		test_ext::settle_world(&mut world);
		test_ext::render_world(&mut world, root).xpect_contains("buy milk");

		world.get_resource_or_init::<SchemaRegistry>().insert(
			def_id!("com.example.todo#item"),
			item(vec![
				label,
				NamedFieldSchema::new("done", ValueSchema::Bool(default())),
			]),
		);
		test_ext::settle_world(&mut world);

		test_ext::render_world(&mut world, root)
			.xpect_contains("<th>Done</th>")
			.xpect_contains("buy milk");
	}

	/// A widget naming no schema takes the one its document declares, and takes
	/// it whenever it lands: the store read that answers a document resolves
	/// frames after the tree that binds it is built, so a view mounted over one
	/// has no generation until then and a full one after.
	#[beet_core::test]
	fn a_document_schema_arriving_late_generates_the_view() {
		let mut world = world_ext::ui_world();
		let root = world.spawn_template(rsx! { <DynamicView/> }).unwrap().id();
		world.update_local();
		// nothing to read yet: the holder is there, its generation is not
		test_ext::render_world(&mut world, root)
			.xnot()
			.xpect_contains("name");

		world.entity_mut(root).insert((
			Record::inline(value!({ "name": "buy milk" })),
			DocumentSchema::of::<RebuildProfile>(),
		));
		test_ext::settle_world(&mut world);

		test_ext::render_world(&mut world, root)
			.xpect_contains("Name")
			.xpect_contains("buy milk");
	}

	/// REGRESSION: a form bound inside a shape its record names by id or by
	/// document rendered no control, since the path to its field ended at the
	/// name. It renders, and its edit lands.
	#[beet_core::test]
	fn a_form_bound_inside_a_named_shape_edits_it() {
		let team = def_id!("com.example.team#team");
		let shape = ValueSchema::Struct(StructSchema {
			fields: vec![NamedFieldSchema::new(
				"open",
				ValueSchema::Bool(default()),
			)],
			..default()
		});
		for reference in [
			ValueSchema::Ref(SchemaRef::Def(team.clone())),
			ValueSchema::document(fwd_path!("Team.bsx")),
		] {
			let mut world = test_ext::form_world();
			let mut registry = world.get_resource_or_init::<SchemaRegistry>();
			registry.insert(team.clone(), shape.clone());
			registry.insert_located(fwd_path!("Team.bsx"), shape.clone());
			let root = world
				.spawn_template(rsx! {
					<div>
						<DynamicForm field={FieldRef::new(FieldPath::parse("team.open"))}/>
					</div>
				})
				.unwrap()
				.id();
			world.entity_mut(root).insert((
				Record::inline(value!({ "team": { "open": false } })),
				DocumentSchema::new(ValueSchema::Struct(StructSchema {
					fields: vec![NamedFieldSchema::new("team", reference)],
					..default()
				})),
			));
			test_ext::settle_world(&mut world);
			test_ext::render_world(&mut world, root)
				.xpect_contains("type=\"checkbox\"");

			let checkbox = world
				.query_filtered::<Entity, With<CheckboxInput>>()
				.single(&world)
				.unwrap();
			*world.get_mut::<Value>(checkbox).unwrap() = Value::Bool(true);
			world.update_local();
			test_ext::document_of(&mut world, root)
				.xpect_eq(value!({ "team": { "open": true } }));
		}
	}

	/// A form bound through a [`RecordRef`] takes the schema of whichever
	/// document the ref targets, regenerated when it is retargeted, ie to a
	/// list's open row after the form was built.
	#[beet_core::test]
	fn a_retargeted_ref_regenerates_the_form() {
		let mut world = world_ext::ui_world();
		let empty = world.spawn(Record::inline(Value::Null)).id();
		let row = world
			.spawn((
				Record::inline(value!({ "name": "buy milk" })),
				DocumentSchema::of::<RebuildProfile>(),
			))
			.id();
		let root = world.spawn_template(rsx! { <DynamicForm/> }).unwrap().id();
		world.entity_mut(root).insert(RecordRef(empty));
		test_ext::settle_world(&mut world);
		test_ext::render_world(&mut world, root)
			.xnot()
			.xpect_contains("Name");

		world.entity_mut(root).insert(RecordRef(row));
		test_ext::settle_world(&mut world);

		test_ext::render_world(&mut world, root)
			.xpect_contains("Name")
			.xpect_contains("buy milk");
	}
}
