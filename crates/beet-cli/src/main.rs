//! The `beet` binary: discover an entry, load it as a live build, let the
//! loaded tree run itself, and exit unless something kept it alive.
//!
//! All of that is plugin composition shared with every other beet binary,
//! and the `App` is [`CliApp`]. What is left here is the target
//! entrypoints: native `main`, the wasm exported [`start`], and in a service
//! worker's build the exported [`respond`].
use beet::prelude::*;
use beet_cli::prelude::*;

#[cfg(not(target_arch = "wasm32"))]
fn main() -> AppExit { CliApp::new(LaunchPlugin).run() }

// the wasm entry is the exported [`start`] below, awaited explicitly by the
// host; `main` boots nothing, so nothing runs as a side effect of module init.
// It does install the panic hook, which wasm-bindgen calls during `init()`, so a
// panic *before* the host reaches `start` still reports rather than aborting mute.
#[cfg(target_arch = "wasm32")]
fn main() { console_error_panic_hook::set_once(); }

/// The wasm start fn, exported for the host to await: the same `App` as
/// native, driven by `run_async` (native `run()` would busy-wait the JS event
/// loop), resolving to the process exit code. The deno runner (`deno.ts`)
/// awaits it and `Deno.exit`s with the code; the browser's `<Wasm>` loader
/// awaits a future that simply never resolves for a long-running program.
///
/// Optional from the host's side: both loaders call it only if the module
/// exports it, so they stay general wasm runners (a module without one boots
/// from its own `main` and terminates through the `exit` global). A service
/// worker never calls it, answering through `respond` instead.
#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen]
pub async fn start() -> i32 {
	// idempotent: `main` already set it during `init()`.
	console_error_panic_hook::set_once();
	// the wasm render runner branches on the WebGPU grant, which only an awaited
	// probe can answer (`navigator.gpu` may exist yet grant no adapter), so
	// resolve it before the `App` and its plugins are built.
	#[cfg(feature = "winit")]
	js_runtime::probe_webgpu().await;
	CliApp::new(LaunchPlugin).run_async().await.exit_code()
}

/// The service worker's entry, exported for its script to call on each
/// navigation the world answers ([`ServiceWorkerEntry::respond`]).
#[cfg(all(target_arch = "wasm32", feature = "web_sw"))]
#[wasm_bindgen::prelude::wasm_bindgen]
pub async fn respond(
	request: web_sys::Request,
	warm: bool,
) -> wasm_bindgen::JsValue {
	ServiceWorkerEntry::respond(request, warm).await
}

/// A browser extension's entry, exported for its background script to call once
/// with the hosts it may send to ([`ExtensionEntry::run`]).
#[cfg(all(target_arch = "wasm32", feature = "web_extension"))]
#[wasm_bindgen::prelude::wasm_bindgen]
pub async fn run_extension(package: String, hosts: Vec<String>) {
	ExtensionEntry::run(&package, &hosts).await
}

/// What a browser extension's running world answers its panel
/// ([`ExtensionEntry::respond`]).
#[cfg(all(target_arch = "wasm32", feature = "web_extension"))]
#[wasm_bindgen::prelude::wasm_bindgen]
pub async fn respond_extension(
	request: web_sys::Request,
) -> Result<web_sys::Response, wasm_bindgen::JsError> {
	ExtensionEntry::respond(request)
		.await
		.map_err(|err| wasm_bindgen::JsError::new(&err.to_string()))
}
