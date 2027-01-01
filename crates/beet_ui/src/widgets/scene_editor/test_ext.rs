//! Harness for the scene editor tests: a page compiled into its package, the
//! entry using it beside an editor opened on it, every widget settled.
//!
//! Layered on the widget harnesses ([`test_ext`](crate::widgets::test_ext),
//! [`schema_ui::test_ext`](crate::widgets::schema_ui::test_ext)), which it
//! re-exports, so a scene editor test names one harness.
pub(super) use crate::widgets::schema_ui::test_ext::*;

use super::InspectorAction;
use super::SceneTreeRow;
use crate::prelude::*;
use crate::widgets::schema_ui::collection_edit::CollectionButton;
use crate::widgets::schema_ui::collection_edit::CollectionEdit;
use crate::widgets::schema_ui::collection_edit::NewEntryKey;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_scene::prelude::*;

/// The page every test edits: an element tree with an attribute and a text
/// node.
pub(super) const PAGE: &str =
	"<main><h1>Garden</h1><p class=\"note\"></p></main>";
/// The page's document.
pub(super) const PAGE_PATH: FwdPath = fwd_path!("page.bsx");
/// The entry every test builds: the page beside an editor.
pub(super) const MAIN: &str =
	r#"<div><Instance document="./page"/><SceneEditor/></div>"#;

/// A world with the widget set, the charcell renderer, the material rules
/// and the package machinery, its stores reporting their writes, so a test
/// renders the editor as the terminal paints it over a compiled package.
pub(crate) fn editor_world() -> World {
	(
		CorePlugin,
		TemplatePlugin,
		RecordPlugin,
		BsxDefaultsPlugin,
		FormPlugin,
		CharcellPlugin,
		StorePlugin,
		SceneStorePlugin,
		crate::style::material::MaterialStylePlugin::default(),
	)
		.into_world()
}

/// Stands in for the editor's route, which a router serves: the target an
/// [`OpenSceneEditor`] asks for lands on the editor, as navigating to the
/// route's url lands it.
fn open_as_its_route(
	ev: On<OpenSceneEditor>,
	editors: Query<Entity, With<SceneEditorRoot>>,
	previewed: AncestorQuery<(), With<Previewed>>,
	mut commands: Commands,
) {
	for editor in editors.iter().filter(|editor| !previewed.contains(*editor)) {
		commands.entity(editor).insert(ev.event().0.clone());
	}
}

/// [`PAGE`] compiled with an entry using it beside a [`SceneEditor`], the
/// editor opened on the page and every widget settled: `(world, host)`, the
/// host the open scene document's.
pub(super) async fn editor() -> (World, Entity) { editor_over(MAIN).await }

/// [`editor`] with `main` the entry.
pub(super) async fn editor_over(main: &str) -> (World, Entity) {
	editor_in(editor_world(), main).await
}

/// The entry `main` beside [`PAGE`] compiled and built in `world`, which
/// holds the plugins its surface paints with and [`SceneStorePlugin`]'s, the
/// editor opened on the page: `(world, host)`.
pub(crate) async fn editor_in(world: World, main: &str) -> (World, Entity) {
	editor_of(world, &[(PAGE_PATH.as_str(), PAGE), ("main.bsx", main)]).await
}

/// [`editor`] over the documents `files`, `page.bsx` and the entry
/// `main.bsx` among them.
pub(super) async fn editor_over_files(
	files: &[(&str, &str)],
) -> (World, Entity) {
	editor_of(editor_world(), files).await
}

/// The entry `main.bsx` of `files` compiled and built in `world`, the editor
/// opened on the page: `(world, host)`.
pub(super) async fn editor_of(
	world: World,
	files: &[(&str, &str)],
) -> (World, Entity) {
	let mut world = world;
	world.add_observer(open_as_its_route);
	let (world, _) = entry_of(world, files).await;
	opened(world).await
}

/// [`editor`] compiled in its world as a launch over a source directory is
/// ([`SourceCompile`]), so a write to a source compiles the package again:
/// `(world, host, source)`.
pub(super) async fn editor_compiling() -> (World, Entity, BlobStore) {
	editor_compiling_in(editor_world(), PAGE).await
}

