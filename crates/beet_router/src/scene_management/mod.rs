//! Loading, swapping and remotely pushing beet scenes.
//!
//! A *scene* is a reflection-serialized slice of an ECS world; scene management
//! is the machinery to make it the live behavior of a process:
//! - [`scene_root`]: the shared core — the [`BeetSceneRoot`] marker, the
//!   [`ResetScene`] event and [`BeetSceneRoot::load`], which swaps the active
//!   scene.
//! - [`scene_server`]: an HTTP API (no_std-friendly) whose real routes arrive as
//!   a scene written to its scene mount, one object of beet's store protocol;
//!   runs equally on a host or on bare-metal firmware.
//! - [`scene_commands`]: the host push commands (load/clear/reset/dump/run), each
//!   driving a remote scene-server device over HTTP, `load`, `dump` and `clear`
//!   through an `HttpStore` on its scene mount.
//!
//! The core and server need `scene`; the host push commands are std-only
//! (an http client). The binary forces none of this on; a device or push host
//! opts in by adding [`SceneManagementPlugin`] and spawning a scene server.

// Shared core + HTTP scene server: no_std-friendly, gated on `scene`
// since both load/save scenes through world serde.
// the entry a binary carries in its image, loaded as its root scene
#[cfg(feature = "scene")]
mod baked_entry;
#[cfg(feature = "scene")]
pub use baked_entry::*;
#[cfg(feature = "scene")]
mod scene_root;
#[cfg(feature = "scene")]
pub use scene_root::*;
#[cfg(feature = "scene")]
mod scene_server;
#[cfg(feature = "scene")]
pub use scene_server::*;

// Socket-aware reset: a client socket whose closure triggers [`ResetScene`].
// Rides the socket core (`sockets`) + the reset event's core (`scene`);
// no_std-capable, so a bare-metal body halts its hardware when its agent drops.
#[cfg(all(feature = "sockets", feature = "scene"))]
mod reset_on_disconnect;
#[cfg(all(feature = "sockets", feature = "scene"))]
pub use reset_on_disconnect::*;

// Host push commands: drive a remote device (std http client). Native-only.
#[cfg(all(feature = "std", feature = "scene", not(target_arch = "wasm32")))]
mod scene_commands;
#[cfg(all(
	feature = "std",
	feature = "scene",
	not(target_arch = "wasm32")
))]
pub use scene_commands::*;

#[cfg(feature = "scene")]
use beet_core::prelude::*;

/// Registers the scene-management types a scene (or a `main.bsx`) can name:
/// the [`BeetSceneRoot`] marker, the [`SceneServer`] meta-routes with their
/// [`SceneStore`] and the [`SpawnAction`] a pushed scene wires, [`ResetOnDisconnect`] with
/// `sockets`, and on a native std host the push commands
/// ([`SceneCommandsPlugin`]).
///
/// Inert by default: the binary forces nothing, a device or push host adds this.
#[cfg(feature = "scene")]
pub struct SceneManagementPlugin;

#[cfg(feature = "scene")]
impl Plugin for SceneManagementPlugin {
	fn build(&self, app: &mut App) {
		app.register_type::<BeetSceneRoot>()
			.register_type::<SpawnAction>()
			.register_type::<SceneStore>()
			.install_types::<SceneServer>();
		#[cfg(feature = "sockets")]
		app.register_type::<ResetOnDisconnect>();
		#[cfg(all(feature = "std", not(target_arch = "wasm32")))]
		app.add_plugins(SceneCommandsPlugin);
	}
}
