//! [`ComponentInspector`]: one component as its user sees it, edited at
//! the reach they choose.
use super::style::*;
use crate::prelude::Button;
use crate::prelude::*;
use beet_core::prelude::*;
use beet_scene::prelude::*;
use bevy::ecs::change_detection::Tick;
use bevy::ecs::component::ComponentId;

/// The inspector aimed at one component: the nearest at or above it carrying
/// `component`, ie the page's [`Theme`], as a form generated from the
/// component's schema, one row per field with a reset beside it, and a
/// choice of where an edit applies ([`UserReach`]), this site or everywhere.
///
/// What it shows is the component as its layers lay it, and what it writes
/// is what any of the user's edits writes, [`UserFields`]: a field changed is
/// set at the chosen reach, a field reset is unset there so the layers below
/// show through, and the reset of the whole unsets every field that reach
/// sets. Nothing is stored that an edit made anywhere else would not store,
/// and the form follows a change made elsewhere, another tab's or a release.
///
/// ```bsx
/// <ComponentInspector component="Theme"/>
/// ```
#[template]
pub fn ComponentInspector(
	/// The component, by the type name markup spells it with, ie `Theme`.
	component: SmolStr,
) -> impl Bundle {
	rsx! {
		<div {(
			Inspection::new(component),
			Classes::new([SCENE_INSPECTOR]),
			OnSpawn::new(Inspection::park),
		)}/>
	}
}

/// A page holding one boots its runtime at once, which generates its form.
impl NeedsRuntime for ComponentInspector {}

/// A [`ComponentInspector`]'s state: what it is aimed at and what its form
/// last showed.
#[derive(Debug, Component)]
pub(super) struct Inspection {
	/// The component's type name, as authored.
	component: SmolStr,
	/// What the generation was built for, once resolved.
	aimed: Option<Aimed>,
	/// The component's fields as the form last showed or sent them, what a
	/// change of the form is told from.
	shown: Map,
	/// The component's change tick when the form last followed it, so the
	/// form follows only what changed since, never the component a write
	/// has yet to lay over.
	seen: Option<Tick>,
	/// Whether a write is in flight, the form not following the component
	/// until it lands.
	writing: bool,
	/// The fields edited while a write was in flight, sent once it lands.
	pending: Option<(UserReach, Map)>,
}

/// The component an [`Inspection`] is aimed at.
#[derive(Debug, Clone)]
struct Aimed {
	/// The entity carrying it.
	target: Entity,
	/// Its def id.
	def: DefId,
	/// Its type, to reflect it.
	type_id: core::any::TypeId,
	/// Its component id, to read its change ticks.
	component_id: ComponentId,
}

/// A reset button of a [`ComponentInspector`].
#[derive(Debug, Clone, PartialEq, Eq, Component)]
#[component(on_add = hook_ext::observe(reset_fields))]
pub(super) enum InspectorReset {
	/// Unset one field at the chosen reach.
	Field(SmolStr),
	/// Unset every field the chosen reach sets.
	All,
}

impl Inspection {
	fn new(component: SmolStr) -> Self {
		Self {
			component,
			aimed: None,
			shown: default(),
			seen: None,
			writing: false,
			pending: None,
		}
	}

	/// The key of the form's reach, beside its fields under
	/// [`VALUE`](Self::VALUE).
	const REACH: &'static str = "reach";
	/// The key of the component's fields in the form's record.
	const VALUE: &'static str = "value";
	/// The key of the note an edit refused leaves.
	const NOTE: &'static str = "note";

	/// Park the page's render on the inspector's first aim, so a page served
	/// before any runtime boots holds its filled form ([`Self::release`]
	/// resolves it).
	fn park(entity: &mut EntityWorldMut) {
		let id = entity.id();
		let guard = entity.world_scope(|world| {
			TemplatePending::park(
				world,
				id,
				PendingKind::Passive,
				"<ComponentInspector/>",
			)
		});
		entity.insert(PendingDependency::new(guard));
	}

	/// System: resolve what [`Self::park`] parked once the first aim pass
	/// ran and the controls followed what it filled, whatever it found, so a
	/// page lacking the component renders with no form rather than never.
	pub(super) fn release(
		parked: Query<Entity, (With<Self>, With<PendingDependency>)>,
		mut commands: Commands,
	) {
		for entity in &parked {
			commands.entity(entity).remove::<PendingDependency>();
		}
	}

