//! [`WinitExitPlugin`]: a runtime that shows windows ends with the last of them.
use crate::prelude::*;
use bevy::window::WindowCloseRequested;

/// Ends the runtime as its last window is closed, a scene's or a page's, as
/// Ctrl+c does on a terminal.
///
/// Bevy's own exit conditions count the windows there are, so one would end a
/// runtime with no window yet, ie a headless server of the same build, or one
/// whose reloaded entry is about to open its window again.
#[derive(Default)]
pub struct WinitExitPlugin;

impl Plugin for WinitExitPlugin {
	fn build(&self, app: &mut App) {
		app.add_message::<WindowCloseRequested>()
			.add_systems(Last, exit_on_last_close);
	}
}

/// System: exits once every window there is has been asked to close.
fn exit_on_last_close(
	mut requests: MessageReader<WindowCloseRequested>,
	windows: Query<Entity, With<Window>>,
	mut exit: MessageWriter<AppExit>,
) {
	let closing = requests
		.read()
		.map(|request| request.window)
		.collect::<HashSet<_>>();
	if !closing.is_empty()
		&& windows.iter().all(|window| closing.contains(&window))
	{
		exit.write(AppExit::Success);
	}
}

#[cfg(all(test, feature = "testing"))]
mod test {
	use super::*;

	/// Closing one of two windows leaves the runtime to the other, the last ends
	/// it, and a window the runtime despawns itself ends nothing.
	#[test]
	fn ends_as_the_last_window_is_closed() {
		let mut app = App::new();
		app.add_plugins(WinitExitPlugin);
		let mut window = || app.world_mut().spawn(Window::default()).id();
		let [scene, page, reloaded] = [window(), window(), window()];
		let ends_on = |app: &mut App, window: Entity| {
			app.world_mut()
				.write_message(WindowCloseRequested { window });
			app.update();
			// bevy despawns a window asked to close
			app.world_mut().despawn(window);
			app.should_exit().is_some()
		};
		app.world_mut().despawn(reloaded);
		app.update();
		app.should_exit().xpect_none();
		ends_on(&mut app, page).xpect_false();
		ends_on(&mut app, scene).xpect_true();
	}
}
