//! [`SceneEditor`]: the tool editing one scene, outside what it edits,
//! and how it is opened on a target.
use super::style::*;
use crate::prelude::*;
use beet_core::prelude::*;
use beet_scene::prelude::*;

/// The scene editor: a full screen tool made of documents and no part
/// of what it edits. The list of the package's documents ([`DocumentPicker`])
/// beside the open scene's tree ([`SceneTree`]) under its undo and redo
/// ([`SceneHistory`]), the preview, and the inspector of the selected entity
/// ([`EntityInspector`]).
///
/// It opens on a target, a scene with an entity selected in it, which is its
/// route's url: the route (`beet_router`'s `SceneEditorPage`)
/// reads the target from its request params and lands it as a
/// [`SceneTarget`] on the editor's root, none showing the picker alone.
/// Three places ask for it ([`OpenSceneEditor`]), each navigating to that
/// url: an [`EditButton`] an author puts anywhere, a point and edit gesture
/// on anything rendered (an `EditButton` naming no document arms it), and
/// the picker, which lists the editor's own documents too. The open scene is
/// a [`SceneDocument`] as it stands before anything ran, every edit applied
/// to each live instance of it.
///
/// The preview is the running tree itself ([`ScenePreview`]), shown in the
/// pane where it stands through a [`Portal`], so what it resolves by ancestry
/// still resolves, and held [`Inert`] while open, input on it selecting what
/// was pointed at. A scene with no live instance is previewed by a fresh instance built
/// under the running tree's root.
///
/// ```bsx
/// <Route path="edit" {SceneEditorPage}><SceneEditor/></Route>
/// ```
#[template]
pub fn SceneEditor() -> impl Bundle {
	rsx! {
		<div {(SceneEditorRoot, Classes::new([SCENE_EDITOR]))}>
			<div {Classes::new([SCENE_EDITOR_PICKER])}>
				<DocumentPicker/>
			</div>
			<div {Classes::new([SCENE_EDITOR_TREE])}>
				<SceneEditStatus/>
				<SceneHistory/>
				<SceneTree/>
			</div>
			<div {Classes::new([SCENE_EDITOR_WORK])}>
				<div {Classes::new([SCENE_EDITOR_PREVIEW])}>
					<ScenePreview/>
				</div>
				<div {Classes::new([SCENE_EDITOR_INSPECTOR])}>
					<EntityInspector/>
				</div>
			</div>
		</div>
	}
}

/// Marks a [`SceneEditor`]'s root: where its route lands the
/// [`SceneTarget`] it opens, and the [`RecordRef`] its widgets address the open
/// scene through. Removing the target closes the scene.
#[derive(Debug, Default, Clone, Copy, Component)]
#[component(on_add = hook_ext::observe(close_on_remove))]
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

/// Asks for the [`SceneEditor`] opened on `0`, raised by an [`EditButton`],
/// the point and edit gesture and the [`DocumentPicker`]: the router serving
/// the editor navigates to its route's url for the target, which is what
/// opens it.
#[derive(Debug, Clone, Event)]
pub struct OpenSceneEditor(pub SceneTarget);

/// The scene editor's systems: each editor opened on its target, and the
/// widgets it generates from what is open (the inspector, the picker, the
/// edit status, the preview's portal). Run in each document sync pass, as
/// the generations they are, and once more by a caller that opened an
/// editor and answers with it at once, so the page shows what it opened.
#[derive(ScheduleLabel, Debug, Clone, PartialEq, Eq, Hash)]
pub struct SceneEditorSync;

impl SceneEditorSync {
	/// Run the editor's systems now, where a runtime registers them.
	pub fn run(world: &mut World) { world.try_run_schedule(Self).ok(); }
}

/// Marks an instance a [`SceneEditor`] previews: content being edited, so an
/// editor within it is never opened.
#[derive(Debug, Default, Clone, Copy, Component)]
pub struct Previewed;

