//! [`SceneEditStatus`]: whether the open scene is patched over its source,
//! and the control discarding its patches.
use super::SceneQuery;
use super::style::*;
use crate::prelude::Button;
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_scene::prelude::*;

/// Says whether the open scene is the user's edit, its branch's patches laid
/// over its document's source by every compile ([`BranchPatches`]), and
/// whether the source has changed under them since, with what else the
/// compile warns of them, ie a moved patch reaching its entity by a counted
/// key, an orphaned patch or an instance they leave failing, beside a button discarding the patches: the package then shows
/// what the source compiles to, and every instance of it reloads. Says too
/// where an edit was not kept, another process serving the package or its
/// scene having moved under the edit ([`SceneDocument::refusal`]). Empty while the open scene is unpatched, and
/// [busy](html_ext::BUSY_ATTRIBUTE) while an edit to it is still being
/// written, so leaving the page would lose it.
#[template]
pub fn SceneEditStatus() -> impl Bundle {
	rsx! { <div {(EditStatusHolder::default(), Classes::new([SCENE_EDIT_STATUS]))}/> }
}

/// Holds a [`SceneEditStatus`]'s content, remembering what it shows.
#[derive(Debug, Default, Component)]
pub(super) struct EditStatusHolder {
	shown: Option<EditShown>,
	/// Why an edit was not kept.
	refused: Option<EditRefusal>,
}

/// What a [`SceneEditStatus`] shows of a patched scene.
#[derive(Debug, Clone, PartialEq, Eq)]
struct EditShown {
	path: FwdPath,
	/// Whether the source changed under a patch.
	moved: bool,
	/// Every other warning of the patches, as text.
	warnings: Vec<SmolStr>,
}

impl EditShown {
	/// What `package` holds of the patches to `path`, `None` when it has
	/// none.
	fn of(package: &LoadedPackage, path: &FwdPath) -> Result<Option<Self>> {
		let targets = package
			.patches()
			.of(path)
			.iter()
			.map(|stored| stored.patch().target().to_string())
			.collect::<HashSet<_>>();
		if targets.is_empty() {
			return Ok(None);
		}
		let mut shown = Self {
			path: path.clone(),
			moved: false,
			warnings: default(),
		};
		for warning in package
			.body()
			.try_get::<CompileWarnings>()?
			.unwrap_or_default()
			.0
		{
			match &warning {
				CompileWarning::MovedPatch { target, .. }
					if targets.contains(target.as_str()) =>
				{
					shown.moved = true;
				}
				CompileWarning::PositionalPatch { target, .. }
				| CompileWarning::OrphanedPatch { target, .. }
					if targets.contains(target.as_str()) =>
				{
					shown.warnings.push(warning.to_string().into());
				}
				CompileWarning::FailingInstance { document, .. }
				| CompileWarning::UnhoistedPatches { document, .. }
					if document == path =>
				{
					shown.warnings.push(warning.to_string().into());
				}
				_ => {}
			}
		}
		Some(shown).xok()
	}
}

/// System: mark each status busy while its editor's open scene holds an edit
/// not yet written ([`SceneDocument::is_written`]).
pub(super) fn mark_unwritten_edits(
	holders: Query<Entity, With<EditStatusHolder>>,
	scene: SceneQuery,
	scenes: Query<&SceneDocument>,
	mut elements: ElementQueryMut,
) -> Result {
	for holder in holders.iter() {
		let busy = scene
			.host(holder)
			.and_then(|host| scenes.get(host).ok())
			.is_some_and(|scene| !scene.is_written());
		elements.get_mut(holder)?.set_attribute_with(
			html_ext::BUSY_ATTRIBUTE,
			busy.to_string(),
			Derived,
		);
	}
	Ok(())
}

/// The [`SceneEditStatus`] button discarding the open scene's patches.
#[derive(Debug, Default, Clone, Copy, Component)]
#[component(on_add = hook_ext::observe(discard_on_activate))]
pub struct DiscardEdit;

