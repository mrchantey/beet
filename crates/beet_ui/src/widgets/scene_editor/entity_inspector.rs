//! [`EntityInspector`]: the selected entity as the list of components it is.
use super::SceneQuery;
use super::SceneSelection;
use super::style::*;
use crate::prelude::Button;
use crate::prelude::*;
use crate::widgets::schema_ui::field_layout::empty_note;
use crate::widgets::schema_ui::value_rebuild::RebuildKey;
use crate::widgets::schema_ui::value_rebuild::ValueRebuild;
use beet_core::prelude::*;
use beet_scene::prelude::*;

/// The entity the scene's [`SceneSelection`] names, as a form over the keyed
/// map it is ([`MapSchema::Keyed`]) at its document path.
///
/// An entity is a list of components, never a struct of a million optionals,
/// so the inspector is the form's map arm specialized twice: each component
/// is typed by the schema registered under its key, the add-entry key is a
/// component picker over the registry, and remove is the per-entry button the
/// map arm already has. A `ChildOf` entry's control is the entity picker, so
/// reparenting is an edit of that field. Above the form, the entity's label
/// and the two structural edits the form cannot express: a child added under
/// it, and the entity removed with its subtree.
///
/// The form is one generation per selection, respawned when the selection
/// changes and left alone while it does not, so typing into it is never
/// interrupted by the edit it makes.
///
/// An instance of another document ([`Instance`]) also shows its props as a form
/// over its target's own schema, the [`Props`] the target's fields declare,
/// read through the by-location index with no second declaration, writing
/// `Instance.props` whole, so the instance rebuilds with what it now passes.
#[template]
pub fn EntityInspector() -> impl Bundle {
	rsx! {
		<div {(InspectorHolder::default(), Classes::new([SCENE_INSPECTOR]))}/>
	}
}

/// Marks an [`EntityInspector`], remembering what its generation shows.
#[derive(Debug, Default, Component)]
pub(super) struct InspectorHolder {
	shown: Shown,
}

/// What an inspector's generation was built for.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
enum Shown {
	#[default]
	Nothing,
	/// No scene is bound yet.
	NoScene,
	/// A scene with nothing selected.
	NoSelection,
	/// The entity at this key.
	Entity(EntityKey),
}

/// The structural edits the inspector's header offers, which the form over
/// one entity cannot express.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Component)]
#[component(on_add = hook_ext::observe(apply_inspector_action))]
pub(super) enum InspectorAction {
	/// Spawn a new entity under the selected one and select it.
	AddChild,
	/// Remove the selected entity and everything it owns, selecting its
	/// parent.
	Remove,
}

/// System: regenerate each inspector whose selection changed.
pub(super) fn rebuild_inspectors(
	mut holders: Query<(Entity, &mut InspectorHolder, Option<&Children>)>,
	scene: SceneQuery,
	selections: Query<&SceneSelection>,
	mut commands: Commands,
) {
	for (entity, mut holder, children) in holders.iter_mut() {
		let selection = scene
			.host(entity)
			.and_then(|host| selections.get(host).ok());
		let wanted = match selection {
			None => Shown::NoScene,
			Some(SceneSelection(None)) => Shown::NoSelection,
			Some(SceneSelection(Some(key))) => Shown::Entity(key.clone()),
		};
		if holder.shown == wanted {
			continue;
		}
		holder.shown = wanted.clone();
		for child in children.into_iter().flat_map(|children| children.iter()) {
			commands.entity(child).despawn();
		}
		commands
			.spawn(ChildOf(entity))
			.insert_template(generation(wanted));
	}
}

/// One generation of the inspector.
fn generation(shown: Shown) -> Snippet {
	match shown {
		Shown::Nothing | Shown::NoScene => {
			empty_note("No scene document to edit")
		}
		Shown::NoSelection => empty_note("Select an entity in the tree"),
		Shown::Entity(key) => {
			let field = FieldRef::new(SceneEntities::entity_path(&key));
			rsx! {
				<div {Classes::new([SCENE_INSPECTOR_HEADER])}>
					{title(key.clone())}
					<div {Classes::new([SCENE_INSPECTOR_ACTIONS])}>
						<Button
							action=true
							variant={ButtonVariant::Tonal}
							{InspectorAction::AddChild}
						>"Add child"</Button>
						<Button
							action=true
							variant={ButtonVariant::Text}
							{InspectorAction::Remove}
						>"Remove"</Button>
					</div>
				</div>
				<DynamicForm
					schema={ValueSchema::Map(MapSchema::Keyed)}
					field={field}
				/>
				{instance_props(key)}
			}
			.any_snippet()
		}
	}
}