	/// System: aim each inspector not yet aimed at the nearest component of
	/// its type, and generate its form over the component's schema.
	pub(super) fn aim(world: &mut World) {
		let unaimed = world
			.query::<(Entity, &Inspection)>()
			.iter(world)
			.filter(|(_, inspection)| inspection.aimed.is_none())
			.map(|(entity, inspection)| (entity, inspection.component.clone()))
			.collect::<Vec<_>>();
		for (entity, component) in unaimed {
			match Self::resolve(world, entity, &component) {
				Ok(Some((aimed, schema, value))) => {
					Self::generate(world, entity, aimed, schema, value)
				}
				Ok(None) => {}
				Err(err) => {
					// aimed at nothing, so it is not tried again
					world.entity_mut(entity).despawn_related::<Children>();
					world.handle_command_error::<Self>(err);
					if let Some(mut inspection) = world.get_mut::<Self>(entity)
					{
						inspection.component = SmolStr::default();
					}
				}
			}
		}
	}

	/// The component `entity` is aimed at, its schema and its fields, `None`
	/// while nothing at or above it carries one yet.
	fn resolve(
		world: &World,
		entity: Entity,
		component: &str,
	) -> Result<Option<(Aimed, ValueSchema, Map)>> {
		if component.is_empty() {
			return Ok(None);
		}
		let registry = world.resource::<AppTypeRegistry>().read();
		let registration = reflect_ext::registration_by_name(
			&registry, component,
		)
		.ok_or_else(|| {
			bevyhow!(
				"`<ComponentInspector component=\"{component}\">` names no registered type"
			)
		})?;
		let type_id = registration.type_id();
		let Some(component_id) = world.components().get_id(type_id) else {
			return Ok(None);
		};
		let Some(target) = AncestorQuery::<()>::world_lineage(world, entity)
			.into_iter()
			.find(|ancestor| world.entity(*ancestor).contains_id(component_id))
		else {
			return Ok(None);
		};
		let def = world
			.get_resource::<DefIds>()
			.ok_or_else(|| bevyhow!("no `DefIds`: install `CorePlugin`"))?
			.of(&registry, type_id)?;
		let aimed = Aimed {
			target,
			def,
			type_id,
			component_id,
		};
		let schema = ValueSchema::from_type_info(registration.type_info());
		let value = Self::fields_of(world, &aimed)?;
		Some((aimed, schema, value)).xok()
	}

	/// The component's fields as its entity carries them now.
	fn fields_of(world: &World, aimed: &Aimed) -> Result<Map> {
		let registry = world.resource::<AppTypeRegistry>().read();
		let reflected = registry
			.get_type_data::<ReflectComponent>(aimed.type_id)
			.and_then(|reflect| reflect.reflect(world.entity(aimed.target)))
			.ok_or_else(|| {
				bevyhow!("{} carries no `{}`", aimed.target, aimed.def)
			})?;
		reflect_value_ext::reflect_to_value(
			reflected.as_partial_reflect(),
			&registry,
		)
		.ok_or_else(|| bevyhow!("`{}` does not serialize", aimed.def))?
		.into_map()?
		.xok()
	}

	/// Generate the form of `entity` over `schema`, its record holding
	/// `value` and this site's reach.
	fn generate(
		world: &mut World,
		entity: Entity,
		aimed: Aimed,
		schema: ValueSchema,
		value: Map,
	) {
		let fields = match &schema {
			ValueSchema::Struct(schema) => schema.fields.clone(),
			_ => default(),
		};
		let rows = fields.into_iter().map(Self::row);
		let record = Record::inline(Value::Map(Map::new([
			(Self::REACH, Value::str("site")),
			(Self::VALUE, Value::Map(value.clone())),
			(Self::NOTE, Value::str("")),
		])));
		let seen = Self::changed(world, &aimed);
		let mut inspector = world.entity_mut(entity);
		inspector.despawn_related::<Children>();
		inspector.insert(record);
		if let Some(mut inspection) = inspector.get_mut::<Self>() {
			inspection.aimed = Some(aimed);
			inspection.shown = value;
			inspection.seen = seen;
		}
		let generation = rsx! {
			<div {Classes::new([SCENE_INSPECTOR_HEADER])}>
				<label>"Applies to"
					<Select field={FieldRef::new(Self::REACH)}>
						<option value="site">"This site"</option>
						<option value="everywhere">"Everywhere"</option>
					</Select>
				</label>
				<div {Classes::new([SCENE_INSPECTOR_ACTIONS])}>
					<Button action=true variant={ButtonVariant::Outlined} {InspectorReset::All}>
						"Reset all"
					</Button>
				</div>
			</div>
			<p>{FieldRef::new(Self::NOTE)}</p>
			{rows.collect::<Vec<_>>()}
		}
		.any_snippet();
		if let Err(err) =
			world.spawn(ChildOf(entity)).insert_template(generation)
		{
			world.handle_command_error::<Self>(err);
		}
	}

