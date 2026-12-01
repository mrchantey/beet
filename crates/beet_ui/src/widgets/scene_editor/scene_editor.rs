//! [`SceneEditor`]: the application editing one scene, outside what it edits,
//! and how it is opened on a target.
use super::style::*;
use crate::prelude::*;
use beet_core::prelude::*;
use beet_scene::prelude::*;

/// The scene editor: a full screen application made of documents and no part
/// of what it edits. The list of the package's documents ([`DocumentPicker`])
/// beside the open scene's tree ([`SceneTree`]), the preview, and the
/// inspector of the selected entity ([`EntityInspector`]).
///
/// It is opened on a target, a scene with an entity selected in it
/// ([`SceneTarget`] on its root, [`OpenSceneEditor`]), from three places: an
/// [`EditButton`] an author puts anywhere, a point and edit gesture on
/// anything rendered (an `EditButton` naming no document arms it), and the
/// picker, which lists the editor's own documents too. The open scene is a
/// [`SceneDocument`] as it stands before anything ran, every edit applied to
/// each live use of it.
///
/// The preview is the running tree itself ([`ScenePreview`]), shown in the
/// pane where it stands through a [`Portal`], so what it resolves by ancestry
/// still resolves, and held [`Inert`] while open, input on it selecting what
/// was pointed at. A scene with no live use is previewed by a fresh use built
/// under the running tree's root.
///
/// ```bsx
/// <Route path="edit" {FixedPage}><SceneEditor/></Route>
/// ```
#[template]
pub fn SceneEditor() -> impl Bundle {
	rsx! {
		<div {(SceneEditorRoot, Classes::new([SCENE_EDITOR]))}>
			<div {Classes::new([SCENE_EDITOR_PICKER])}>
				<DocumentPicker/>
			</div>
			<div {Classes::new([SCENE_EDITOR_TREE])}>
				<SceneTree/>
			</div>
			<div {Classes::new([SCENE_EDITOR_PREVIEW])}>
				<ScenePreview/>
			</div>
			<div {Classes::new([SCENE_EDITOR_INSPECTOR])}>
				<EntityInspector/>
			</div>
		</div>
	}
}

/// Marks a [`SceneEditor`]'s root: where its [`SceneTarget`] lands and the
/// [`DocRef`] its widgets address the open scene through.
#[derive(Debug, Default, Clone, Copy, Component)]
pub struct SceneEditorRoot;

/// The entity a scene editor has selected, by file key, on the open scene's
/// host: per document, so two editors over one scene agree and neither
/// reaches another.
///
/// Written by the [`SceneTree`]'s rows and by input on the preview, read by
/// the [`EntityInspector`], and `None` until something is selected or when the
/// selected entity was removed from the document.
#[derive(Debug, Default, Clone, PartialEq, Eq, Component)]
pub struct SceneSelection(pub Option<EntityKey>);

/// Opens every [`SceneEditor`] on `0`, ie from an [`EditButton`]: its target
/// lands on each editor's root, and a router showing the editor on a route of
/// its own navigates there.
#[derive(Debug, Clone, Event)]
pub struct OpenSceneEditor(pub SceneTarget);

/// Marks a use a [`SceneEditor`] previews: content being edited, so an
/// editor within it is never opened.
#[derive(Debug, Default, Clone, Copy, Component)]
pub struct Previewed;

/// On a [`SceneEditor`]'s root: the open scene's host, and the use it
/// previews, held [`Inert`] while it does.
#[derive(Debug, Component)]
pub struct ScenePreviewOf {
	/// The entity holding the open [`SceneDocument`].
	pub host: Entity,
	/// The use site previewed.
	pub site: Entity,
	/// Whether the editor built the use, for a scene with none live, so
	/// despawns it when the target moves on.
	pub fresh: bool,
	/// Whether the editor made the use [`Inert`], so takes it off again.
	pub held: bool,
}

/// Observer: open every editor on the target, but one inside a use an
/// editor previews, which is content being edited and never an editor.
pub(super) fn open_scene_editors(
	ev: On<OpenSceneEditor>,
	editors: Query<Entity, With<SceneEditorRoot>>,
	previewed: AncestorQuery<(), With<Previewed>>,
	mut commands: Commands,
) {
	for editor in editors
		.iter()
		.filter(|editor| previewed.get(*editor).is_err())
	{
		commands.entity(editor).insert(ev.event().0.clone());
	}
}

