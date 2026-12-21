//! A binary's own entry, carried in its image: [`BakedEntry`] loads it as the
//! app's root scene, with no router, store or launch around it.
use beet_core::prelude::*;
use beet_scene::prelude::*;

/// Loads the entry a binary carries in itself as its root scene at
/// [`Startup`], so a firmware with no package store boots its `firmware.bsx`
/// as `beet --entry` boots a `main.bsx`:
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_action::prelude::*;
/// # use beet_router::prelude::*;
/// let mut app = App::new();
/// app.add_plugins((MinimalPlugins, RouterPlugin))
/// 	.install(BakedEntry::bsx(r#"<Log message="booted"/>"#));
/// app.update();
/// app.world_mut().query_once::<&Log>().len().xpect_eq(1);
/// ```
///
/// The entry declares everything the binary does, its server included, so
/// the scene server's pushes swap
/// [`BeetSceneRoot`](crate::prelude::BeetSceneRoot)s beneath it while the entry
/// itself, never one, stays. A failed load raises through the world's error
/// handler.
#[derive(Debug, Clone, Resource)]
pub struct BakedEntry {
	media: MediaBytes,
}

impl BakedEntry {
	/// An entry written in BSX, ie `include_str!("../firmware.bsx")`.
	pub fn bsx(source: impl AsRef<str>) -> Self {
		Self {
			media: MediaBytes::new_bsx(source),
		}
	}

	/// Spawn the installed entry as root entities, once.
	fn load(world: &mut World) {
		let Some(entry) = world.remove_resource::<BakedEntry>() else {
			return;
		};
		if let Err(err) = TemplateLoader::new(world).load(&entry.media) {
			world.handle_command_error::<BakedEntry>(err);
		}
	}
}

impl Plugin for BakedEntry {
	fn build(&self, app: &mut App) {
		app.insert_resource(self.clone())
			.add_systems(Startup, Self::load);
	}
}

#[cfg(test)]
mod test {
	use super::*;
	use crate::prelude::*;
	use beet_action::prelude::*;

	/// The entry loads once, its roots never a [`BeetSceneRoot`], so a pushed
	/// scene's swap leaves it standing.
	#[beet_core::test]
	fn loads_a_root_scene_a_swap_keeps() {
		let mut app = App::new();
		app.add_plugins((MinimalPlugins, RouterPlugin, SceneManagementPlugin))
			.install(BakedEntry::bsx(r#"<Log message="booted"/>"#));
		app.update();
		app.update();
		let world = app.world_mut();
		world.query_once::<&Log>().len().xpect_eq(1);
		BeetSceneRoot::despawn_all(world);
		world.query_once::<&Log>().len().xpect_eq(1);
	}
}
