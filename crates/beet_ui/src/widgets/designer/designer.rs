//! [`Designer`]: a tool built from a document, its designs listed beside a
//! generated editor and a live preview.
use super::style::*;
use crate::prelude::Button;
use crate::prelude::*;
use beet_core::prelude::*;
use beet_scene::prelude::*;

/// A designer over a document with fields: the document's own body drawing
/// the open design, its designs listed, and a form generated from its fields
/// editing the open one in a [`Draft`]. It names no design and no script, so
/// any document with fields and a body drawing its props gets one.
///
/// ```html
/// <Designer document="design/Logo.bsx" presets="design/logo" collection="org.beet.site.logo">
/// 	<p>Drawn again beside the preview, by the same props.</p>
/// 	<Button slot="actions" variant=ButtonVariant::Outlined action>Swap</Button>
/// 	<ComponentInspector slot="panel" component="Theme"/>
/// </Designer>
/// ```
///
/// - **The designs** are one [`RecordRows`]: the package's files of
///   `presets`, each read as a value of the document's fields (or of
///   `fields`, a schema of its own the document shares), beside the user's
///   records of `collection`, which the entry declares with the same fields
///   (`<Collection fields="design/Logo.bsx"/>`). A design is any value its
///   fields describe, a scalar or a list as much as an object, though a
///   user's own is a record, which holds named fields, so a scalar or list
///   design is the package's files and the user's patches over them alone.
///   Each row opens, and offers what its [`RowMark`] allows: only the
///   user's own renames and deletes, only a file they changed reverts, and
///   only a row its author may commit commits.
/// - **The open design** is the row `select` names in the url, else `open`,
///   the published design `default.json` by default, so a plain url shows
///   what the package publishes.
/// - **The editor** edits the open design in a [`Draft`]: a name for the
///   next new design, save as new, rename or commit ([`RecordName`]), the
///   draft's verbs, a link showing the design as it stands to anyone, its changes as text ([`RecordChanges`]) and a form generated from
///   the fields ([`DynamicForm`]).
/// - **The preview** instantiates the document with the open design as its
///   props ([`Instance::record_props`]), so it draws each edit as it is made.
///
/// Its slots hold a page's own extras: the default slot's children are the
/// preview's own slot children, drawn by the same props where the document
/// places its `<slot/>`, `actions` sits beside the draft's verbs, and
/// `panel` below the editor.
#[template(system)]
pub fn Designer(
	/// The document whose fields are a design and whose body draws one.
	#[prop(required)]
	document: DocPath,
	/// The document whose fields a design is, the `document`'s own where
	/// omitted: a schema shared from a document of its own, which the
	/// `document` declares as its root (`<DocumentField document=".."/>`).
	#[prop]
	fields: Option<DocPath>,
	/// The package's folder of published designs, each a value of the
	/// document's fields.
	#[prop]
	presets: Option<FwdPath>,
	/// The collection of the user's own designs, which the entry declares
	/// with the document's fields.
	#[prop]
	collection: Option<Nsid>,
	/// The url param naming the open design.
	#[prop(default = SmolStr::new_static("design"))]
	select: SmolStr,
	/// The design opened where the url names none.
	#[prop(default = SmolStr::new_static("default"))]
	open: SmolStr,
	mut commands: Commands,
) -> impl Bundle {
	let mut rows = RecordRows::default()
		.with_fields(fields.unwrap_or_else(|| document.clone()))
		.with_select(select)
		.with_open(open);
	if let Some(presets) = presets {
		rows = rows.with_folder(presets);
	}
	if let Some(collection) = collection {
		rows = rows.with_collection(collection);
	}
	// spawned first, so the preview and the editor bind to it by entity
	let list = commands
		.spawn(rsx! {
			<ul {(rows, Classes::new([DESIGNER_ROWS]))}>
				<template {Prefab}>{design_row(document.clone())}</template>
			</ul>
		})
		.id();
	rsx! {
		<section {(Draft, Classes::new([DESIGNER]))}>
			<div {(RecordRef(list), Classes::new([DESIGNER_STAGE]))}>
				{preview(document)}
			</div>
			<div {Classes::new([DESIGNER_PANEL])}>
				<fieldset {Classes::new([classes::CARD_OUTLINED])}>
					<legend {Classes::new([classes::TEXT_TITLE_SMALL])}>"Designs"</legend>
					{list}
				</fieldset>
				<div {(RecordRef(list), Classes::new([DESIGNER_EDITOR]))}>
					<label {Classes::new([DESIGNER_NAME])}>"Design name"<RecordName/></label>
					<div {Classes::new([DESIGNER_ACTIONS])}>
						<Button variant=ButtonVariant::Tonal action=true {RecordAction::SaveDraft}>"Save"</Button>
						<Button variant=ButtonVariant::Tonal action=true {RecordAction::SaveAs}>"Save as new"</Button>
						<Button variant=ButtonVariant::Tonal action=true {RecordAction::Create}>"New"</Button>
						<Button variant=ButtonVariant::Outlined action=true {RecordAction::DiscardDraft}>"Discard"</Button>
						<Button variant=ButtonVariant::Outlined action=true {RecordAction::Reset}>"Reset"</Button>
						<Button variant=ButtonVariant::Outlined action=true {RecordAction::Share}>"Copy link"</Button>
						<slot name="actions"/>
					</div>
					<label {Classes::new([DESIGNER_CHANGES])}>"Design changes, paste to load"<RecordChanges/></label>
					<DynamicForm/>
				</div>
				<slot name="panel"/>
			</div>
		</section>
	}
}