/// System: open each editor whose target moved on its new scene: the scene
/// document on a host of its own, the selection the target names, and the
/// preview of a live use, or of a fresh one under the running tree's root
/// where none is live. A scene whose set has not loaded loads first and
/// opens once it has.
pub(super) fn open_scene_targets(world: &mut World) -> Result {
	let targets = world
		.query_filtered::<(Entity, &SceneTarget), (With<SceneEditorRoot>, Changed<SceneTarget>)>()
		.iter(world)
		.map(|(editor, target)| (editor, target.clone()))
		.collect::<Vec<_>>();
	// an editor inside a previewed use is content being edited
	let targets = world.with_state::<AncestorQuery<(), With<Previewed>>, _>(
		|previewed| {
			targets
				.into_iter()
				.filter(|(editor, _)| previewed.get(*editor).is_err())
				.collect::<Vec<_>>()
		},
	);
	for (editor, target) in targets {
		let linked = world.with_state::<LinkedPackageQuery, _>(|packages| {
			packages.get(editor)
		})?;
		let document = DocPath::from(target.document.clone());
		let Some(prefab) = linked.held(world, &document)? else {
			// open once its set has loaded
			world.run_async_local(async move |world: AsyncWorld| -> Result {
				linked.prefab(&world, &document).await?;
				world
					.with(move |world: &mut World| {
						if let Some(mut target) =
							world.get_mut::<SceneTarget>(editor)
						{
							target.set_changed();
						}
					})
					.await;
				Ok(())
			});
			continue;
		};
		close_preview(world, editor);
		let host = world.spawn((ChildOf(editor), Derived)).id();
		SceneDocument::open(world, host, &prefab)?;
		world
			.entity_mut(host)
			.insert(SceneSelection(target.entity.clone()));
		world.entity_mut(editor).insert(DocRef(host));
		let (site, fresh) = match live_use(world, editor, prefab.path()) {
			Some(site) => (site, false),
			None => {
				let root = world
					.with_state::<AncestorQuery<Entity, With<LinkedPackage>>, _>(
						|roots| roots.get(editor).ok(),
					)
					.ok_or_else(|| {
						bevyhow!("the editor sits in no running tree")
					})?;
				let site = world
					.spawn((
						ChildOf(root),
						Instance::new(document),
						Inert,
						Derived,
					))
					.id();
				(site, true)
			}
		};
		let held = !world.entity(site).contains::<Inert>();
		if held {
			world.entity_mut(site).insert(Inert);
		}
		world.entity_mut(site).insert(Previewed);
		world.entity_mut(editor).insert(ScenePreviewOf {
			host,
			site,
			fresh,
			held,
		});
	}
	Ok(())
}

/// A live use of `path` apart from the editor: neither one built within it
/// nor one holding it, which a preview would show inside itself.
fn live_use(
	world: &mut World,
	editor: Entity,
	path: &FwdPath,
) -> Option<Entity> {
	world.with_state::<(Query<(Entity, &Activation)>, Query<&ChildOf>), _>(
		|(activations, parents)| {
			activations
				.iter()
				.filter(|(_, activation)| &activation.path == path)
				.map(|(site, _)| site)
				.find(|site| {
					!parents
						.iter_ancestors_inclusive(*site)
						.any(|ancestor| ancestor == editor)
						&& !parents
							.iter_ancestors_inclusive(editor)
							.any(|ancestor| ancestor == *site)
				})
		},
	)
}

/// Close the editor's preview and its scene document: the use it held inert
/// behaves again, and a use it built for the preview is despawned.
fn close_preview(world: &mut World, editor: Entity) {
	let Some(preview) = world.entity_mut(editor).take::<ScenePreviewOf>()
	else {
		return;
	};
	if let Ok(host) = world.get_entity_mut(preview.host) {
		host.despawn();
	}
	match preview.fresh {
		true => {
			if let Ok(site) = world.get_entity_mut(preview.site) {
				site.despawn();
			}
		}
		false => {
			if let Ok(mut site) = world.get_entity_mut(preview.site) {
				site.remove::<Previewed>();
				if preview.held {
					site.remove::<Inert>();
				}
			}
		}
	}
}