	/// One field's row: its control, generated from its schema alone, and
	/// its reset.
	fn row(field: NamedFieldSchema) -> Snippet {
		let key = field.key.clone();
		let label = field_name_ext::humanize(&key);
		let schema = ValueSchema::Struct(StructSchema {
			name: None,
			description: None,
			allow_additional: false,
			fields: vec![field],
		});
		rsx! {
			<div {Classes::new([SCENE_INSPECTOR_HEADER])}>
				<DynamicForm schema={schema} field={FieldRef::new(Self::VALUE)}/>
				<Button action=true variant={ButtonVariant::Text} {InspectorReset::Field(key)}>
					{format!("Reset {}", label.to_lowercase())}
				</Button>
			</div>
		}
		.any_snippet()
	}

	/// System: send what each form changed since it last showed, at its
	/// reach, and bring each form idle since to its component as its layers
	/// now lay it.
	pub(super) fn sync(world: &mut World) {
		let aimed = world
			.query::<(Entity, &Inspection, &Record)>()
			.iter(world)
			.filter_map(|(entity, inspection, record)| {
				let aimed = inspection.aimed.clone()?;
				let edited = Self::edited(&inspection.shown, record);
				Some((entity, aimed, edited, Self::reach(record)))
			})
			.collect::<Vec<_>>();
		for (entity, aimed, edited, reach) in aimed {
			if !edited.is_empty() {
				Self::send(world, entity, aimed, reach, edited);
			} else {
				Self::follow(world, entity, &aimed);
			}
		}
	}

	/// The fields `record`'s form holds unlike `shown`.
	fn edited(shown: &Map, record: &Record) -> Map {
		let Some(Ok(fields)) =
			record.value.get(Self::VALUE).map(|value| value.as_map())
		else {
			return default();
		};
		fields
			.iter()
			.filter(|(key, value)| shown.get(key.as_str()).ok() != Some(*value))
			.map(|(key, value)| (key.clone(), value.clone()))
			.collect()
	}

	/// The reach `record`'s form chose, this site where it reads none.
	fn reach(record: &Record) -> UserReach {
		record
			.value
			.get(Self::REACH)
			.and_then(|reach| reach.clone().into_serde::<UserReach>().ok())
			.unwrap_or_default()
	}

	/// Bring the form of `entity` to its component, unless a write is in
	/// flight.
	fn follow(world: &mut World, entity: Entity, aimed: &Aimed) {
		let Some(inspection) = world.get::<Self>(entity) else {
			return;
		};
		let changed = Self::changed(world, aimed);
		if inspection.writing || changed == inspection.seen {
			return;
		}
		let Ok(fields) = Self::fields_of(world, aimed) else {
			return;
		};
		let same = fields == inspection.shown;
		let mut inspector = world.entity_mut(entity);
		if let Some(mut inspection) = inspector.get_mut::<Self>() {
			inspection.seen = changed;
			if same {
				return;
			}
			inspection.shown = fields.clone();
		}
		if let Some(mut record) = inspector.get_mut::<Record>() {
			record
				.value
				.set_path(&[FieldSegment::key(Self::VALUE)], Value::Map(fields))
				.ok();
		}
	}

	/// The tick the aimed component last changed at, `None` where its
	/// entity no longer carries it.
	fn changed(world: &World, aimed: &Aimed) -> Option<Tick> {
		world
			.get_entity(aimed.target)
			.ok()?
			.get_change_ticks_by_id(aimed.component_id)
			.map(|ticks| ticks.changed)
	}