/// [`editor_compiling`] in `world`, `page` the page.
pub(super) async fn editor_compiling_in(
	mut world: World,
	page: &str,
) -> (World, Entity, BlobStore) {
	let memory = InMemoryBlobStore::new();
	let source = BlobStore::new(memory.clone());
	write_files(&source, &[(PAGE_PATH.as_str(), page), ("main.bsx", MAIN)])
		.await;
	world.add_observer(open_as_its_route);
	let compile = SourceCompile::new(
		PackageCompiler::new(
			DocParsers::of(&world).clone(),
			PackageLoader::local_pds(&source),
		),
		source.clone(),
		fwd_path!("main.bsx"),
		BlobCache::new(BlobStore::temp()),
	);
	let root = world.spawn((source.clone(), compile.clone())).id();
	world
		.run_async_local_then(async move |world| {
			compile.link().await?.build_entry(&world, root).await
		})
		.await
		.unwrap();
	// the store emits each write from here on, as a watched directory does
	world.spawn(memory);
	settle(&mut world).await;
	let (world, host) = opened(world).await;
	(world, host, source)
}

/// The editor of `world` opened on the page and settled: `(world, host)`.
async fn opened(mut world: World) -> (World, Entity) {
	let editor = editor_root(&mut world);
	world
		.entity_mut(editor)
		.insert(SceneTarget::document(PAGE_PATH));
	settle(&mut world).await;
	let host = world.get::<RecordRef>(editor).unwrap().record();
	(world, host)
}

/// The entry `main.bsx` of `files` compiled and built onto a root in
/// `world`, then settled: `(world, root)`.
pub(crate) async fn entry_of(
	world: World,
	files: &[(&str, &str)],
) -> (World, Entity) {
	entry_on(world, files, |store| store).await
}

/// [`entry_of`] onto a root keeping the user's records in memory, the
/// runtime's own package, so a test creates, saves and lists them.
pub(crate) async fn user_entry_of(
	world: World,
	files: &[(&str, &str)],
) -> (World, Entity) {
	entry_on(world, files, |store| {
		(
			PackageStore::root(store),
			UserTableStore,
			InMemoryTableStore::default(),
		)
	})
	.await
}

/// The entry `main.bsx` of `files` compiled and built onto the root `root`
/// spawns over their store, then settled.
async fn entry_on<B: Bundle>(
	mut world: World,
	files: &[(&str, &str)],
	root: impl FnOnce(BlobStore) -> B,
) -> (World, Entity) {
	let store = BlobStore::temp();
	write_files(&store, files).await;
	let root = world.spawn(root(store.clone())).id();
	world
		.run_async_local_then(async move |world| {
			LinkedPackage::compile(
				&world,
				&store,
				&fwd_path!("main.bsx"),
				BlobCache::new(BlobStore::temp()),
			)
			.await?
			.build_entry(&world, root)
			.await
		})
		.await
		.unwrap();
	settle(&mut world).await;
	(world, root)
}

/// Write each `(path, text)` of `files` to `store`.
async fn write_files(store: &BlobStore, files: &[(&str, &str)]) {
	for (path, text) in files.iter().copied() {
		store
			.insert(&FwdPath::new(path).unwrap(), text.to_string())
			.await
			.unwrap();
	}
}

/// Open the editor on `document`, then settle.
pub(super) async fn open(world: &mut World, document: &str) {
	let editor = editor_root(world);
	world
		.entity_mut(editor)
		.insert(SceneTarget::document(FwdPath::new(document).unwrap()));
	settle(world).await;
}

/// Run frames and tasks until the editor settles.
pub(crate) async fn settle(world: &mut World) {
	for _ in 0..3 {
		AsyncRunner::settle_async_tasks(world).await;
		settle_world(world);
	}
}

