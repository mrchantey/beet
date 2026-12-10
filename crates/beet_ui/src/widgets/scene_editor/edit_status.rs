//! [`SceneEditStatus`]: whether the open scene is an edit kept in front of
//! its source, and the control discarding it.
use super::SceneQuery;
use super::style::*;
use crate::prelude::Button;
use crate::prelude::*;
use beet_core::prelude::*;
use beet_scene::prelude::*;

/// Says whether the open scene is the user's edit, kept in front of its
/// document's source by every compile ([`Edits`]), and whether the source
/// has changed under it since, with each instance the edit leaves failing, beside
/// a button discarding the edit: the package then shows what the source
/// compiles to, and every instance of it reloads. Empty while the open scene is
/// the compiled one.
#[template]
pub fn SceneEditStatus() -> impl Bundle {
	rsx! { <div {(EditStatusHolder::default(), Classes::new([SCENE_EDIT_STATUS]))}/> }
}

/// Holds a [`SceneEditStatus`]'s content, remembering what it shows.
#[derive(Debug, Default, Component)]
pub(super) struct EditStatusHolder {
	shown: Option<EditShown>,
}

/// What a [`SceneEditStatus`] shows of an edited scene.
#[derive(Debug, Clone, PartialEq, Eq)]
struct EditShown {
	path: FwdPath,
	/// Whether the source changed under the edit.
	moved: bool,
	/// Each instance the edit leaves failing.
	failing: Vec<SmolStr>,
}

/// The [`SceneEditStatus`] button discarding the open scene's edit.
#[derive(Debug, Default, Clone, Copy, Component)]
#[component(on_add = hook_ext::observe(discard_on_activate))]
pub struct DiscardEdit;

/// System: rebuild each status as its editor's open scene, or its package's
/// edits, change.
pub(super) fn rebuild_edit_statuses(
	mut holders: Query<(Entity, &mut EditStatusHolder, Option<&Children>)>,
	scene: SceneQuery,
	scenes: Query<&SceneDocument>,
	linked: LinkedPackageQuery,
	mut commands: Commands,
) -> Result {
	for (holder_entity, mut holder, children) in holders.iter_mut() {
		let wanted = match (
			scene
				.host(holder_entity)
				.and_then(|host| scenes.get(host).ok()),
			linked.get(holder_entity),
		) {
			(Some(scene), Ok(linked)) => linked
				.edits()?
				.0
				.get(scene.path())
				.map(|edit| -> Result<EditShown> {
					EditShown {
						path: scene.path().clone(),
						moved: edit.source_moved()?,
						failing: edit.diagnostics.clone(),
					}
					.xok()
				})
				.transpose()?,
			_ => None,
		};
		if holder.shown == wanted {
			continue;
		}
		for child in children.into_iter().flat_map(|children| children.iter()) {
			commands.entity(child).despawn();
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
			for failing in shown.failing.iter().cloned() {
				commands
					.spawn(ChildOf(holder_entity))
					.insert_template(rsx! { <p>{failing.to_string()}</p> });
			}
		}
		holder.shown = wanted;
	}
	Ok(())
}

/// Observer: the discard button discards its editor's open scene's edit,
/// then follows the change as a store change, so the scene reopens as its
/// source compiles and every instance of it reloads.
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
		linked.discard_edit(&path).await?;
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
		test_ext::edit(&mut world, host, move |scene| {
			SceneEntities::of_mut(scene)
				.unwrap()
				.insert_component(edited, &DefId::of::<Value>(), "Party")
				.unwrap();
		});
		test_ext::settle(&mut world).await;
		test_ext::settle(&mut world).await;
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