/// Observer: input on a previewed use selects what it activated, the scene
/// that built it opening where that is another, so pointing at a slot child
/// opens its page and at a row its list's `<template>` entity.
pub(super) fn select_in_preview(
	ev: On<PointerUp>,
	world: &World,
	editors: Query<(Entity, &ScenePreviewOf, &SceneTarget)>,
	parents: Query<&ChildOf>,
	mut commands: Commands,
) {
	// once per press, at what it reached, not at every ancestor it bubbles to
	let pointed = ev.original_event_target();
	if ev.event_target() != pointed {
		return;
	}
	for (editor, preview, current) in editors.iter() {
		let previewed = parents
			.iter_ancestors_inclusive(pointed)
			.any(|ancestor| ancestor == preview.site);
		if !previewed {
			continue;
		}
		match SceneTarget::of(world, pointed) {
			Ok(target) if target.document == current.document => {
				commands
					.entity(preview.host)
					.insert(SceneSelection(target.entity));
			}
			Ok(target) => {
				commands.entity(editor).insert(target);
			}
			Err(err) => debug!("{err}"),
		}
	}
}

/// System: a selection whose entity the document no longer holds (removed by
/// an edit from outside the editor) clears, so the inspector never binds a
/// form to an entity that is not there.
pub(super) fn clear_stale_selections(
	mut hosts: Populated<(&Document, &mut SceneSelection), Changed<Document>>,
) {
	for (document, mut selection) in hosts.iter_mut() {
		let stale = selection.0.as_ref().is_some_and(|key| {
			!SceneEntities::of(&document.0)
				.is_ok_and(|entities| entities.contains(key))
		});
		if stale {
			selection.0 = None;
		}
	}
}

/// The scene an editor widget edits: the host its editor's [`DocRef`] names.
///
/// Shared by the tree, the inspector and the preview, which are all editor
/// ui under one [`SceneEditorRoot`] and address the scene through it rather
/// than through their own bindings' ancestor walk, so a document nearer than
/// the scene (a form's draft, say) never captures them. The selection is
/// queried beside it, since a widget that writes it holds it mutably.
#[derive(SystemParam)]
pub(super) struct SceneQuery<'w, 's> {
	editors: AncestorQuery<'w, 's, &'static DocRef, With<SceneEditorRoot>>,
}

impl SceneQuery<'_, '_> {
	/// The scene host `widget` belongs to, if its editor has a scene open.
	pub(super) fn host(&self, widget: Entity) -> Option<Entity> {
		self.editors
			.get(widget)
			.ok()
			.map(|doc_ref| doc_ref.document())
	}
}

/// The preview pane: the use the editor previews, rendered where it stands
/// through a [`Portal`], nothing moved.
#[template]
pub fn ScenePreview() -> impl Bundle {
	rsx! { <div {(ScenePreviewPane, Classes::new([SCENE_PREVIEW]))}/> }
}

/// Marks a [`ScenePreview`]'s pane, whose child portals the previewed use.
#[derive(Debug, Default, Clone, Copy, Component)]
pub struct ScenePreviewPane;

/// System: point each preview pane at the use its editor previews.
pub(super) fn portal_previews(
	panes: Query<(Entity, Option<&Children>), With<ScenePreviewPane>>,
	editors: AncestorQuery<&ScenePreviewOf, With<SceneEditorRoot>>,
	portals: Query<&Portal>,
	activations: Query<&Activation>,
	mut commands: Commands,
) {
	for (pane, children) in panes.iter() {
		let wanted = editors
			.get(pane)
			.ok()
			.and_then(|preview| activations.get(preview.site).ok())
			.map(|activation| activation.root);
		let current = children
			.into_iter()
			.flat_map(|children| children.iter())
			.find_map(|child| {
				portals
					.get(child)
					.ok()
					.map(|portal| (child, portal.target()))
			});
		match (current, wanted) {
			(Some((_, target)), Some(wanted)) if target == wanted => {}
			(current, wanted) => {
				if let Some((portal, _)) = current {
					commands.entity(portal).despawn();
				}
				if let Some(wanted) = wanted {
					commands.spawn((
						ChildOf(pane),
						Portal::new(wanted),
						Derived,
					));
				}
			}
		}
	}
}

