#![doc = include_str!("../README.md")]

#[cfg(test)]
beet::test_main!();

// the dev commands link the native-only fs/infra/webdriver surface, so the whole
// module (and the `CliCommandsPlugin` it defines) is native-only.
#[cfg(not(target_arch = "wasm32"))]
mod commands;

// the winit render-path runtime (window lifecycle + screenshot verification), added
// on top of `BeetPlugins` by the binary when the `winit` or `window` feature links a
// render stack. Native-only: the winit/wgpu window has no wasm target here.
#[cfg(all(
	not(target_arch = "wasm32"),
	any(feature = "winit", feature = "window")
))]
mod render;

// the one `App` every launch of the binary runs
mod cli_app;

#[cfg(feature = "cost_harness")]
mod cost;

// the Cloudflare Worker entry: a wasm `#[event(fetch)]` that loads the entry from
// R2 and serves it through the render router. See [`worker_entry`].
#[cfg(all(target_arch = "wasm32", feature = "cloudflare"))]
mod worker_entry;

// the service worker entry: a browser's navigations answered from the replica
// its tabs write. See [`sw_entry`].
#[cfg(all(target_arch = "wasm32", feature = "web_sw"))]
mod sw_entry;

// a browser extension's background: the world kept running. See
// [`extension_entry`].
#[cfg(all(target_arch = "wasm32", feature = "web_extension"))]
mod extension_entry;

pub mod prelude {
	pub use crate::cli_app::*;
	#[cfg(feature = "cost_harness")]
	pub use crate::cost::*;
	#[cfg(not(target_arch = "wasm32"))]
	pub use crate::commands::*;
	#[cfg(all(target_arch = "wasm32", feature = "web_extension"))]
	pub use crate::extension_entry::*;
	#[cfg(all(
		not(target_arch = "wasm32"),
		any(feature = "winit", feature = "window")
	))]
	pub use crate::render::*;
	#[cfg(all(target_arch = "wasm32", feature = "web_sw"))]
	pub use crate::sw_entry::*;
}
