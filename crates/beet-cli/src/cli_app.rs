//! [`CliApp`]: the one `App` every launch of the `beet` binary runs.
use beet::prelude::*;

/// The `beet` binary's `App`, whatever drives it: the trusted defaults
/// ([`BeetPlugins`]), what only this binary supplies (its dev commands, its
/// own compiled feature surface, the windowed render path's window
/// lifecycle), and the driver a launch names.
///
/// The process launch (native, a browser tab) drives itself through its
/// entry loader ([`LaunchPlugin`]); a fetch host (a Cloudflare Worker, a
/// browser's service worker) drives a [`FetchWorld`] a request at a time
/// ([`FetchRuntimePlugin`]).
pub struct CliApp;

impl CliApp {
	/// The `App` every launch of this binary builds, driven by `driver`.
	pub fn new<M>(driver: impl beet::exports::bevy::app::Plugins<M>) -> App {
		let mut app = App::new();
		app.add_plugins((BeetPlugins, cli_plugins, driver));
		// this binary's cargo features, spawned before the entry loads so its
		// `<RequireCfg/>` verifies against them, and its feature graph, which a
		// compile expands a declared runtime's features through. The primary
		// registration, ie the one an unprefixed requirement resolves to.
		app.world_mut()
			.spawn(crate_registration!().with_skip_prefix());
		// the windowed render path's window lifecycle + screenshot harness. The
		// facade's `BeetPlugins` links winit windowless (a capability, not a
		// window); the binary owns the lifecycle (continuous updates,
		// escape/close-to-exit, `BEET_SCREENSHOT` capture), so a data-spawned
		// `<Window/>` appears and a headless `.bsx` keeps running under the
		// render binary.
		#[cfg(all(not(target_arch = "wasm32"), feature = "winit"))]
		app.add_plugins(crate::prelude::render_window_plugin);
		app
	}
}

/// The capabilities this binary links on top of the trusted defaults: the
/// native-only dev commands, inert until a `main.bsx` names them, and the one
/// command among them that runs ANOTHER program, whose `--entry`/`--package` the
/// loader must therefore leave alone.
fn cli_plugins(app: &mut App) {
	#[cfg(not(target_arch = "wasm32"))]
	app.add_plugins(crate::prelude::CliCommandsPlugin)
		.insert_resource(ArgvPassthrough::new([
			crate::prelude::RunWasm::COMMAND,
		]));
	// the wasm binary is a module a runner HOSTS, never the runner itself
	#[cfg(target_arch = "wasm32")]
	let _ = app;
}