/// System: rebuild each status as its editor's open scene, or its package's
/// patches, change.
pub(super) fn rebuild_edit_statuses(
	mut holders: Query<(Entity, &mut EditStatusHolder, Option<&Children>)>,
	scene: SceneQuery,
	scenes: Query<&SceneDocument>,
	linked: LinkedPackageQuery,
	mut commands: Commands,
) -> Result {
	for (holder_entity, mut holder, children) in holders.iter_mut() {
		let open = scene
			.host(holder_entity)
			.and_then(|host| scenes.get(host).ok());
		let refused = open.and_then(SceneDocument::refusal).cloned();
		let wanted = match (open, linked.get(holder_entity)) {
			(Some(scene), Ok(linked)) => {
				EditShown::of(linked.package(), scene.path())?
			}
			_ => None,
		};
		if holder.shown == wanted && holder.refused == refused {
			continue;
		}
		for child in children.into_iter().flat_map(|children| children.iter()) {
			commands.entity(child).despawn();
		}
		if let Some(refusal) = &refused {
			let note = format!("Edit not kept: {refusal}");
			commands
				.spawn(ChildOf(holder_entity))
				.insert_template(rsx! { <p>{note}</p> });
		}
		if let Some(shown) = &wanted {
			let note = match shown.moved {
				true => format!(
					"`{}` is your edit, and its source has changed since",
					shown.path
				),
				false => format!("`{}` is your edit", shown.path),
			};
			commands
				.spawn(ChildOf(holder_entity))
				.insert_template(rsx! {
					<span>{note}</span>
					<Button action=true variant={ButtonVariant::Text} {DiscardEdit}>
						"Discard edit"
					</Button>
				});
			for warning in shown.warnings.iter().cloned() {
				commands
					.spawn(ChildOf(holder_entity))
					.insert_template(rsx! { <p>{warning.to_string()}</p> });
			}
		}
		holder.shown = wanted;
		holder.refused = refused;
	}
	Ok(())
}