/// The entity's label as the tree shows it, riding its own rebuild keyed on
/// the label so a rename reaches the title without regenerating the form
/// being typed into.
fn title(key: EntityKey) -> Snippet {
	let label_key = key.clone();
	let rebuild = ValueRebuild::new(
		move |scene| vec![RebuildKey::Name(label(scene, &label_key).into())],
		move |_resolver, scene, _key| {
			let label = label(scene, &key);
			rsx! { <span {Classes::new([SCENE_INSPECTOR_TITLE])}>{label}</span> }
				.any_snippet()
		},
	);
	rsx! { <span {(FieldRef::default(), rebuild)}/> }.any_snippet()
}

/// The props of the instance at `key`, a form over its target's schema riding a
/// rebuild keyed on the target, so naming another document regenerates it
/// and typing into it does not.
fn instance_props(key: EntityKey) -> Snippet {
	let target_key = key.clone();
	let rebuild = ValueRebuild::new(
		move |scene| {
			instance_target(scene, &target_key)
				.map(|target| vec![RebuildKey::Name(target)])
				.unwrap_or_default()
		},
		move |_resolver, _scene, rebuild_key| {
			let RebuildKey::Name(target) = rebuild_key else {
				return rsx! { <span/> }.any_snippet();
			};
			let Ok(target) = FwdPath::new(target.as_str()) else {
				return rsx! { <span/> }.any_snippet();
			};
			let field = FieldRef::new(
				SceneEntities::entity_path(&key)
					.with_pushed(FieldSegment::key(
						DefId::of::<Instance>().as_str(),
					))
					.with_pushed(FieldSegment::key("props")),
			);
			rsx! {
				<span {Classes::new([SCENE_INSPECTOR_TITLE])}>"Props"</span>
				<DynamicForm schema={ValueSchema::document(target)} field={field}/>
			}
			.any_snippet()
		},
	);
	rsx! { <div {(FieldRef::default(), rebuild)}/> }.any_snippet()
}

/// The document the instance at `key` in `scene` instantiates, if it is one.
fn instance_target(scene: &Value, key: &EntityKey) -> Option<SmolStr> {
	SceneEntities::of(scene)
		.ok()?
		.components(key.clone())?
		.get(DefId::of::<Instance>().as_str())
		.ok()?
		.get("document")?
		.as_str()
		.ok()
		.map(SmolStr::from)
}

/// The label of the entity at `key` in `scene`, or the key alone while the
/// document has not synced.
fn label(scene: &Value, key: &EntityKey) -> String {
	SceneEntities::of(scene)
		.map(|entities| entities.label(key))
		.unwrap_or_else(|_| key.to_string())
}

/// Observer: a header button applies its structural edit to the scene
/// document and moves the selection where the edit leaves it.
fn apply_inspector_action(
	ev: On<PointerUp>,
	actions: Query<&InspectorAction>,
	scene: SceneQuery,
	mut selections: Query<&mut SceneSelection>,
	mut docs: RecordQuery,
) -> Result {
	// the event bubbles; act only at the button itself
	let target = ev.event_target();
	let Ok(action) = actions.get(target) else {
		return OK;
	};
	let Some(host) = scene.host(target) else {
		return OK;
	};
	let Some(selected) = selections.get(host)?.0.clone() else {
		return OK;
	};
	let action = *action;
	let next =
		docs.with_field(target, &FieldRef::default(), |scene| match action {
			InspectorAction::AddChild => add_child(scene, &selected),
			InspectorAction::Remove => remove(scene, &selected),
		})??;
	selections.get_mut(host)?.set_if_neq(SceneSelection(next));
	OK
}

/// Add an entity under `parent`, keyed as an insert keys one, no release
/// minting it, and answer its key for selection.
fn add_child(
	scene: &mut Value,
	parent: &EntityKey,
) -> Result<Option<EntityKey>> {
	let key = ScenePatch::insert_key(parent);
	SceneEntities::of_mut(scene)?.insert_entity(
		&key,
		Map::new([(DefId::of::<ChildOf>().as_str(), parent.reference())]),
	);
	Some(key).xok()
}