/// On a [`SceneEditor`]'s root: the open scene's host, and the instance it
/// previews, held [`Inert`] while it does.
#[derive(Debug, Clone, Copy, Component)]
pub struct ScenePreviewOf {
	/// The entity holding the open [`SceneDocument`].
	pub host: Entity,
	/// The instance previewed.
	pub site: Entity,
	/// Whether the editor built the instance, for a scene with none live, so
	/// despawns it when the target moves on.
	pub fresh: bool,
	/// Whether the editor made the instance [`Inert`], so takes it off again.
	pub held: bool,
}

/// Observer: an editor whose target is removed closes its scene, its
/// widgets bound to an empty document so each says it has none, leaving the
/// picker alone. The preview is read here, while a despawning editor still
/// holds it, so the instance it held inert behaves again whatever became of the
/// editor.
fn close_on_remove(
	ev: On<Remove<SceneTarget>>,
	previews: Query<&ScenePreviewOf>,
	mut commands: Commands,
) {
	let editor = ev.event_target();
	let preview = previews.get(editor).ok().copied();
	commands.queue(move |world: &mut World| {
		if let Some(preview) = preview {
			preview.close(world);
		}
		if world.get_entity(editor).is_ok() {
			let empty = world
				.spawn((ChildOf(editor), Derived, Record::inline(Value::Null)))
				.id();
			world
				.entity_mut(editor)
				.remove::<ScenePreviewOf>()
				.insert(RecordRef(empty));
		}
	});
}

/// System: open each editor whose target moved on its new scene
/// ([`SceneEditorRoot::open`]), but one inside an instance an editor previews,
/// which is content being edited and never an editor.
pub(super) fn open_scene_targets(world: &mut World) -> Result {
	let editors = world
		.query_filtered::<Entity, (With<SceneEditorRoot>, Changed<SceneTarget>)>(
		)
		.iter(world)
		.collect::<Vec<_>>();
	let editors = world.with_state::<AncestorQuery<(), With<Previewed>>, _>(
		|previewed| {
			editors
				.into_iter()
				.filter(|editor| !previewed.contains(*editor))
				.collect::<Vec<_>>()
		},
	);
	for editor in editors {
		SceneEditorRoot::open(world, editor)?;
	}
	Ok(())
}

impl SceneEditorRoot {
	/// Open `editor` on its [`SceneTarget`]: the scene document on a host of
	/// its own, the selection the target names, and the preview of a live
	/// instance, or of a fresh one under the running tree's root where none is
	/// live. A target naming the scene already open moves the selection
	/// alone. A scene whose set has not loaded loads first and opens once it
	/// has, so a caller wanting it open at once loads the set before
	/// ([`LinkedPackage::prefab`]).
	///
	/// ## Errors
	/// Errors when no package is linked above the editor, or the scene does
	/// not open.
	pub fn open(world: &mut World, editor: Entity) -> Result {
		let Some(target) = world.get::<SceneTarget>(editor).cloned() else {
			return Ok(());
		};
		let linked = world.with_state::<LinkedPackageQuery, _>(|packages| {
			packages.get(editor)
		})?;
		let document = DocPath::from(target.document.clone());
		let shown = linked.package().scene(&document).ok().map(|(_, cid)| cid);
		let open = world
			.get::<ScenePreviewOf>(editor)
			.map(|preview| preview.host)
			.filter(|host| {
				world.get::<SceneDocument>(*host).is_some_and(|scene| {
					scene.path() == &target.document
						&& Some(scene.cid()) == shown.as_ref()
				})
			});
		if let Some(host) = open {
			world
				.entity_mut(host)
				.insert(SceneSelection(target.entity.clone()));
			return Ok(());
		}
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
			return Ok(());
		};
		// what became of its last edit outlives a document opening again
		let previous = world
			.get::<ScenePreviewOf>(editor)
			.map(|preview| preview.host)
			.and_then(|host| world.get_entity_mut(host).ok())
			.and_then(|mut host| host.take::<SceneDocument>());
		if let Some(preview) = world.entity_mut(editor).take::<ScenePreviewOf>()
		{
			preview.close(world);
		}
		// the empty document a closed editor's widgets were bound to, where
		// the closed preview's host was not that
		if let Some(empty) = world
			.get::<RecordRef>(editor)
			.map(RecordRef::record)
			.and_then(|host| world.get_entity_mut(host).ok())
			.filter(|host| !host.contains::<SceneDocument>())
		{
			empty.despawn();
		}
		debug!(
			"the scene editor opens `{}` at {}",
			prefab.path(),
			prefab.cid()
		);
		let host = world.spawn((ChildOf(editor), Derived)).id();
		match previous {
			Some(previous) => {
				SceneDocument::reopen(world, host, &prefab, previous)?
			}
			None => SceneDocument::open(world, host, &prefab)?,
		}
		// a reload replacing this editor left its refusal held off every entity,
		// where the editor built in its place says what was not kept
		SceneDocument::adopt_refusal(world, host);
		world
			.entity_mut(host)
			.insert(SceneSelection(target.entity.clone()));
		world.entity_mut(editor).insert(RecordRef(host));
		let (site, fresh) = match live_instance(world, editor, &prefab) {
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
		Ok(())
	}
}

