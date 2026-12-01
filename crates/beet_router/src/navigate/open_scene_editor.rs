//! Showing the scene editor where it sits on a route of its own.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_ui::prelude::*;

/// Observer: an editor opened ([`OpenSceneEditor`]) on a route of its own is
/// shown, every in-world [`Navigator`], a terminal's or a tab's runtime,
/// going to that route, so an [`EditButton`] or the point and edit gesture
/// anywhere in the app lands on the editor.
pub(crate) fn show_scene_editor(
	_ev: On<OpenSceneEditor>,
	mut commands: Commands,
) {
	commands.queue(|world: &mut World| -> Result {
		let Some(route) = SceneEditorRoute::of(world)? else {
			return Ok(());
		};
		for navigator in Navigator::all_in_world(world) {
			let route = route.clone();
			world.run_async_local(async move |world: AsyncWorld| {
				Navigator::navigate_to(world.entity(navigator), route).await
			});
		}
		Ok(())
	});
}

/// Where a [`SceneEditor`] sits in its url space.
struct SceneEditorRoute;

impl SceneEditorRoute {
	/// The path of the route serving the first editor within no previewed
	/// use, `None` where none sits on a route.
	fn of(world: &mut World) -> Result<Option<String>> {
		let editor = world.with_state::<(
			Query<Entity, With<SceneEditorRoot>>,
			AncestorQuery<(), With<Previewed>>,
		), _>(|(editors, previewed)| {
			editors
				.iter()
				.find(|editor| previewed.get(*editor).is_err())
		});
		let Some(editor) = editor else {
			return Ok(None);
		};
		let ancestors = world.with_state::<Query<&ChildOf>, _>(|parents| {
			parents.iter_ancestors_inclusive(editor).collect::<Vec<_>>()
		});
		let root = *ancestors.last().unwrap_or(&editor);
		let Ok(tree) = RouteTree::of(world, root) else {
			return Ok(None);
		};
		tree.flatten_nodes()
			.into_iter()
			.filter(|node| ancestors.contains(&node.entity))
			.map(|node| node.path.annotated_path().with_leading_slash())
			.next()
			.xok()
	}
}
