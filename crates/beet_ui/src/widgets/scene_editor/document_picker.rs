//! [`DocumentPicker`]: every document of the package, one to open per row,
//! and a new one written into the package.
use super::style::*;
use crate::prelude::Button;
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_scene::prelude::*;

/// Every document of the package linked above the editor, the entry, every
/// route's page and every reusable document, its own documents among them,
/// one focusable row each in path order: activating one opens its scene,
/// which is how the editor opens a scene nothing on screen uses, and how it
/// edits itself. Every scene opens the same whatever format it was compiled
/// from.
///
/// Below the rows, a new document: a path typed into the field and written
/// into the package store as an authored document, a page under a routes
/// directory serving at once, since the package compiles again and links,
/// and nothing compiled is ever edited for it.
#[template]
pub fn DocumentPicker() -> impl Bundle {
	rsx! {
		<div {Classes::new([DOCUMENT_PICKER])}>
			<div {DocumentPickerRows::default()}/>
			<div {(Document::new(value!({ "path": "" })), Classes::new([DOCUMENT_PICKER_NEW]))}>
				<TextField
					field={FieldRef::new("path")}
					placeholder={"routes/new-page.md".to_string()}
				/>
				<Button action=true variant={ButtonVariant::Tonal} {NewDocument}>"Create"</Button>
			</div>
		</div>
	}
}

/// Holds a [`DocumentPicker`]'s rows, remembering the documents they show.
#[derive(Debug, Default, Component)]
pub(super) struct DocumentPickerRows {
	shown: Vec<FwdPath>,
}

/// One [`DocumentPicker`] row, the document it opens.
#[derive(Debug, Clone, PartialEq, Eq, Component)]
#[component(on_add = hook_ext::observe(open_on_activate))]
pub struct DocumentPickerRow(pub FwdPath);

/// The create button of a [`DocumentPicker`], writing the document its field
/// names.
#[derive(Debug, Default, Clone, Copy, Component)]
#[component(on_add = hook_ext::observe(create_on_activate))]
pub struct NewDocument;

/// System: rebuild each picker's rows as its package's documents change.
pub(super) fn rebuild_document_pickers(
	mut pickers: Query<(Entity, &mut DocumentPickerRows, Option<&Children>)>,
	linked: LinkedPackageQuery,
	mut commands: Commands,
) {
	for (entity, mut rows, children) in pickers.iter_mut() {
		let documents = linked
			.get(entity)
			.map(|linked| {
				linked
					.package()
					.scenes()
					.0
					.keys()
					.cloned()
					.collect::<Vec<_>>()
			})
			.unwrap_or_default();
		if rows.shown == documents {
			continue;
		}
		for child in children.into_iter().flat_map(|children| children.iter()) {
			commands.entity(child).despawn();
		}
		for document in &documents {
			let label = document.to_string();
			commands.spawn(ChildOf(entity)).insert_template(rsx! {
				<div
					{(DocumentPickerRow(document.clone()), Focusable, Classes::new([DOCUMENT_PICKER_ROW]))}
					tabindex="0"
				>{label}</div>
			});
		}
		rows.shown = documents;
	}
}

/// Observer: an activated row opens its document's scene in its editor.
fn open_on_activate(
	ev: On<PointerUp>,
	rows: Query<&DocumentPickerRow>,
	editors: AncestorQuery<Entity, With<SceneEditorRoot>>,
	mut commands: Commands,
) {
	let target = ev.event_target();
	let (Ok(row), Ok(editor)) = (rows.get(target), editors.get(target)) else {
		return;
	};
	commands
		.entity(editor)
		.insert(SceneTarget::document(row.0.clone()));
}

/// Observer: the create button writes an authored document at the path its
/// field holds into the package store, titled by its name: markdown, its
/// title in its frontmatter so a listing names it, or BSX for a `.bsx` path,
/// and signals the store change itself, as any writer in
/// the process does where its store has no watch of its own (a browser's).
/// The change compiles and links the package again, so a page under a
/// routes directory serves as the next request's.
fn create_on_activate(
	ev: On<PointerUp>,
	buttons: Query<(), With<NewDocument>>,
	mut docs: DocumentQuery,
	stores: AncestorQuery<&BlobStore>,
	mut commands: Commands,
) -> Result {
	let target = ev.event_target();
	if !buttons.contains(target) {
		return Ok(());
	}
	let path = docs.with_field(target, &FieldRef::new("path"), |value| {
		value.as_str().map(str::to_string)
	})??;
	let path = FwdPath::new(path.trim())?;
	let store = stores.get(target)?.clone();
	let title = path.file_stem().unwrap_or_default().to_string();
	let text = match path.extension() {
		Some("bsx") => format!("<main><h1>{title}</h1></main>"),
		_ => format!("+++\ntitle = {title:?}\n+++\n\n# {title}\n"),
	};
	commands.queue_async_local(async move |world: AsyncWorld| -> Result {
		if store.exists(&path).await? {
			bevybail!("`{path}` exists already");
		}
		store.insert(&path, text).await?;
		world
			.with(move |world: &mut World| {
				world.trigger(BlobEvent::new(
					store,
					path,
					BlobEventKind::Created,
				));
			})
			.await;
		Ok(())
	});
	Ok(())
}

#[cfg(test)]
mod test {
	use super::*;
	use crate::widgets::scene_editor::test_ext;

	/// The picker lists every document of the package, the entry holding the
	/// editor among them, and activating one opens its scene.
	#[beet_core::test]
	async fn lists_and_opens_every_document() {
		let (mut world, _) = test_ext::editor().await;
		let rows = world
			.query::<&DocumentPickerRow>()
			.iter(&world)
			.map(|row| row.0.to_string())
			.collect::<Vec<_>>();
		rows.xpect_eq(vec!["main.bsx".to_string(), "page.bsx".to_string()]);
		let main = world
			.query::<(Entity, &DocumentPickerRow)>()
			.iter(&world)
			.find(|(_, row)| row.0.to_string() == "main.bsx")
			.map(|(entity, _)| entity)
			.unwrap();
		test_ext::click_world(&mut world, main);
		test_ext::settle(&mut world).await;
		let editor = test_ext::editor_root(&mut world);
		world
			.get::<SceneTarget>(editor)
			.unwrap()
			.document
			.to_string()
			.xpect_eq("main.bsx");
	}

	/// Creating a document writes it, authored, into the package store.
	#[beet_core::test]
	async fn creates_an_authored_document() {
		let (mut world, _) = test_ext::editor().await;
		let create = world
			.query_filtered::<Entity, With<NewDocument>>()
			.single(&world)
			.unwrap();
		let form = world.get::<ChildOf>(create).unwrap().parent();
		world.get_mut::<Document>(form).unwrap().0 =
			value!({ "path": "routes/notes.md" });
		test_ext::click_world(&mut world, create);
		test_ext::settle(&mut world).await;
		let store = world
			.query_filtered::<&BlobStore, With<LinkedPackage>>()
			.single(&world)
			.unwrap()
			.clone();
		store
			.get(&fwd_path!("routes/notes.md"))
			.await
			.unwrap()
			.xmap(|bytes| String::from_utf8(bytes.to_vec()).unwrap())
			.xpect_eq("+++\ntitle = \"notes\"\n+++\n\n# notes\n");
	}
}