/// The key of the page's entity `tag`, or its text node where `tag` is
/// quoted.
pub(super) fn key(world: &World, host: Entity, label: &str) -> EntityKey {
	let scene = &world.get::<Record>(host).unwrap().value;
	let entities = SceneEntities::of(scene).unwrap();
	entities
		.keys()
		.unwrap()
		.into_iter()
		.find(|key| entities.label(key).ends_with(label))
		.unwrap_or_else(|| panic!("no entity labelled {label:?}"))
}

/// The editor's root, the one within no previewed use.
pub(crate) fn editor_root(world: &mut World) -> Entity {
	world
		.run_system_once(
			|editors: Query<Entity, With<SceneEditorRoot>>,
			 previewed: AncestorQuery<(), With<Previewed>>| {
				editors
					.iter()
					.find(|editor| !previewed.contains(*editor))
					.expect("no editor")
			},
		)
		.unwrap()
}

/// Render `world`'s editor to html.
pub(super) fn render_html(world: &mut World) -> String {
	let editor = editor_root(world);
	render_world(world, editor)
}

/// Render `world`'s editor to plain charcell text, 100 columns wide.
pub(super) fn render_charcell(world: &mut World) -> String {
	let editor = editor_root(world);
	world.entity_mut(editor).insert(FlexBuffer::new(100));
	world.run_schedule(beet_core::prelude::PostParseTree);
	world
		.entity_mut(editor)
		.take::<FlexBuffer>()
		.unwrap()
		.render_plain()
}

/// The tree row standing for the entity at `key`.
pub(super) fn row(world: &mut World, key: &EntityKey) -> Entity {
	world
		.query::<(Entity, &SceneTreeRow)>()
		.iter(world)
		.find(|(_, row)| &row.key == key)
		.map(|(entity, _)| entity)
		.unwrap_or_else(|| panic!("no tree row for entity #{key}"))
}

/// Select the entity at `key` by activating its row, then settle.
pub(super) fn select(world: &mut World, key: &EntityKey) {
	let row = row(world, key);
	click_world(world, row);
	settle_world(world);
}

/// The live entity the instance of the page the entry authored built at `key`,
/// never one a fresh preview built.
pub(super) fn live(world: &mut World, key: &EntityKey) -> Entity {
	let entry = world
		.query_filtered::<Entity, (With<LinkedPackage>, With<Activation>)>()
		.single(world)
		.unwrap();
	world
		.query::<&Activation>()
		.iter(world)
		.find(|activation| {
			activation.path == PAGE_PATH && activation.author == Some(entry)
		})
		.and_then(|activation| activation.keys.world(key))
		.unwrap_or_else(|| panic!("entity #{key} of the page is not live"))
}

/// The inspector's component picker, the keyed map's add-entry select.
pub(super) fn component_picker(world: &mut World) -> Entity {
	world
		.query_filtered::<(Entity, &Element), With<NewEntryKey>>()
		.iter(world)
		.find(|(_, element)| element.tag() == "select")
		.map(|(entity, _)| entity)
		.expect("no component picker")
}

/// The remove button of the component card keyed `component`.
pub(super) fn remove_button(world: &mut World, component: &str) -> Entity {
	world
		.query::<(Entity, &CollectionButton)>()
		.iter(world)
		.find(|(_, button)| {
			matches!(&button.edit, CollectionEdit::Remove(FieldSegment::ObjectKey(key)) if key == component)
		})
		.map(|(entity, _)| entity)
		.unwrap_or_else(|| panic!("no remove button for `{component}`"))
}

/// The inspector header's button for `action`.
pub(super) fn header_button(
	world: &mut World,
	action: InspectorAction,
) -> Entity {
	world
		.query::<(Entity, &InspectorAction)>()
		.iter(world)
		.find(|(_, found)| **found == action)
		.map(|(entity, _)| entity)
		.unwrap_or_else(|| panic!("no header button for {action:?}"))
}

/// Edit the scene document from outside the editor, then settle.
pub(super) fn edit(
	world: &mut World,
	host: Entity,
	func: impl FnOnce(&mut Value),
) {
	func(&mut world.get_mut::<Record>(host).unwrap().value);
	settle_world(world);
}