/// A live instance of the document `prefab` holds apart from the editor: neither
/// one built within it nor one holding it, ie the layout its route is shown in,
/// which a preview would show inside itself.
fn live_instance(
	world: &mut World,
	editor: Entity,
	prefab: &InstancePrefab,
) -> Option<Entity> {
	world.with_state::<(Query<(Entity, &Activation)>, RenderTreeQuery), _>(
		|(activations, tree)| {
			activations
				.iter()
				.filter(|(_, activation)| {
					activation.is_of(prefab.package(), prefab.path())
				})
				.map(|(site, _)| site)
				.find(|site| {
					!tree.is_within(*site, editor)
						&& !tree.is_within(editor, *site)
				})
		},
	)
}

impl ScenePreviewOf {
	/// Close the preview and its scene document: the instance it held inert
	/// behaves again, and an instance built for the preview is despawned.
	fn close(self, world: &mut World) {
		if let Ok(host) = world.get_entity_mut(self.host) {
			host.despawn();
		}
		let Ok(mut site) = world.get_entity_mut(self.site) else {
			return;
		};
		match self.fresh {
			true => site.despawn(),
			false => {
				site.remove::<Previewed>();
				if self.held {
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
	editors: Query<(&ScenePreviewOf, &SceneTarget)>,
	parents: Query<&ChildOf>,
	mut commands: Commands,
) {
	// once per press, at what it reached, not at every ancestor it bubbles to
	let pointed = ev.original_event_target();
	if ev.event_target() != pointed {
		return;
	}
	for (preview, current) in editors.iter() {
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
				commands.trigger(OpenSceneEditor(target));
			}
			Err(err) => debug!("{err}"),
		}
	}
}

/// Observer: a reload about to replace an editor's open scene takes its fields
/// with it, so each lands what was typed in it as leaving the field would.
pub(super) fn land_typed_edits(
	ev: On<SceneReplacing>,
	held: Query<Entity, (With<WriteHeld>, With<Focus>)>,
	records: RecordResolver,
	mut commands: Commands,
) {
	/// How many records deep a control may edit a part of a part.
	const MAX_DEPTH: usize = 16;
	let host = ev.target();
	for control in held.iter() {
		let record = records.entity(control, &RecordPath::Ancestor);
		let edits_scene = core::iter::successors(Some(record), |record| {
			records
				.entity_above(*record, &RecordPath::Ancestor)
				.xmap(Some)
		})
		.take(MAX_DEPTH)
		.any(|record| record == host);
		if edits_scene {
			commands.entity(control).remove::<Focus>();
		}
	}
	commands.queue(FormSync::run);
}

/// Observer: a package reloading under an editor whose open scene it moved,
/// a discarded edit or another runtime's, reopens the scene as the package
/// now shows it, unless an edit of the editor's own is yet to be written.
pub(super) fn follow_package_reload(
	_ev: On<PackageReloaded>,
	editors: Query<(Entity, &ScenePreviewOf), With<SceneTarget>>,
	scenes: Query<&SceneDocument>,
	linked: LinkedPackageQuery,
	mut commands: Commands,
) {
	for (editor, preview) in editors.iter() {
		let Ok(scene) = scenes.get(preview.host) else {
			continue;
		};
		let moved = linked.get(editor).is_ok_and(|linked| {
			linked
				.package()
				.scene(&DocPath::from(scene.path().clone()))
				.is_ok_and(|(_, cid)| &cid != scene.cid())
		});
		if moved && scene.is_written() {
			debug!(
				"`{}` moved under the scene editor, which opens it again",
				scene.path()
			);
			commands.queue(move |world: &mut World| {
				if let Some(mut target) = world.get_mut::<SceneTarget>(editor) {
					target.set_changed();
				}
			});
		}
	}
}

/// System: a selection whose entity the document no longer holds (removed by
/// an edit from outside the editor) clears, so the inspector never binds a
/// form to an entity that is not there.
pub(super) fn clear_stale_selections(
	mut hosts: Populated<(&Record, &mut SceneSelection), Changed<Record>>,
) {
	for (document, mut selection) in hosts.iter_mut() {
		let stale = selection.0.as_ref().is_some_and(|key| {
			!SceneEntities::of(&document.value)
				.is_ok_and(|entities| entities.contains(key))
		});
		if stale {
			selection.0 = None;
		}
	}
}

/// The scene an editor widget edits: the host its editor's [`RecordRef`] names.
///
/// Shared by the tree, the inspector and the preview, which are all editor
/// ui under one [`SceneEditorRoot`] and address the scene through it rather
/// than through their own bindings' ancestor walk, so a document nearer than
/// the scene (a form's draft, say) never captures them. The selection is
/// queried beside it, since a widget that writes it holds it mutably.
#[derive(SystemParam)]
pub(super) struct SceneQuery<'w, 's> {
	editors: AncestorQuery<'w, 's, &'static RecordRef, With<SceneEditorRoot>>,
}

impl SceneQuery<'_, '_> {
	/// The scene host `widget` belongs to, if its editor has a scene open.
	pub(super) fn host(&self, widget: Entity) -> Option<Entity> {
		self.editors
			.get(widget)
			.ok()
			.map(|doc_ref| doc_ref.record())
	}
}

/// The preview pane: the instance the editor previews, rendered where it stands
/// through a [`Portal`], nothing moved.
#[template]
pub fn ScenePreview() -> impl Bundle {
	rsx! { <div {(ScenePreviewPane, Classes::new([SCENE_PREVIEW]))}/> }
}

/// Marks a [`ScenePreview`]'s pane, whose child portals the previewed use.
#[derive(Debug, Default, Clone, Copy, Component)]
pub struct ScenePreviewPane;

/// System: point each preview pane at the instance its editor previews.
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
	use beet_net::prelude::*;

	/// A component edited by a number field.
	#[derive(Debug, Default, Clone, PartialEq, Component, Reflect)]
	#[reflect(Component, Default)]
	struct Plot {
		count: i64,
	}

	/// A page whose paragraph holds a [`Plot`].
	const PLOT_PAGE: &str = "<main><h1>Garden</h1><p {Plot{count:1}}/></main>";
	/// [`PLOT_PAGE`] with a heading more.
	const PLOT_PAGE_EDITED: &str =
		"<main><h1>Garden</h1><p {Plot{count:1}}/><h2>Beds</h2></main>";

	/// A component edited by the parts of its one field.
	#[derive(Debug, Default, Clone, PartialEq, Component, Reflect)]
	#[reflect(Component, Default)]
	struct Tilt {
		turn: Quat,
	}

	/// An editor over [`PLOT_PAGE`], `typed` in the plot's number field and
	/// held there by the focus: `(world, field, source)`.
	async fn typing_a_number(typed: i64) -> (World, Entity, BlobStore) {
		typing(PLOT_PAGE, "count", Value::Int(typed)).await
	}

	/// An editor over `page`, `typed` in the field of its paragraph's whose
	/// path ends with `name` and held there by the focus:
	/// `(world, field, source)`.
	async fn typing(
		page: &str,
		name: &str,
		typed: Value,
	) -> (World, Entity, BlobStore) {
		let world = test_ext::editor_world();
		{
			let mut types = world.resource::<AppTypeRegistry>().write();
			types.register::<Plot>();
			types.register::<Tilt>();
			types.register::<EulerDegrees>();
			types.register_type_data::<Quat, ReflectFieldView>();
		}
		let (mut world, host, source) =
			test_ext::editor_compiling_in(world, page).await;
		let paragraph = test_ext::key(&world, host, " p");
		test_ext::select(&mut world, &paragraph);
		let field = world
			.query::<(Entity, &Element, &ResolvedFieldPath)>()
			.iter(&world)
			.find(|(_, element, path)| {
				element.tag() == "input"
					&& path.field_path.to_string().ends_with(name)
			})
			.map(|(entity, ..)| entity)
			.expect("no such field");
		world.entity_mut(field).insert(Focus);
		test_ext::settle(&mut world).await;
		*world.get_mut::<Value>(field).unwrap() = typed;
		test_ext::settle(&mut world).await;
		world.entity(field).contains::<WriteHeld>().xpect_true();
		(world, field, source)
	}

	/// Write the page's source, then settle twice, as an edit the reload
	/// lands is written, then followed.
	async fn rewrite(world: &mut World, source: &BlobStore, page: &str) {
		source
			.insert(&test_ext::PAGE_PATH, page.to_string())
			.await
			.unwrap();
		for _ in 0..3 {
			test_ext::settle(world).await;
		}
		// a field being typed in holds up no reload
		PackageWatchPlugin::is_settled(world).xpect_true();
	}

	/// The counts the live plots hold.
	fn counts(world: &mut World) -> Vec<i64> {
		world
			.query_once::<&Plot>()
			.into_iter()
			.map(|plot| plot.count)
			.collect()
	}

	/// A number typed in a field and not yet left is kept over a reload, which
	/// does not wait for it.
	#[beet_core::test(timeout_ms = 15_000)]
	async fn a_number_being_typed_outlives_a_reload() {
		let (mut world, _, source) = typing_a_number(12).await;
		counts(&mut world).xpect_eq(vec![1]);
		rewrite(&mut world, &source, PLOT_PAGE_EDITED).await;
		test_ext::render_charcell(&mut world).xpect_contains("\"Beds\"");
		counts(&mut world).xpect_eq(vec![12]);
	}

	/// A part of a value being typed outlives a reload, the whole made of it
	/// before the editor goes.
	#[beet_core::test(timeout_ms = 15_000)]
	async fn a_part_being_typed_outlives_a_reload() {
		let (mut world, _, source) = typing(
			"<main><h1>Garden</h1><p {Tilt}/></main>",
			"y",
			Value::from(90.),
		)
		.await;
		rewrite(
			&mut world,
			&source,
			"<main><h1>Garden</h1><p {Tilt}/><h2>Beds</h2></main>",
		)
		.await;
		world
			.query_once::<&Tilt>()
			.into_iter()
			.map(|tilt| tilt.turn.parts().y.round())
			.collect::<Vec<_>>()
			.xpect_eq(vec![90.]);
	}

	/// A field of no scene keeps what is typed in it, and the focus, as the
	/// scene an editor shows reloads.
	#[beet_core::test(timeout_ms = 15_000)]
	async fn a_field_elsewhere_sits_out_a_reload() {
		let (mut world, number, source) = typing_a_number(1).await;
		world.entity_mut(number).remove::<Focus>();
		let note = world
			.spawn(Record::inline(value!({ "text": "Sow" })))
			.with_child((
				Element::new("input"),
				Value::str("Sow the be"),
				WriteHeld,
				Focus,
			))
			.id();
		rewrite(&mut world, &source, PLOT_PAGE_EDITED).await;
		let field = world.get::<Children>(note).unwrap()[0];
		world.entity(field).contains::<Focus>().xpect_true();
	}

	/// A number saved half typed by a reload is taken back by one undo, to the
	/// page as the reload left it.
	#[beet_core::test(timeout_ms = 15_000)]
	async fn a_number_saved_by_a_reload_is_undone() {
		let (mut world, _, source) = typing_a_number(12).await;
		rewrite(&mut world, &source, PLOT_PAGE_EDITED).await;
		counts(&mut world).xpect_eq(vec![12]);
		let editor = test_ext::editor_root(&mut world);
		let host = world.get::<RecordRef>(editor).unwrap().record();
		SceneDocument::undo(&mut world, host).unwrap();
		test_ext::settle(&mut world).await;
		counts(&mut world).xpect_eq(vec![1]);
		test_ext::render_charcell(&mut world).xpect_contains("\"Beds\"");
		let history = world.get::<EditHistory>(host).unwrap();
		history.can_undo().xpect_false();
		history.can_redo().xpect_true();
	}

	/// A number typed for an entity the reload takes away is said to be lost.
	#[beet_core::test(timeout_ms = 15_000)]
	async fn a_number_typed_for_what_a_reload_removes_is_told() {
		let (mut world, _, source) = typing_a_number(12).await;
		rewrite(&mut world, &source, "<main><h1>Garden</h1></main>").await;
		counts(&mut world).xpect_empty();
		test_ext::render_charcell(&mut world).xpect_contains("not kept");
	}

	/// A number typed for an entity a reload removes is still said to be lost
	/// when that same reload replaces the entry holding the editor: the editor
	/// is built again, and what was not kept is said in the new one.
	#[beet_core::test(timeout_ms = 15_000)]
	async fn a_dropped_edit_is_told_when_the_entry_reloads_too() {
		let (mut world, _, source) = typing_a_number(12).await;
		// the page drops the edited entity, and the entry's own source changes
		// in the same reload, so the `<SceneEditor/>` is despawned and rebuilt
		source
			.insert(
				&test_ext::PAGE_PATH,
				"<main><h1>Garden</h1></main>".to_string(),
			)
			.await
			.unwrap();
		source
			.insert(
				&fwd_path!("main.bsx"),
				r#"<div><h2>Tools</h2><Instance document="./page"/><SceneEditor/></div>"#
					.to_string(),
			)
			.await
			.unwrap();
		for _ in 0..3 {
			test_ext::settle(&mut world).await;
		}
		// the editor's route re-lands its target on the rebuilt editor
		test_ext::open(&mut world, test_ext::PAGE_PATH.as_str()).await;
		counts(&mut world).xpect_empty();
		test_ext::render_charcell(&mut world).xpect_contains("not kept");
	}

	/// A number being typed outlives a reload of the entry holding the editor,
	/// which the page itself sits out, and one renaming the package is followed
	/// past the write it lands.
	#[beet_core::test(timeout_ms = 15_000)]
	async fn a_number_being_typed_outlives_a_reload_of_its_entry() {
		for (package, name) in
			[("", "package"), (r#"<Package name="todos"/>"#, "todos")]
		{
			let (mut world, _, source) = typing_a_number(12).await;
			source
				.insert(
					&fwd_path!("main.bsx"),
					format!(
						r#"{package}<div><h2>Tools</h2><Instance document="./page"/><SceneEditor/></div>"#
					),
				)
				.await
				.unwrap();
			for _ in 0..4 {
				test_ext::settle(&mut world).await;
			}
			// an edit is of the package it was made in, never of one named
			// otherwise
			if package.is_empty() {
				counts(&mut world).xpect_eq(vec![12]);
			}
			world
				.query_once::<&LinkedPackage>()
				.into_iter()
				.map(|linked| linked.package().package().name.to_string())
				.collect::<Vec<_>>()
				.xpect_eq(vec![name.to_string()]);
		}
	}

	/// A reload of a page whose field has the focus and no edit lands none.
	#[beet_core::test(timeout_ms = 15_000)]
	async fn a_focused_field_with_no_edit_writes_nothing() {
		let (mut world, _, source) = typing_a_number(1).await;
		rewrite(&mut world, &source, PLOT_PAGE_EDITED).await;
		test_ext::render_charcell(&mut world)
			.xpect_contains("\"Beds\"")
			.xnot()
			.xpect_contains("not kept");
		let editor = test_ext::editor_root(&mut world);
		let host = world.get::<RecordRef>(editor).unwrap().record();
		world
			.get::<EditHistory>(host)
			.unwrap()
			.can_undo()
			.xpect_false();
		counts(&mut world).xpect_eq(vec![1]);
	}

	/// A reload of something the editor is not showing leaves a number being
	/// typed in its field.
	#[beet_core::test(timeout_ms = 15_000)]
	async fn a_reload_of_another_document_leaves_a_field_alone() {
		let (mut world, field, source) = typing_a_number(12).await;
		source
			.insert(&fwd_path!("Other.bsx"), "<i>other</i>".to_string())
			.await
			.unwrap();
		test_ext::settle(&mut world).await;
		world.entity(field).contains::<WriteHeld>().xpect_true();
		world.get::<Value>(field).unwrap().xpect_eq(Value::Int(12));
		counts(&mut world).xpect_eq(vec![1]);
	}

	/// The instance of the page the editor previews.
	fn preview(world: &mut World) -> ScenePreviewOf {
		let editor = test_ext::editor_root(world);
		*world.get::<ScenePreviewOf>(editor).unwrap()
	}

	/// The editor previews the live instance where it stands, held inert while
	/// open, its pane a portal to what the instance built, and moving on lets it
	/// behave again.
	// builds a whole editor, past the default budget on wasm's one runner
	// thread when the suite's neighbours are in flight with it
	#[beet_core::test(timeout_ms = 15_000)]
	async fn previews_the_live_instance_inert() {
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

	/// A scene with no live instance apart from the editor, the entry holding it,
	/// is previewed by a fresh instance under the running tree's root, inert, and
	/// despawned when the editor moves on.
	// builds a whole editor, past the default budget on wasm's one runner
	// thread when the suite's neighbours are in flight with it
	#[beet_core::test(timeout_ms = 15_000)]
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

	/// A target removed, a url naming no document, closes the scene: the
	/// instance behaves again and the picker stands alone.
	#[beet_core::test]
	async fn no_target_leaves_the_picker_alone() {
		let (mut world, host) = test_ext::editor().await;
		let preview = preview(&mut world);
		let editor = test_ext::editor_root(&mut world);
		world.entity_mut(editor).remove::<SceneTarget>();
		test_ext::settle(&mut world).await;
		world.get_entity(host).is_err().xpect_true();
		let empty = world.get::<RecordRef>(editor).unwrap().record();
		world
			.get::<Record>(empty)
			.unwrap()
			.value
			.xpect_eq(Value::Null);
		world.get::<ScenePreviewOf>(editor).xpect_none();
		test_ext::render_charcell(&mut world)
			.xpect_contains("No scene document to edit")
			.xnot()
			.xpect_contains("h1");
		world.entity(preview.site).contains::<Inert>().xpect_false();
		world
			.query_once::<&DocumentPickerRow>()
			.is_empty()
			.xpect_false();
	}

	/// An editor despawned with its scene open, as an entry reload takes
	/// it, closes without reaching for itself once gone.
	#[beet_core::test]
	async fn a_despawned_editor_closes_quietly() {
		let (mut world, _) = test_ext::editor().await;
		let preview = preview(&mut world);
		let editor = test_ext::editor_root(&mut world);
		world.entity_mut(editor).despawn();
		test_ext::settle(&mut world).await;
		world.entity(preview.site).contains::<Inert>().xpect_false();
	}

	/// A target naming the scene already open moves the selection alone,
	/// keeping the scene and its preview.
	#[beet_core::test]
	async fn a_target_on_the_open_scene_selects() {
		let (mut world, host) = test_ext::editor().await;
		let heading = test_ext::key(&world, host, " h1");
		let editor = test_ext::editor_root(&mut world);
		world.entity_mut(editor).insert(SceneTarget {
			document: test_ext::PAGE_PATH,
			entity: Some(heading.clone()),
		});
		test_ext::settle(&mut world).await;
		world
			.get::<RecordRef>(editor)
			.unwrap()
			.record()
			.xpect_eq(host);
		world
			.get::<SceneSelection>(host)
			.unwrap()
			.xpect_eq(SceneSelection(Some(heading)));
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
	// builds a whole editor, past the default budget on wasm's one runner
	// thread when the suite's neighbours are in flight with it
	#[beet_core::test(timeout_ms = 15_000)]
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
							.filter(|(entity, _)| !previewed.contains(*entity))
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