#[cfg(test)]
mod test {
	use super::*;
	use crate::widgets::scene_editor::test_ext;

	/// The use of the page the editor previews.
	fn preview(world: &mut World) -> ScenePreviewOf {
		let editor = test_ext::editor_root(world);
		let preview = world.get::<ScenePreviewOf>(editor).unwrap();
		ScenePreviewOf {
			host: preview.host,
			site: preview.site,
			fresh: preview.fresh,
			held: preview.held,
		}
	}

	/// The editor previews the live use where it stands, held inert while
	/// open, its pane a portal to what the use built, and moving on lets it
	/// behave again.
	#[beet_core::test]
	async fn previews_the_live_use_inert() {
		let (mut world, _) = test_ext::editor().await;
		let preview = preview(&mut world);
		preview.fresh.xpect_false();
		world.entity(preview.site).contains::<Inert>().xpect_true();
		let built = world.get::<Activation>(preview.site).unwrap().root;
		world
			.query_once::<&Portal>()
			.into_iter()
			.any(|portal| portal.target() == built)
			.xpect_true();
		test_ext::open(&mut world, "main.bsx").await;
		world.entity(preview.site).contains::<Inert>().xpect_false();
	}

	/// A scene with no live use apart from the editor, the entry holding it,
	/// is previewed by a fresh use under the running tree's root, inert, and
	/// despawned when the editor moves on.
	#[beet_core::test]
	async fn previews_a_fresh_use_of_an_unused_scene() {
		let (mut world, _) = test_ext::editor().await;
		test_ext::open(&mut world, "main.bsx").await;
		let preview = preview(&mut world);
		preview.fresh.xpect_true();
		world.entity(preview.site).contains::<Inert>().xpect_true();
		world.get::<Activation>(preview.site).is_some().xpect_true();
		test_ext::open(&mut world, test_ext::PAGE_PATH.as_str()).await;
		world.get_entity(preview.site).is_err().xpect_true();
	}

	/// Pointing at the preview selects what was pointed at.
	#[beet_core::test]
	async fn input_on_the_preview_selects() {
		let (mut world, host) = test_ext::editor().await;
		let heading = test_ext::key(&world, host, " h1");
		let live = test_ext::live(&mut world, &heading);
		test_ext::click_world(&mut world, live);
		world
			.get::<SceneSelection>(host)
			.unwrap()
			.xpect_eq(SceneSelection(Some(heading)));
	}

	/// An edit button opens the editor on the document it names, and one
	/// naming none arms point and edit, the next thing pointed at opening the
	/// scene that built it with it selected.
	#[beet_core::test]
	async fn edit_buttons_open_the_editor() {
		let (mut world, _) = test_ext::editor_over(
			r#"<div><Instance document="./page"/><SceneEditor/><EditButton document="main.bsx">edit</EditButton><EditButton>point</EditButton></div>"#,
		)
		.await;
		let editor = test_ext::editor_root(&mut world);
		let button =
			|world: &mut World, document: Option<&'static str>| {
				world
				.run_system_once(
					move |actions: Query<(Entity, &EditAction)>,
					      previewed: AncestorQuery<(), With<Previewed>>| {
						actions
							.iter()
							.filter(|(entity, _)| previewed.get(*entity).is_err())
							.find(|(_, action)| {
								action.0.as_ref().map(|path| path.to_string()).as_deref()
									== document
							})
							.map(|(entity, _)| entity)
							.unwrap()
					},
				)
				.unwrap()
			};
		let edit = button(&mut world, Some("main.bsx"));
		test_ext::click_world(&mut world, edit);
		test_ext::settle(&mut world).await;
		world
			.get::<SceneTarget>(editor)
			.unwrap()
			.document
			.as_str()
			.xpect_eq("main.bsx");
		let point = button(&mut world, None);
		test_ext::click_world(&mut world, point);
		let page = test_ext::live(&mut world, &EntityKey::ROOT);
		test_ext::click_world(&mut world, page);
		test_ext::settle(&mut world).await;
		let target = world.get::<SceneTarget>(editor).unwrap().clone();
		target.document.xpect_eq(test_ext::PAGE_PATH);
		target.entity.xpect_eq(Some(EntityKey::ROOT));
	}
}