	/// Send `edited` at `reach`, or hold it for the write in flight.
	fn send(
		world: &mut World,
		entity: Entity,
		aimed: Aimed,
		reach: UserReach,
		edited: Map,
	) {
		let Some(mut inspection) = world.get_mut::<Self>(entity) else {
			return;
		};
		for (key, value) in edited.iter() {
			inspection.shown.insert(key.clone(), value.clone());
		}
		if inspection.writing {
			let pending = inspection.pending.get_or_insert((reach, default()));
			pending.0 = reach;
			pending.1.extend(edited);
			return;
		}
		inspection.writing = true;
		world.run_async_local(async move |world: AsyncWorld| -> Result {
			let mut next = Some((reach, edited));
			while let Some((reach, edited)) = next.take() {
				let written =
					Self::write(&world, entity, &aimed, reach, edited).await;
				Self::noted(&world, entity, written.err()).await;
				next = world
					.entity(entity)
					.get_mut::<Self, _>(|mut inspection| {
						let next = inspection.pending.take();
						inspection.writing = next.is_some();
						next
					})
					.await
					.unwrap_or_default();
			}
			OK
		});
	}

	/// Set `edited` at `reach` of the component `aimed` names.
	async fn write(
		world: &AsyncWorld,
		entity: Entity,
		aimed: &Aimed,
		reach: UserReach,
		edited: Map,
	) -> Result {
		Self::place(world, entity, aimed, reach)
			.await?
			.edit(|fields| {
				for (key, value) in edited {
					fields.as_map_mut()?.insert(key, value);
				}
				OK
			})
			.await?;
		Self::pinned(&world.entity(aimed.target), aimed).await
	}

	/// Where the fields set at `reach` of the component `aimed` names are kept.
	async fn place(
		world: &AsyncWorld,
		entity: Entity,
		aimed: &Aimed,
		reach: UserReach,
	) -> Result<UserPlace> {
		UserPlace::of(
			&world.entity(entity),
			aimed.target,
			aimed.def.clone(),
			reach,
		)
		.await
	}

	/// Copy the scheme a write to a [`Theme`] sets to the browser's
	/// [`SchemePin`], as every writer of the theme does.
	async fn pinned(subject: &AsyncEntity, aimed: &Aimed) -> Result {
		match aimed.type_id == core::any::TypeId::of::<Theme>() {
			true => SchemePin::copy(subject).await,
			false => OK,
		}
	}

	/// Leave `err` in the form's note, or clear it.
	async fn noted(world: &AsyncWorld, entity: Entity, err: Option<BevyError>) {
		let note = match &err {
			Some(err) => format!("Not saved: {err}"),
			None => String::new(),
		};
		if let Some(err) = err {
			warn!("ComponentInspector: {err}");
		}
		world
			.entity(entity)
			.get_mut::<Record, _>(move |mut record| {
				record
					.value
					.set_path(
						&[FieldSegment::key(Inspection::NOTE)],
						Value::str(note),
					)
					.ok();
			})
			.await
			.ok();
	}
}

/// Observer: a reset unsets its field, or every field, at the form's reach.
fn reset_fields(
	ev: On<PointerUp>,
	resets: Query<&InspectorReset>,
	inspections: AncestorQuery<(Entity, &Inspection, &Record)>,
	mut commands: Commands,
) {
	// the event bubbles; act only at the button itself
	let button = ev.event_target();
	let Ok(reset) = resets.get(button).cloned() else {
		return;
	};
	let Ok((entity, inspection, record)) = inspections.get(button) else {
		return;
	};
	let Some(aimed) = inspection.aimed.clone() else {
		return;
	};
	let reach = Inspection::reach(record);
	commands.queue_async_local(async move |world: AsyncWorld| -> Result {
		let reset = async {
			let place =
				Inspection::place(&world, entity, &aimed, reach).await?;
			match reset {
				InspectorReset::Field(key) => {
					place
						.edit(|fields| {
							fields.as_map_mut()?.remove(&key);
							OK
						})
						.await
				}
				InspectorReset::All => {
					place
						.edit(|fields| {
							fields.as_map_mut()?.clear();
							OK
						})
						.await
				}
			}?;
			Inspection::pinned(&world.entity(aimed.target), &aimed).await
		}
		.await;
		Inspection::noted(&world, entity, reset.err()).await;
		OK
	});
}

