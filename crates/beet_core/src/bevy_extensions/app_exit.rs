//! Extension methods for Bevy's [`AppExit`] and cross-platform exit handling.

use crate::prelude::*;
use bevy::app::AppExit;
#[cfg(feature = "std")]
use bevy::ecs::schedule::common_conditions;
#[cfg(feature = "std")]
use bevy::ecs::system::NonSendMarker;

/// Ordering for work that must finish before process exit.
#[cfg(feature = "std")]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, SystemSet)]
pub struct AppExitSet;

/// Plugin that exits the process upon an [`AppExit`] message.
///
/// Uses [`process_ext::exit`] for cross-platform compatibility.
#[cfg(feature = "std")]
#[derive(Default)]
pub struct AppExitPlugin;

#[cfg(feature = "std")]
impl Plugin for AppExitPlugin {
	fn build(&self, app: &mut App) {
		app.add_systems(
			Last,
			cross_exit
				.in_set(AppExitSet)
				.run_if(common_conditions::on_message::<AppExit>),
		);
	}
}

/// On its world's own thread, so an exit from a test is known for that test's.
#[cfg(feature = "std")]
fn cross_exit(_: NonSendMarker, mut app_ext: MessageReader<AppExit>) {
	if let Some(exit) = app_ext.read().next() {
		#[cfg(all(unix, feature = "bevy_async"))]
		ExitSignalPlugin::end_as_asked();
		process_ext::exit(exit.exit_code());
	}
}

/// Extension trait adding utility methods to [`AppExit`].
#[extend::ext(name=AppExitExt)]
pub impl AppExit {
	/// Converts this [`AppExit`] into a [`Result`].
	fn into_result(self) -> Result {
		match self {
			AppExit::Success => Ok(()),
			AppExit::Error(err) => {
				bevybail!("the runtime exited with error: {}", err)
			}
		}
	}

	/// Returns the exit code for this [`AppExit`].
	fn exit_code(&self) -> i32 {
		match self {
			AppExit::Success => 0,
			AppExit::Error(code) => code.get() as i32,
		}
	}
}