/// Remove `key` and every entity it owns, transitively, answering the parent
/// it sat under for selection.
fn remove(scene: &mut Value, key: &EntityKey) -> Result<Option<EntityKey>> {
	let entities = SceneEntities::of(scene)?;
	let parent = entities.target(key, &DefId::of::<ChildOf>());
	// an owner is a parent or, for an attribute entity, its element
	let owner = |key: &EntityKey| {
		entities
			.target(key, &DefId::of::<ChildOf>())
			.or_else(|| entities.target(key, &DefId::of::<AttributeOf>()))
	};
	let mut removed = vec![key.clone()];
	let mut frontier = vec![key.clone()];
	while let Some(current) = frontier.pop() {
		for owned in entities
			.keys()?
			.into_iter()
			.filter(|candidate| owner(candidate).as_ref() == Some(&current))
		{
			removed.push(owned.clone());
			frontier.push(owned);
		}
	}
	let mut entities = SceneEntities::of_mut(scene)?;
	for key in removed {
		entities.remove_entity(key);
	}
	Ok(parent)
}

#[cfg(test)]
mod test {
	use super::*;
	use crate::widgets::scene_editor::test_ext;
	use crate::widgets::schema_ui::test_ext as schema_test_ext;
	use beet_scene::prelude::Activation;

	const CHILD_OF: DefId = def_id!("org.beet.vnd.bevyecs#childOf");

	/// The name a control bound to the component keyed `component` of the
	/// entity at `key` renders under.
	fn control(key: &EntityKey, component: &str) -> String {
		let mut path = SceneEntities::entity_path(key);
		path.push(FieldSegment::ObjectKey(component.into()));
		path.to_string()
	}

	/// Selecting an entity generates a form over its components, one card per
	/// component typed by the schema its key names.
	#[beet_core::test]
	async fn selection_generates_the_component_form() {
		let (mut world, host) = test_ext::editor().await;
		test_ext::render_html(&mut world)
			.xpect_contains("Select an entity in the tree");
		let heading = test_ext::key(&world, host, " h1");
		test_ext::select(&mut world, &heading);
		let html = test_ext::render_html(&mut world);
		html.clone()
			.xpect_contains(">#0/h1.0 h1</span>")
			// the element's tag is a text control, its parent an entity picker
			.xpect_contains(&format!(
				"name=\"{}\"",
				control(&heading, "org.beet.core#element")
			))
			.xpect_contains(&format!(
				"<select name=\"{}\"",
				control(&heading, CHILD_OF.as_str())
			))
			.xpect_contains("Add component");
		html.xpect_contains("<label>Element<input");
	}

	/// Typing into a component's control edits the document, and the live
	/// instance follows in place.
	#[beet_core::test]
	async fn an_edit_reaches_the_document_and_the_world() {
		let (mut world, host) = test_ext::editor().await;
		let garden = test_ext::key(&world, host, "\"Garden\"");
		test_ext::select(&mut world, &garden);
		let bound = schema_test_ext::bound(
			&mut world,
			&control(&garden, "org.beet.core#value"),
		);
		world
			.entity_mut(bound)
			.get_mut::<Value>()
			.unwrap()
			.set_if_neq(Value::str("Orchard"));
		test_ext::settle_world(&mut world);
		let text = test_ext::live(&mut world, &garden);
		world
			.get::<Value>(text)
			.unwrap()
			.as_str()
			.unwrap()
			.xpect_eq("Orchard");
		// the tree's row followed the rename
		test_ext::render_charcell(&mut world).xpect_contains("\"Orchard\"");
	}