#[cfg(all(test, feature = "json"))]
mod test {
	use super::*;
	use crate::widgets::scene_editor::test_ext::*;
	use beet_net::prelude::*;

	/// A page themed by its `<main>`, inspecting that theme.
	const MAIN: &str = r##"<main {Theme{color:"#9c1f4a", primary:"#006c4f"}}><ComponentInspector component="Theme"/></main>"##;

	const RED: Color = Color::srgb(1.0, 0.0, 0.0);

	fn tables() -> TableStore { TableStore::new(InMemoryTableStore::new()) }

	/// [`MAIN`] built with my space for it and my home: `(world, root)`.
	async fn inspector() -> (World, Entity) {
		let mut world = editor_world();
		world.global_mut().insert((tables(), HomeTableStore));
		let (mut world, root) = entry_of(world, &[("main.bsx", MAIN)]).await;
		world.entity_mut(root).insert((tables(), SessionTableStore));
		settle(&mut world).await;
		(world, root)
	}

	/// The inspector's entity.
	fn inspection(world: &mut World) -> Entity {
		world
			.query_filtered::<Entity, With<Inspection>>()
			.single(world)
			.unwrap()
	}

	/// The entity whose theme the inspector edits, the page's `<main>`.
	fn themed(world: &mut World) -> Entity {
		let entity = inspection(world);
		world
			.get::<Inspection>(entity)
			.unwrap()
			.aimed
			.as_ref()
			.unwrap()
			.target
	}

	/// The theme the page wears.
	fn theme(world: &mut World) -> Theme {
		let entity = themed(world);
		world.get::<Theme>(entity).unwrap().clone()
	}

	/// Write `value` at `path` of the inspector's record, as its form does,
	/// then settle.
	async fn edit(world: &mut World, path: &[&str], value: Value) {
		let entity = inspection(world);
		world
			.get_mut::<Record>(entity)
			.unwrap()
			.value
			.set_path(
				&path
					.iter()
					.copied()
					.map(FieldSegment::key)
					.collect::<Vec<_>>(),
				value,
			)
			.unwrap();
		settle(world).await;
	}

	/// What `reach` sets of the page's theme.
	async fn set_at(
		world: &mut World,
		root: Entity,
		reach: UserReach,
	) -> Value {
		let main = themed(world);
		let fields =
			UserFields::new(world, main, DefId::of::<Theme>(), reach).unwrap();
		let records = world
			.with_state::<RecordsQuery, _>(|query| query.of(root))
			.unwrap();
		Value::Map(fields.read(&records).await.unwrap())
	}

	/// The reset button `reset` names.
	fn reset_button(world: &mut World, reset: InspectorReset) -> Entity {
		world
			.query::<(Entity, &InspectorReset)>()
			.iter(world)
			.find(|(_, found)| **found == reset)
			.map(|(entity, _)| entity)
			.unwrap()
	}

	fn red() -> Value {
		value!({ "Srgba": { "red": 1.0, "green": 0.0, "blue": 0.0, "alpha": 1.0 } })
	}