/// A page holding one boots its runtime at once, which lists, opens and
/// saves its designs.
impl NeedsRuntime for Designer {}

/// The open design drawn by the document's own body, the default slot's
/// children its slot children.
fn preview(document: DocPath) -> Snippet {
	Snippet::from_bundle((
		Instance::new(document),
		Instance::record_props(FieldPath::default()),
		children![SlotTarget::new()],
	))
}

/// One listed design: its thumbnail and name opening it, then the verbs its
/// mark allows, each in a span the mark's rules reach. The row's own element
/// leads with its mark on a terminal, so its controls sit a level in.
fn design_row(document: DocPath) -> impl Bundle {
	let thumbnail = Snippet::from_bundle((
		Instance::new(document),
		Instance::record_props(FieldPath::default()),
	));
	rsx! {
		<li>
			<div {Classes::new([DESIGNER_ROW])}>
				<button type="button" {(RecordAction::Open, Classes::new([classes::BTN, classes::BTN_TEXT, DESIGNER_OPEN]))}>
					<div {Classes::new([DESIGNER_THUMBNAIL, classes::TERMINAL_HIDDEN])}>{thumbnail}</div>
					<span>"Open "<RowLabel/>", "<RowMarkLabel/></span>
				</button>
				<span {Classes::new([DESIGNER_REVERT])} title="Remove your change, back to the package's">
					<Button variant=ButtonVariant::Text action=true {RecordAction::Revert}>"Revert"</Button>
				</span>
				<span {Classes::new([DESIGNER_COMMIT])} title="Write the design into the package for you to commit: into its file, or as a new preset under the name above">
					<Button variant=ButtonVariant::Text action=true {RecordAction::Commit}>"Commit"</Button>
				</span>
				<span {Classes::new([DESIGNER_RENAME])} title="Rename your design to the name above">
					<Button variant=ButtonVariant::Text action=true {RecordAction::Rename}>"Rename"</Button>
				</span>
				<span {Classes::new([DESIGNER_DELETE])} title="Delete your design, undone from the toast">
					<Button variant=ButtonVariant::Text action=true {RecordAction::Delete}>"Delete"</Button>
				</span>
			</div>
		</li>
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use crate::widgets::scene_editor::test_ext::editor_world;
	use crate::widgets::scene_editor::test_ext::settle;
	use crate::widgets::scene_editor::test_ext::user_entry_of;
	use crate::widgets::test_ext::click_world;
	use crate::widgets::test_ext::element_in;
	use beet_core::prelude::*;
	use beet_scene::prelude::*;

	/// A card's two knobs, and its body drawing them beside its slot.
	const CARD: &str = r#"<StringField name="title" default="untitled"/>
<U8Field name="count" default=3/>
<p>card {$prop:title} x{$prop:count}</p>
<slot/>"#;

	/// A page of nothing but a designer over the card, its extra drawn
	/// beside the preview from the open design.
	const MAIN: &str = r#"<main>
	<Collection name="org.beet.test.card" key="any" fields="Card.bsx"/>
	<Designer document="Card.bsx" presets="cards" collection="org.beet.test.card">
		<span>extra {$record:title}</span>
	</Designer>
</main>"#;

	/// A published card titled `title`.
	fn card_file(title: &str) -> String {
		format!(
			r#"{{"schema":{{"Ref":{{"Document":"Card.bsx"}}}},"value":{{"title":"{title}","count":5}}}}"#
		)
	}

	/// The page over the package's `default` and `spare` cards, built and
	/// settled, the user's records in memory.
	async fn designer() -> World {
		let default = card_file("first");
		let spare = card_file("spare");
		designer_of(&[
			("main.bsx", MAIN),
			("Card.bsx", CARD),
			("cards/default.json", &default),
			("cards/spare.json", &spare),
		])
		.await
	}

	/// The entry `main.bsx` of `files` built, the user's records in memory,
	/// its raised errors recorded.
	async fn designer_of(files: &[(&str, &str)]) -> World {
		let mut world = editor_world();
		RaisedErrors::record(&mut world);
		user_entry_of(world, files).await.0
	}

	/// The page as a terminal paints it.
	fn painted(world: &mut World) -> String {
		let main = element_in(world, "main");
		world.entity_mut(main).insert(FlexBuffer::new(100));
		world.run_schedule(beet_core::prelude::PostParseTree);
		world
			.entity_mut(main)
			.take::<FlexBuffer>()
			.unwrap()
			.render_plain()
	}

	/// Each listed design's name and mark, in list order.
	fn rows(world: &mut World) -> Vec<(String, RowMark)> {
		let list = world
			.query_filtered_once::<Entity, With<RecordRows>>()
			.into_iter()
			.next()
			.expect("no list");
		world
			.get::<Children>(list)
			.map(|children| children.iter().collect::<Vec<_>>())
			.unwrap_or_default()
			.into_iter()
			.filter_map(|row| {
				let entity = world.entity(row);
				Some((
					entity.get::<RecordRow>()?.name.to_string(),
					*entity.get::<RowMark>()?,
				))
			})
			.collect()
	}

	/// The listed designs a draft holds an unsaved edit of.
	fn unsaved(world: &mut World) -> Vec<String> {
		world
			.query_filtered_once::<&RecordRow, With<UnsavedRecord>>()
			.into_iter()
			.map(|row| row.name.to_string())
			.collect()
	}

	/// The control asking for `action`, the one in the row named `row`
	/// where given.
	fn action(
		world: &mut World,
		action: RecordAction,
		row: Option<&str>,
	) -> Entity {
		let row = row.map(|name| {
			world
				.query_once::<(Entity, &RecordRow)>()
				.into_iter()
				.find(|(_, row)| row.name == name)
				.unwrap_or_else(|| panic!("no row `{name}`"))
				.0
		});
		world
			.query_once::<(Entity, &RecordAction)>()
			.into_iter()
			.filter(|(_, found)| **found == action)
			.map(|(entity, _)| entity)
			.collect::<Vec<_>>()
			.into_iter()
			.find(|control| {
				row.is_none_or(|row| is_within(world, *control, row))
			})
			.unwrap_or_else(|| panic!("no {action:?}"))
	}

	/// Whether `entity` is `ancestor` or beneath it.
	fn is_within(world: &World, entity: Entity, ancestor: Entity) -> bool {
		let mut next = Some(entity);
		while let Some(current) = next {
			if current == ancestor {
				return true;
			}
			next = world.get::<ChildOf>(current).map(ChildOf::parent);
		}
		false
	}

	/// The editor, whose form's controls an edit goes through.
	fn editor(world: &mut World) -> Entity {
		world
			.query_once::<(Entity, &Classes)>()
			.into_iter()
			.find(|(_, classes)| {
				classes.contains_name(&super::super::style::DESIGNER_EDITOR)
			})
			.map(|(entity, _)| entity)
			.expect("no editor")
	}

	/// The editor's control bound to `path`, naming every path where none
	/// is. The preview's own prop bindings resolve paths too, so a control
	/// is found within the editor alone.
	fn control(world: &mut World, path: &str) -> Entity {
		let editor = editor(world);
		let controls = world
			.query_once::<(Entity, &ResolvedFieldPath)>()
			.into_iter()
			.filter(|(entity, _)| is_within(world, *entity, editor))
			.map(|(entity, resolved)| (entity, resolved.field_path.to_string()))
			.collect::<Vec<_>>();
		controls
			.iter()
			.find(|(_, found)| found == path)
			.map(|(entity, _)| *entity)
			.unwrap_or_else(|| {
				let paths =
					controls.iter().map(|(_, found)| found).collect::<Vec<_>>();
				panic!("no control at `{path}` of {paths:?}")
			})
	}

	/// New creates a design of the user's from the document's defaults and
	/// opens it, whatever design was open.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn a_new_design_starts_from_the_defaults() {
		let mut world = designer().await;
		let new = action(&mut world, RecordAction::Create, None);
		click_world(&mut world, new);
		settle(&mut world).await;
		rows(&mut world)
			.into_iter()
			.filter(|(_, mark)| *mark == RowMark::Created)
			.count()
			.xpect_eq(1);
		painted(&mut world)
			.xpect_contains("card untitled x3")
			.xnot()
			.xpect_contains("card first x5");
	}

	/// The open design drawn by the card's own body, its extra beside it, the
	/// package's cards listed published and the editor generated from the
	/// card's fields.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn draws_lists_and_edits_the_open_design() {
		let mut world = designer().await;
		painted(&mut world)
			.xpect_contains("card first x5")
			.xpect_contains("extra first")
			.xpect_contains("Open default, upstream")
			.xpect_contains("Open spare, upstream")
			.xpect_contains("Design name");
		rows(&mut world).xpect_eq(vec![
			("default".into(), RowMark::Upstream),
			("spare".into(), RowMark::Upstream),
		]);
		// the form's control for `title` edits the open design, and the
		// preview draws the edit
		let title = control(&mut world, "title");
		*world.get_mut::<Value>(title).unwrap() = Value::str("second");
		settle(&mut world).await;
		painted(&mut world).xpect_contains("card second x5");
		unsaved(&mut world).xpect_eq(vec!["default".to_string()]);
		let save = action(&mut world, RecordAction::SaveDraft, None);
		click_world(&mut world, save);
		settle(&mut world).await;
		RaisedErrors::take().xpect_empty();
		painted(&mut world)
			.xpect_contains("card second x5")
			.xpect_contains("extra second");
		unsaved(&mut world).xpect_empty();
		rows(&mut world).xpect_eq(vec![
			("default".into(), RowMark::Changed),
			("spare".into(), RowMark::Upstream),
		]);
	}

	/// A picture beside the preview draws the open design from its first
	/// drawing, never the props before a design is open.
	#[cfg(feature = "quickjs")]
	#[beet_core::test(timeout_ms = 30_000)]
	async fn a_picture_draws_the_open_design_first() {
		let default = card_file("first");
		let mut world = designer_of(&[
			(
				"main.bsx",
				r#"<main>
	<Collection name="org.beet.test.card" key="any" fields="Card.bsx"/>
	<Designer document="Card.bsx" presets="cards" collection="org.beet.test.card">
		<ScriptPicture src="scripts/card.js" call="Card.svg" alt="A card"/>
	</Designer>
</main>"#,
			),
			("Card.bsx", CARD),
			("cards/default.json", &default),
			(
				"scripts/card.js",
				r#"const Card = { svg: ({ props }) => `<svg xmlns="http://www.w3.org/2000/svg" data-title="${props.title.toUpperCase()}"/>` };"#,
			),
		])
		.await;
		RaisedErrors::take().xpect_empty();
		world
			.query_once::<&TemplateError>()
			.into_iter()
			.map(|err| format!("{err:?}"))
			.collect::<Vec<_>>()
			.xpect_empty();
	}

	/// Opening a row draws it, and saving the draft as new under the name
	/// given lists the user's own design.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn opens_and_saves_as_new() {
		let mut world = designer().await;
		let open = action(&mut world, RecordAction::Open, Some("spare"));
		click_world(&mut world, open);
		settle(&mut world).await;
		painted(&mut world).xpect_contains("card spare x5");
		let name = world
			.query_once::<(Entity, &RecordNameField)>()
			.into_iter()
			.next()
			.unwrap()
			.0;
		*world.get_mut::<Value>(name).unwrap() = Value::str("mine");
		let save_as = action(&mut world, RecordAction::SaveAs, None);
		click_world(&mut world, save_as);
		settle(&mut world).await;
		RaisedErrors::take().xpect_empty();
		rows(&mut world).xpect_eq(vec![
			("default".into(), RowMark::Upstream),
			("spare".into(), RowMark::Upstream),
			("mine".into(), RowMark::Created),
		]);
		painted(&mut world).xpect_contains("Open mine, created");
	}

	/// A schema shared from a document of its own shapes the design: the
	/// document drawing it declares it as its root, the package's files and
	/// the user's records name it, and the form edits by it.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn a_shared_schema_shapes_the_design() {
		let mut world = designer_of(&[
			(
				"main.bsx",
				r#"<main>
	<Collection name="org.beet.test.badge" key="any" fields="Shape.bsx"/>
	<Designer document="Badge.bsx" fields="Shape.bsx" presets="badges" collection="org.beet.test.badge"/>
</main>"#,
			),
			("Shape.bsx", r#"<StringField name="label" default="new"/>"#),
			(
				"Badge.bsx",
				r#"<DocumentField document="./Shape.bsx"/>
<p>badge {$prop:label}</p>"#,
			),
			(
				"badges/default.json",
				r#"{"schema":{"Ref":{"Document":"Shape.bsx"}},"value":{"label":"hi"}}"#,
			),
		])
		.await;
		painted(&mut world).xpect_contains("badge hi");
		rows(&mut world).xpect_eq(vec![("default".into(), RowMark::Upstream)]);
		let label = control(&mut world, "label");
		*world.get_mut::<Value>(label).unwrap() = Value::str("yo");
		settle(&mut world).await;
		painted(&mut world).xpect_contains("badge yo");
	}

	/// A design that is a scalar is drawn, edited and saved as an object's
	/// is, its save a patch of the user's over the package's file.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn a_scalar_design() {
		let mut world = designer_of(&[
			(
				"main.bsx",
				r#"<main><Designer document="Label.bsx" presets="labels"/></main>"#,
			),
			(
				"Label.bsx",
				r#"<StringField default="new"/>
<span>label {$prop}</span>"#,
			),
			(
				"labels/default.json",
				r#"{"schema":{"Ref":{"Document":"Label.bsx"}},"value":"beta"}"#,
			),
		])
		.await;
		painted(&mut world).xpect_contains("label beta");
		let root = control(&mut world, "");
		*world.get_mut::<Value>(root).unwrap() = Value::str("gamma");
		settle(&mut world).await;
		painted(&mut world).xpect_contains("label gamma");
		unsaved(&mut world).xpect_eq(vec!["default".to_string()]);
		let save = action(&mut world, RecordAction::SaveDraft, None);
		click_world(&mut world, save);
		settle(&mut world).await;
		RaisedErrors::take().xpect_empty();
		rows(&mut world).xpect_eq(vec![("default".into(), RowMark::Changed)]);
		painted(&mut world).xpect_contains("label gamma");
	}

	/// A design that is a list is drawn a row per item and edited item by
	/// item, its save a patch of the user's over the package's file.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn a_list_design() {
		let mut world = designer_of(&[
			(
				"main.bsx",
				r#"<main><Designer document="Tags.bsx" presets="tags"/></main>"#,
			),
			(
				"Tags.bsx",
				r#"<ListField><StringField/></ListField>
<ul bx:for="$prop"><li>tag {$prop}</li></ul>"#,
			),
			(
				"tags/default.json",
				r#"{"schema":{"Ref":{"Document":"Tags.bsx"}},"value":["rust","bevy"]}"#,
			),
		])
		.await;
		painted(&mut world)
			.xpect_contains("tag rust")
			.xpect_contains("tag bevy");
		let first = control(&mut world, "[0]");
		*world.get_mut::<Value>(first).unwrap() = Value::str("wasm");
		settle(&mut world).await;
		painted(&mut world)
			.xpect_contains("tag wasm")
			.xpect_contains("tag bevy");
		let save = action(&mut world, RecordAction::SaveDraft, None);
		click_world(&mut world, save);
		settle(&mut world).await;
		RaisedErrors::take().xpect_empty();
		rows(&mut world).xpect_eq(vec![("default".into(), RowMark::Changed)]);
	}
}