	/// An instance's props are a form over its target's schema: typing into it
	/// writes `Instance.props`, and the live instance rebuilds with what it now
	/// passes.
	#[beet_core::test]
	async fn an_instance_edits_its_props_through_its_target() {
		let (mut world, host) = test_ext::editor_over_files(&[
			(
				"page.bsx",
				r#"<main><Instance document="./Card" props={{title:"one"}}/></main>"#,
			),
			(
				"Card.bsx",
				r#"<StringField name="title" description="The heading"/><i>{$prop:title}</i>"#,
			),
			("main.bsx", r#"<div><Instance document="./page"/><SceneEditor/></div>"#),
		])
		.await;
		let scene = test_ext::document_of(&mut world, host);
		let entities = SceneEntities::of(&scene).unwrap();
		let site = entities
			.keys()
			.unwrap()
			.into_iter()
			.find(|key| {
				entities.components(key.clone()).is_some_and(|components| {
					components.contains(DefId::of::<Instance>().as_str())
				})
			})
			.unwrap();
		test_ext::select(&mut world, &site);
		test_ext::render_html(&mut world).xpect_contains("Props");
		let mut path = SceneEntities::entity_path(&site);
		path.push(FieldSegment::key(DefId::of::<Instance>().as_str()));
		path.push(FieldSegment::key("props"));
		path.push(FieldSegment::key("title"));
		let bound = schema_test_ext::bound(&mut world, &path.to_string());
		world
			.entity_mut(bound)
			.get_mut::<Value>()
			.unwrap()
			.set_if_neq(Value::str("two"));
		test_ext::settle(&mut world).await;
		world
			.query_once::<&Activation>()
			.into_iter()
			.filter(|activation| activation.path.as_str() == "Card.bsx")
			.any(|activation| {
				activation.instance.props == Some(value!({ "title": "two" }))
			})
			.xpect_true();
		world
			.query_once::<&Value>()
			.into_iter()
			.any(|value| value.as_str().is_ok_and(|text| text == "two"))
			.xpect_true();
	}

	/// Adding a component through the picker inserts its zero, which the live
	/// instance applies, and removing it through its card drops it again.
	#[beet_core::test]
	async fn a_component_is_added_and_removed() {
		let (mut world, host) = test_ext::editor().await;
		let paragraph_key = test_ext::key(&world, host, " p");
		test_ext::select(&mut world, &paragraph_key);
		let paragraph = test_ext::live(&mut world, &paragraph_key);
		let picker = test_ext::component_picker(&mut world);
		world
			.entity_mut(picker)
			.get_mut::<Value>()
			.unwrap()
			.set_if_neq(Value::str(DefId::of::<Name>().as_str()));
		let add = schema_test_ext::collection_add(
			&mut world,
			&SceneEntities::entity_path(&paragraph_key).to_string(),
		);
		test_ext::click_world(&mut world, add);
		world.get::<Name>(paragraph).unwrap().as_str().xpect_eq("");
		test_ext::render_html(&mut world).xpect_contains("<label>Name<input");

		let remove =
			test_ext::remove_button(&mut world, DefId::of::<Name>().as_str());
		test_ext::click_world(&mut world, remove);
		world.get::<Name>(paragraph).xpect_none();
		test_ext::render_html(&mut world)
			.xnot()
			.xpect_contains("<label>Name<input");
	}

	/// Choosing another parent in the `ChildOf` picker reparents the live
	/// entity, and the tree redraws it under its new parent.
	#[beet_core::test]
	async fn a_reparent_moves_the_entity() {
		let (mut world, host) = test_ext::editor().await;
		let (heading_key, paragraph_key) = (
			test_ext::key(&world, host, " h1"),
			test_ext::key(&world, host, " p"),
		);
		test_ext::select(&mut world, &paragraph_key);
		let (heading, paragraph) = (
			test_ext::live(&mut world, &heading_key),
			test_ext::live(&mut world, &paragraph_key),
		);
		let picker = schema_test_ext::element_in(&mut world, "select");
		world
			.entity_mut(picker)
			.get_mut::<Value>()
			.unwrap()
			.set_if_neq(Value::str(heading_key.to_string()));
		test_ext::settle_world(&mut world);
		world
			.get::<ChildOf>(paragraph)
			.unwrap()
			.parent()
			.xpect_eq(heading);
		SceneEntities::of(&test_ext::document_of(&mut world, host))
			.unwrap()
			.target(&paragraph_key, &CHILD_OF)
			.unwrap()
			.xpect_eq(heading_key);
		// the heading, now the last child, draws its two children beneath it
		test_ext::render_charcell(&mut world)
			.xpect_contains("└ #0/h1.0 h1")
			.xpect_contains("  ├ #0/h1.0/#text.0 \"Garden\"")
			.xpect_contains("  └ #0/p.0 p");
	}

	/// The header's structural edits: a child is added under the selection,
	/// keyed as an insert so a patch spells it, and selected, and a removal
	/// takes the subtree and selects the parent.
	#[beet_core::test]
	async fn a_child_is_added_and_a_subtree_removed() {
		let (mut world, host) = test_ext::editor().await;
		let paragraph_key = test_ext::key(&world, host, " p");
		test_ext::select(&mut world, &paragraph_key);
		let add =
			test_ext::header_button(&mut world, InspectorAction::AddChild);
		test_ext::click_world(&mut world, add);
		let child_key = world
			.get::<SceneSelection>(host)
			.unwrap()
			.0
			.clone()
			.unwrap();
		ScenePatch::is_inserted(&child_key).xpect_true();
		child_key
			.to_string()
			.xpect_starts_with(&format!("{paragraph_key}/+"));
		let paragraph = test_ext::live(&mut world, &paragraph_key);
		let child = test_ext::live(&mut world, &child_key);
		world
			.get::<ChildOf>(child)
			.unwrap()
			.parent()
			.xpect_eq(paragraph);

		test_ext::select(&mut world, &paragraph_key);
		let remove =
			test_ext::header_button(&mut world, InspectorAction::Remove);
		test_ext::click_world(&mut world, remove);
		world
			.get::<SceneSelection>(host)
			.unwrap()
			.xpect_eq(SceneSelection(Some(EntityKey::ROOT)));
		world.get_entity(paragraph).is_err().xpect_true();
		world.get_entity(child).is_err().xpect_true();
		let scene = test_ext::document_of(&mut world, host);
		let entities = SceneEntities::of(&scene).unwrap();
		entities.contains(&paragraph_key).xpect_false();
		entities.contains(&child_key).xpect_false();
	}

	/// A component holding a rotation and a color, each inspected by its
	/// parts.
	#[derive(Debug, Clone, PartialEq, Component, Reflect)]
	#[reflect(Component, Default)]
	struct Tile {
		rotation: Quat,
		color: Color,
	}

	impl Default for Tile {
		fn default() -> Self {
			Self {
				rotation: Quat::IDENTITY,
				color: Color::srgb(0.8, 0.4, 0.2),
			}
		}
	}

	/// An editor over a page whose paragraph holds a [`Tile`], its color
	/// authored as its default is, selected: `(world, host, paragraph)`.
	async fn tile_editor() -> (World, Entity, EntityKey) {
		let world = test_ext::editor_world();
		world
			.resource::<AppTypeRegistry>()
			.write()
			.register::<Tile>();
		let (mut world, host) = test_ext::editor_of(world, &[
			(
				test_ext::PAGE_PATH.as_str(),
				r##"<main><h1>Garden</h1><p {Tile{color:"#cc6633"}}/></main>"##,
			),
			("main.bsx", test_ext::MAIN),
		])
		.await;
		let paragraph = test_ext::key(&world, host, " p");
		test_ext::select(&mut world, &paragraph);
		(world, host, paragraph)
	}

	/// The live paragraph's [`Tile`].
	fn tile(world: &mut World, paragraph: &EntityKey) -> Tile {
		let live = test_ext::live(world, paragraph);
		world.get::<Tile>(live).unwrap().clone()
	}

	/// Type `value` into the part control bound to `part`, then settle.
	async fn set_part(world: &mut World, part: &str, value: f64) {
		let bound = schema_test_ext::bound(world, part);
		world
			.entity_mut(bound)
			.get_mut::<Value>()
			.unwrap()
			.set_if_neq(Value::from(value));
		test_ext::settle(world).await;
	}

	/// A rotation is shown as its angles and a color as its perceptual parts,
	/// on either surface, with no widget of their own.
	#[beet_core::test]
	async fn a_field_view_shows_its_parts() {
		let (mut world, ..) = tile_editor().await;
		let parts = [
			"Pitch",
			"Yaw",
			"Roll",
			"Lightness",
			"Chroma",
			"Hue",
			"Alpha",
		];
		let html = test_ext::render_html(&mut world);
		for part in parts {
			html.clone().xpect_contains(&format!("<label>{part}<input"));
		}
		// the quaternion's own fields are never shown
		html.xnot().xpect_contains("<label>W<input");
		let frame = test_ext::render_charcell(&mut world);
		for part in parts {
			frame.clone().xpect_contains(part);
		}
	}

	/// An edit of one part writes its whole field once, so one undo reverts
	/// it, and the color keeps the space it was authored in.
	#[beet_core::test]
	async fn a_part_edit_is_undone_in_one_step() {
		let (mut world, host, paragraph) = tile_editor().await;
		set_part(&mut world, "y", 90.).await;
		tile(&mut world, &paragraph)
			.rotation
			.angle_between(Quat::from_rotation_y(90f32.to_radians()))
			// an angle near zero is read through an arc cosine, so coarsely
			.xpect_close_within(0., 1e-2);
		set_part(&mut world, "hue", 200.).await;
		let color = tile(&mut world, &paragraph).color;
		matches!(color, Color::Srgba(_)).xpect_true();
		Oklcha::from(color).hue.xpect_close_within(200., 1e-2);

		SceneDocument::undo(&mut world, host).unwrap();
		test_ext::settle(&mut world).await;
		tile(&mut world, &paragraph)
			.color
			.xpect_eq(Tile::default().color);
		SceneDocument::undo(&mut world, host).unwrap();
		test_ext::settle(&mut world).await;
		tile(&mut world, &paragraph).xpect_eq(Tile::default());
		world
			.get::<EditHistory>(host)
			.unwrap()
			.can_undo()
			.xpect_false();
	}
}
