use crate::beet::prelude::*;
use crate::prelude::*;
use beet_core::prelude::*;
use bevy::window::MonitorSelection;
use bevy::window::Window;

/// The render example capabilities (the `bevy_default` set): the action + spatial
/// systems, the 2d/3d helper systems, the terminal UI, and the window conveniences
/// (esc to close, F11 fullscreen). The runner and window are [`BeetPlugins`](beet)'
/// job; this only adds behavior, so it composes under either runner.
pub(crate) fn beet_extra_bevy_default_plugin(app: &mut App) {
	// `ActionPlugin` may already be present (the router stack adds it via
	// `install_types` on the CLI render path), so add it idempotently rather than
	// panic on the double-add when this group composes with a router-bearing runtime.
	app.install_types::<ActionPlugin>()
		.add_plugins((
			// the render templates and the asset deferral their loads ride
			BeetSpatialPlugins,
			plugin_2d,
			plugin_3d,
			UiTerminalPlugin,
		))
		.add_systems(Update, toggle_fullscreen)
		.init_resource::<FastRandom>()
		.register_type::<Collectable>();
}

#[cfg(feature = "ml")]
pub(crate) fn beet_extra_ml_plugin(app: &mut App) {
	use crate::scenes::ml::*;
	app.add_plugins((BeetMlPlugins, FrozenLakePlugin))
		.add_systems(Update, save_trained_table)
		// the markup ml scene templates, so `<NearestSentenceAgent/>` /
		// `<SentenceOption/>` / `<ChatSentenceAgent/>` / `<FrozenLake/>` etc resolve
		// in a `.bsx`.
		.install_types::<(
			NearestSentenceAgent,
			SentenceOption,
			ChatSentenceAgent,
			FetchItems,
			FetchFox,
			FrozenLake,
			FrozenLakeRunAgent,
			FrozenLakeTrainSession,
		)>();
}

fn plugin_2d(app: &mut App) {
	app
		.add_systems(Update, follow_cursor_2d)
		// .add_systems(PreUpdate, auto_spawn::auto_spawn.before(PreTickSet))
		.add_systems(Update, randomize_position.in_set(PreTickSet))
		.add_systems(
			Update,
			(update_wrap_around, wrap_around)
			.chain()
			.in_set(PostTickSet),
		)
		.init_resource::<WrapAroundBounds>()
		.register_type::<RandomizePosition>()
		.register_type::<WrapAroundBounds>()
		.register_type::<WrapAround>()
		.register_type::<FollowCursor2d>()
		// the 2d demo templates, so `<SpaceScene/>`/`<Seeker2d/>`/`<Flock/>`
		// resolve in a `.bsx`.
		.install_types::<(SpaceScene, Seeker2d, Flock)>()
		/*_*/;
}

fn plugin_3d(app: &mut App) {
	app.add_systems(
			Update,(
			follow_cursor_3d,
			camera_distance,
			rotate_collectables,
			keyboard_controller,
		))
		.register_type::<FollowCursor3d>()
		.register_type::<KeyboardController>()
		.register_type::<CameraDistance>()
		// the 3d demo templates, so `<UiTerminal/>`/`<Foxie/>`/`<IkTarget/>`
		// resolve in a `.bsx`.
		.install_types::<(UiTerminal, Foxie, IkTarget)>()
		/*-*/;
}

/// System: `F11` fills the screen with every window, or gives it back. The
/// window's own key, whatever page or scene it shows, so claimed by neither.
fn toggle_fullscreen(
	input: When<Res<ButtonInput<KeyCode>>>,
	mut windows: Populated<&mut Window>,
) {
	use bevy::window::WindowMode;
	if input.just_pressed(KeyCode::F11) {
		for mut window in windows.iter_mut() {
			window.mode = match window.mode {
				WindowMode::Windowed => {
					WindowMode::BorderlessFullscreen(MonitorSelection::Current)
				}
				_ => WindowMode::Windowed,
			};
		}
	}
}