/// Observer: the discard button discards every patch to its editor's open
/// scene, then follows the change as a store change, so the scene reopens
/// as its source compiles and every instance of it reloads.
fn discard_on_activate(
	ev: On<PointerUp>,
	buttons: Query<(), With<DiscardEdit>>,
	scene: SceneQuery,
	scenes: Query<&SceneDocument>,
	linked: LinkedPackageQuery,
	mut commands: Commands,
) -> Result {
	let button = ev.event_target();
	if !buttons.contains(button) {
		return Ok(());
	}
	let Some(host) = scene.host(button) else {
		return Ok(());
	};
	let path = scenes.get(host)?.path().clone();
	let linked = linked.get(button)?;
	commands.queue_async_local(async move |world: AsyncWorld| -> Result {
		let parsers =
			world.with(|world: &mut World| DocParsers::of(world)).await;
		let discarded = linked.discard_patches(&parsers, path.as_str()).await;
		if let Err(err) = &discarded
			&& let Some(refusal) = PdsHeld::of(err).cloned()
		{
			return world
				.with(move |world: &mut World| {
					SceneDocument::refuse(world, host, refusal)
				})
				.await;
		}
		discarded?;
		world
			.with(move |world: &mut World| {
				if world.get_entity(button).is_ok() {
					PackageWatchPlugin::changed_above(world, button);
				}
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

	/// Whether the editor's status says an edit is still being written.
	fn is_busy(world: &mut World) -> bool {
		let holder = world
			.query_filtered::<Entity, With<EditStatusHolder>>()
			.single(world)
			.unwrap();
		world.with_state::<ElementQueryMut, _>(|elements| {
			elements
				.get(holder)
				.unwrap()
				.attribute_str(html_ext::BUSY_ATTRIBUTE)
				== Some("true")
		})
	}

	/// An edit another process's hold refuses is said not to be kept, on a
	/// page holding no edit of its own.
	#[beet_core::test(timeout_ms = 20_000)]
	async fn says_an_edit_was_not_kept() {
		let (mut world, host) = test_ext::editor().await;
		SceneDocument::refuse(&mut world, host, PdsHeld {
			root: "garden/.beet/pds".into(),
			holder: " (pid 7)".into(),
			is_apart: false,
		})
		.unwrap();
		test_ext::settle(&mut world).await;
		test_ext::render_charcell(&mut world).xpect_contains("Edit not kept");
		world.query_once::<&DiscardEdit>().xpect_empty();
	}

	/// An edit of an entity removed elsewhere since is said not to be kept,
	/// over the scene as it now stands.
	#[beet_core::test(timeout_ms = 20_000)]
	async fn says_an_edit_no_longer_applied() {
		let (mut world, host) = test_ext::editor().await;
		let text = test_ext::key(&world, host, "\"Garden\"");
		let value = world.get::<Record>(host).unwrap().value.clone();
		let mut other = value.clone();
		SceneEntities::of_mut(&mut other)
			.unwrap()
			.remove_entity(text.clone());
		let other = SceneBody::from_value(other).unwrap();
		let linked = world
			.with_state::<LinkedPackageQuery, _>(|packages| packages.get(host))
			.unwrap();
		let parsers = DocParsers::of(&world);
		world
			.run_async_local_then(async move |_| {
				linked
					.write_patches(&parsers, &test_ext::PAGE_PATH, &other)
					.await
			})
			.await
			.unwrap();
		// the editor still shows the scene it opened
		let mut document = world.get_mut::<Record>(host).unwrap();
		document.value.xref().xpect_eq(value);
		SceneEntities::of_mut(&mut document.value)
			.unwrap()
			.insert_component(text, &DefId::of::<Value>(), "Party")
			.unwrap();
		RecordSync::settle(&mut world);
		test_ext::settle(&mut world).await;
		test_ext::settle(&mut world).await;
		test_ext::render_charcell(&mut world)
			.xpect_contains("Edit not kept")
			.xnot()
			.xpect_contains("Party");
	}

	/// An edit the editor writes is listed as the user's, and discarding it
	/// restores what the source compiles to: the open scene reopens on it
	/// and the live page follows.
	///
	/// Its budget is wide since on wasm it shares one thread with every other
	/// editor case in flight, taking several times as long as it does alone.
	#[beet_core::test(timeout_ms = 20_000)]
	async fn discards_the_open_edit() {
		let (mut world, host) = test_ext::editor().await;
		let compiled = world.get::<SceneDocument>(host).unwrap().cid().clone();
		let text = test_ext::key(&world, host, "\"Garden\"");
		let live = test_ext::live(&mut world, &text);
		let edited = text.clone();
		SceneEntities::of_mut(
			&mut world.get_mut::<Record>(host).unwrap().value,
		)
		.unwrap()
		.insert_component(edited, &DefId::of::<Value>(), "Party")
		.unwrap();
		// busy from the edit until it is written
		RecordSync::settle(&mut world);
		world.flush();
		is_busy(&mut world).xpect_true();
		test_ext::settle(&mut world).await;
		test_ext::settle(&mut world).await;
		is_busy(&mut world).xpect_false();
		world.query_once::<&DiscardEdit>().len().xpect_eq(1);
		test_ext::render_charcell(&mut world).xpect_contains("Discard");
		world
			.get::<Value>(live)
			.unwrap()
			.clone()
			.xpect_eq(Value::from("Party"));

		let discard = world
			.query_filtered::<Entity, With<DiscardEdit>>()
			.single(&world)
			.unwrap();
		test_ext::click_world(&mut world, discard);
		test_ext::settle(&mut world).await;
		test_ext::settle(&mut world).await;
		let editor = test_ext::editor_root(&mut world);
		let host = world.get::<RecordRef>(editor).unwrap().record();
		world
			.get::<SceneDocument>(host)
			.unwrap()
			.cid()
			.clone()
			.xpect_eq(compiled);
		world.query_once::<&DiscardEdit>().xpect_empty();
		let live = test_ext::live(&mut world, &text);
		world
			.get::<Value>(live)
			.unwrap()
			.clone()
			.xpect_eq(Value::from("Garden"));
	}
}