	/// A page waits for its inspector's aim, and the frame that aims it
	/// fills its controls, so a page rendered once it settles, ie served
	/// before any runtime boots, shows the component's fields rather than
	/// no form or empty pickers.
	///
	/// REGRESSION: beet.org's color schemes page was served with no form
	/// where its render beat the first frame, and with every picker empty
	/// where the form generated after the frame's controls followed their
	/// fields.
	#[beet_core::test]
	fn the_page_waits_for_its_filled_form() {
		let mut world = editor_world();
		let root = world
			.spawn_template(rsx! {
				<main {Theme{color:Color::srgb_u8(0x9c, 0x1f, 0x4a), primary:Some(Color::srgb_u8(0, 0x6c, 0x4f)), ..default()}}>
					<ComponentInspector component="Theme"/>
				</main>
			})
			.unwrap()
			.id();
		let pending = |world: &World| {
			world
				.get::<TemplatePending>(root)
				.is_some_and(|pending| !pending.is_empty())
		};
		pending(&world).xpect_true();
		world.run_schedule(Update);
		pending(&world).xpect_false();
		crate::widgets::test_ext::render_world(&mut world, root)
			.xpect_contains(r##"value="#9c1f4a""##)
			.xpect_contains(r##"value="#006c4f""##);
	}

	/// The form is the theme's schema, a row and a reset per field, on
	/// both surfaces.
	#[beet_core::test]
	async fn generates_a_row_per_field() {
		let (mut world, _) = inspector().await;
		let entity = inspection(&mut world);
		render_world(&mut world, entity)
			.xpect_contains("Applies to")
			.xpect_contains("Everywhere")
			.xpect_contains("Reset primary")
			.xpect_contains("Reset all")
			.xpect_contains("type=\"color\"");
		world.entity_mut(entity).insert(FlexBuffer::new(100));
		world.run_schedule(PostParseTree);
		world
			.entity_mut(entity)
			.take::<FlexBuffer>()
			.unwrap()
			.render_plain()
			.xpect_contains("Reset primary")
			.xpect_contains("Neutral light");
	}

	/// A field edited is set at this site alone, the theme recolored and its
	/// other fields the author's.
	#[beet_core::test]
	async fn an_edit_sets_its_field_at_this_site() {
		let (mut world, root) = inspector().await;
		edit(&mut world, &["value", "primary"], red()).await;
		let shown = theme(&mut world);
		shown.primary.xpect_eq(Some(RED));
		shown.color.xpect_eq(Color::srgb_u8(0x9c, 0x1f, 0x4a));
		set_at(&mut world, root, UserReach::Site)
			.await
			.xpect_eq(value!({ "primary": red() }));
		set_at(&mut world, root, UserReach::Everywhere)
			.await
			.xpect_eq(value!({}));
	}

	/// Chosen everywhere, an edit is my home's record.
	#[beet_core::test]
	async fn an_edit_everywhere_is_my_homes() {
		let (mut world, root) = inspector().await;
		edit(&mut world, &["reach"], Value::str("everywhere")).await;
		edit(&mut world, &["value", "primary"], red()).await;
		theme(&mut world).primary.xpect_eq(Some(RED));
		set_at(&mut world, root, UserReach::Everywhere)
			.await
			.xpect_eq(value!({ "primary": red() }));
		set_at(&mut world, root, UserReach::Site)
			.await
			.xpect_eq(value!({}));
	}

	/// A field's reset shows the author's again, the reset of the whole
	/// every field, and the form follows each.
	#[beet_core::test]
	async fn resets_a_field_and_the_whole() {
		let (mut world, root) = inspector().await;
		edit(&mut world, &["value", "primary"], red()).await;
		edit(&mut world, &["value", "color"], red()).await;
		let reset =
			reset_button(&mut world, InspectorReset::Field("primary".into()));
		click_world(&mut world, reset);
		settle(&mut world).await;
		let shown = theme(&mut world);
		shown
			.primary
			.xpect_eq(Some(Color::srgb_u8(0x00, 0x6c, 0x4f)));
		shown.color.xpect_eq(RED);
		let all = reset_button(&mut world, InspectorReset::All);
		click_world(&mut world, all);
		settle(&mut world).await;
		theme(&mut world)
			.color
			.xpect_eq(Color::srgb_u8(0x9c, 0x1f, 0x4a));
		set_at(&mut world, root, UserReach::Site)
			.await
			.xpect_eq(value!({}));
		let entity = inspection(&mut world);
		world
			.get::<Record>(entity)
			.unwrap()
			.value
			.get("value")
			.unwrap()
			.get("primary")
			.unwrap()
			.clone()
			.xpect_eq(
				Value::from_serde(&Color::srgb_u8(0x00, 0x6c, 0x4f)).unwrap(),
			);
	}

	/// A field another writer set, another tab's, reaches the form.
	#[beet_core::test]
	async fn follows_a_change_made_elsewhere() {
		let (mut world, _) = inspector().await;
		let main = themed(&mut world);
		let fields = UserFields::new(
			&world,
			main,
			DefId::of::<Theme>(),
			UserReach::Site,
		)
		.unwrap();
		world
			.run_async_local_then(async move |world| {
				fields
					.set(
						&world.entity(main),
						value!({ "primary": red() }).into_map()?,
					)
					.await
			})
			.await
			.unwrap();
		settle(&mut world).await;
		let entity = inspection(&mut world);
		world
			.get::<Record>(entity)
			.unwrap()
			.value
			.get("value")
			.unwrap()
			.get("primary")
			.unwrap()
			.clone()
			.xpect_eq(red());
	}
}
