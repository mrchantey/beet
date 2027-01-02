//! Runtime bindings for JavaScript environments (Deno test runner, browser,
//! Cloudflare Worker).
//!
//! This module provides FFI bindings to host JavaScript APIs for file I/O,
//! environment variables, args and panic handling. The underlying functions
//! (`env_var`, `read_file`, ...) are provided as globals by the beet Deno test
//! runner; a browser or a Cloudflare Worker has no such globals.
//!
//! Every binding is therefore wrapped in a presence-check ([`has_global`]): when
//! the host does not define the global the wrapper returns a safe default
//! (`None`, empty, a no-op) instead of throwing a `ReferenceError`, which on wasm
//! traps the module and hangs the caller. So a served wasm Worker degrades to
//! "no fs" rather than crashing, while the Deno runner keeps its full surface.
//!
//! The environment is the one surface that never degrades: a host defining no
//! env globals reads and writes an in-memory map (`FALLBACK_ENV`), so
//! `env_ext` works in a browser tab and a Worker exactly as on deno, and a
//! Worker seeds its bindings into it before its first read.

use crate::prelude::*;
use bevy::platform::sync::OnceLock;
use std::cell::RefCell;
use wasm_bindgen::prelude::*;

// The raw host globals. Names are load-bearing: `beet_core` dev-depends on itself
// (the `testing` feature), so a `--lib` wasm test links it twice — once under
// `cfg(test)` and once as a plain rlib. wasm-bindgen derives its
// `__wbindgen_describe___wbg_<name>` symbols from the js name, so identical names
// across the two builds collide. The `cfg(test)` build uses distinct `test_*`
// names (aliased in `deno.ts`) to avoid the collision.
#[cfg(not(test))]
mod raw {
	use wasm_bindgen::prelude::*;
	#[wasm_bindgen]
	unsafe extern "C" {
		pub fn cwd() -> String;
		pub fn exit(code: i32);
		#[wasm_bindgen(catch)]
		pub fn catch_no_abort_inner(
			f: &mut dyn FnMut() -> Result<(), String>,
		) -> Result<(), JsValue>;
		pub fn read_file(path: &str) -> Option<Vec<u8>>;
		pub fn read_dir(path: &str) -> js_sys::Array;
		pub fn create_dir_all(path: &str);
		pub fn exists(path: &str) -> bool;
		pub fn is_dir(path: &str) -> bool;
		pub fn file_size(path: &str) -> Option<f64>;
		pub fn write_file(path: &str, content: &[u8]) -> Option<String>;
		pub fn remove(path: &str) -> Option<String>;
		pub fn rename(from: &str, to: &str) -> Option<String>;
		pub fn env_args() -> js_sys::Array;
		pub fn env_var(key: &str) -> Option<String>;
		pub fn set_env(key: &str, value: &str);
		pub fn remove_env(key: &str);
		pub fn env_all() -> js_sys::Array;
	}
}

#[cfg(test)]
mod raw {
	use wasm_bindgen::prelude::*;
	#[wasm_bindgen]
	unsafe extern "C" {
		#[wasm_bindgen(js_name = "test_cwd")]
		pub fn cwd() -> String;
		#[wasm_bindgen(js_name = "test_exit")]
		pub fn exit(code: i32);
		#[wasm_bindgen(catch, js_name = "test_catch_no_abort_inner")]
		pub fn catch_no_abort_inner(
			f: &mut dyn FnMut() -> Result<(), String>,
		) -> Result<(), JsValue>;
		#[wasm_bindgen(js_name = "test_read_file")]
		pub fn read_file(path: &str) -> Option<Vec<u8>>;
		#[wasm_bindgen(js_name = "test_read_dir")]
		pub fn read_dir(path: &str) -> js_sys::Array;
		#[wasm_bindgen(js_name = "test_exists")]
		pub fn exists(path: &str) -> bool;
		#[wasm_bindgen(js_name = "test_is_dir")]
		pub fn is_dir(path: &str) -> bool;
		#[wasm_bindgen(js_name = "test_file_size")]
		pub fn file_size(path: &str) -> Option<f64>;
		#[wasm_bindgen(js_name = "test_create_dir_all")]
		pub fn create_dir_all(path: &str);
		#[wasm_bindgen(js_name = "test_write_file")]
		pub fn write_file(path: &str, content: &[u8]) -> Option<String>;
		#[wasm_bindgen(js_name = "test_remove")]
		pub fn remove(path: &str) -> Option<String>;
		#[wasm_bindgen(js_name = "test_rename")]
		pub fn rename(from: &str, to: &str) -> Option<String>;
		#[wasm_bindgen(js_name = "test_env_args")]
		pub fn env_args() -> js_sys::Array;
		#[wasm_bindgen(js_name = "test_env_var")]
		pub fn env_var(key: &str) -> Option<String>;
		#[wasm_bindgen(js_name = "test_set_env")]
		pub fn set_env(key: &str, value: &str);
		#[wasm_bindgen(js_name = "test_remove_env")]
		pub fn remove_env(key: &str);
		#[wasm_bindgen(js_name = "test_env_all")]
		pub fn env_all() -> js_sys::Array;
	}
}

/// The js-name prefix the host globals are bound under: `test_*` in a `--lib`
/// wasm test (see [`raw`]), bare otherwise. Used by [`has_global`] to probe the
/// right name on `globalThis`.
#[cfg(test)]
const PREFIX: &str = "test_";
#[cfg(not(test))]
const PREFIX: &str = "";

/// Whether the host defines a callable global of the given (un-prefixed) name,
/// eg `env_var`. False in a browser / Worker, where the Deno runner globals are
/// absent, so the wrappers below can fall back instead of trapping.
fn has_global(name: &str) -> bool {
	let key = JsValue::from_str(&format!("{PREFIX}{name}"));
	js_sys::Reflect::get(&js_sys::global(), &key)
		.map(|value| value.is_function())
		.unwrap_or(false)
}

/// Tell the host that `name` has the thread from now, and is taken never to
/// give it back after `longest`. Nothing where the host watches no turns.
#[cfg(feature = "testing")]
pub(crate) fn watch_turn(name: &str, longest: Duration) {
	// bound by hand, as a host need not have it
	let global = js_sys::global();
	if let Ok(watch) =
		js_sys::Reflect::get(&global, &JsValue::from_str("watch_turn"))
		&& let Ok(watch) = watch.dyn_into::<js_sys::Function>()
	{
		watch
			.call2(
				&global,
				&JsValue::from_str(name),
				&JsValue::from_f64(longest.as_millis() as f64),
			)
			.ok();
	}
}

/// The host JavaScript runtime the wasm module is executing in.
///
/// Unlike the `#[cfg(target_arch = "wasm32")]` split (which is compile-time:
/// "am I wasm bytecode?"), this is a runtime decision: the same wasm binary boots
/// under the Deno test runner, in a browser tab, or under another JS host, and
/// branches here. The standalone `beet` binary uses it to decide what a launch
/// may do: a host with a filesystem (Deno/Node) resolves a dir-rooted `--package`
/// through `fs_ext`, a `Browser` needs a self-rooted one (the http package store its
/// page names) and is the one host the DOM server boots on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JsEnvironment {
	/// The Deno runtime, ie the beet wasm test runner. Has fs/env globals.
	Deno,
	/// Node.js (`process.versions.node`). Has fs/env globals.
	Node,
	/// A Cloudflare Worker (`navigator.userAgent`). No fs (`nodejs_compat`
	/// defines a `process`, but no filesystem behind it), and no way
	/// to spawn an attenuated child isolate short of Worker Loaders.
	Cloudflare,
	/// A browser tab: a `window` carrying a `document`. No process / fs.
	Browser,
	/// A browser's service worker: a `ServiceWorkerGlobalScope`, no `window`
	/// and no `document`, answering its origin's fetches. No process / fs.
	ServiceWorker,
	/// A JavaScript host carrying none of the markers above, the catch-all.
	/// Nothing may be assumed about it, so capability-dependent code errors here
	/// rather than guessing.
	Unknown,
}

impl JsEnvironment {
	/// Decide the runtime from the presence of host markers. Pure, so the full
	/// matrix is unit-testable off-host.
	///
	/// Ordering is load-bearing: the beet Deno runner polyfills a `window`, so a
	/// `window` alone does not mean browser; `Deno` is therefore checked first and
	/// `Browser` additionally requires a `document` (which Deno does not provide).
	/// `Cloudflare` comes next: workerd's global scope is itself a
	/// `ServiceWorkerGlobalScope` and `nodejs_compat` defines
	/// `process.versions.node`, so a Worker carries both of those markers too,
	/// while its exact `Cloudflare-Workers` user agent is carried by no other
	/// host. A service worker is then known by its global scope's own type.
	fn detect(
		has_deno: bool,
		has_node: bool,
		has_window: bool,
		has_document: bool,
		has_service_worker: bool,
		has_cloudflare: bool,
	) -> Self {
		if has_deno {
			JsEnvironment::Deno
		} else if has_cloudflare {
			JsEnvironment::Cloudflare
		} else if has_window && has_document {
			JsEnvironment::Browser
		} else if has_service_worker {
			JsEnvironment::ServiceWorker
		} else if has_node {
			JsEnvironment::Node
		} else {
			JsEnvironment::Unknown
		}
	}

	/// Whether this runtime has a filesystem reachable through the runner's fs
	/// globals (so `--entry` + an `FsStore` entry load), ie Deno or Node. Every
	/// other host has none, degrading each `fs_ext` call to a no-op.
	pub fn has_fs(&self) -> bool {
		matches!(self, JsEnvironment::Deno | JsEnvironment::Node)
	}

	/// Whether this runtime has the browser's `indexedDB`, ie a tab or its
	/// service worker. Deno, Node and a Cloudflare Worker have none.
	pub fn has_indexed_db(&self) -> bool { self.is_browser() }

	/// Whether this runtime is a browser's, a tab or its service worker,
	/// running a page its origin served rather than serving one.
	pub fn is_browser(&self) -> bool {
		matches!(self, JsEnvironment::Browser | JsEnvironment::ServiceWorker)
	}
}

/// Whether the host defines a (non-function) global of the given name, eg the
/// `Deno`/`process`/`document` runtime markers. Unlike [`has_global`] this probes
/// the bare name (the markers are real host globals, not the runner's prefixed fs
/// shims) and accepts any defined value, not only functions.
fn global_defined(name: &str) -> bool {
	js_sys::Reflect::get(&js_sys::global(), &JsValue::from_str(name))
		.map(|value| !value.is_undefined() && !value.is_null())
		.unwrap_or(false)
}

/// Whether `process.versions.node` is a string, ie the host is Node.js.
fn has_node_marker() -> bool {
	js_sys::Reflect::get(&js_sys::global(), &JsValue::from_str("process"))
		.ok()
		.filter(|process| !process.is_undefined() && !process.is_null())
		.and_then(|process| {
			js_sys::Reflect::get(&process, &JsValue::from_str("versions")).ok()
		})
		.and_then(|versions| {
			js_sys::Reflect::get(&versions, &JsValue::from_str("node")).ok()
		})
		.map(|node| node.is_string())
		.unwrap_or(false)
}

/// A property of the host `navigator`, `None` when the property (or the
/// `navigator` itself) is absent.
fn navigator_value(key: &str) -> Option<JsValue> {
	js_sys::Reflect::get(&js_sys::global(), &JsValue::from_str("navigator"))
		.ok()
		.filter(|navigator| !navigator.is_undefined() && !navigator.is_null())
		.and_then(|navigator| {
			js_sys::Reflect::get(&navigator, &JsValue::from_str(key)).ok()
		})
		.filter(|value| !value.is_undefined() && !value.is_null())
}

/// Whether the global scope is a `ServiceWorkerGlobalScope`, by its
/// constructor's name, so the probe needs no binding a tab lacks.
fn has_service_worker_marker() -> bool {
	js_sys::Reflect::get(&js_sys::global(), &JsValue::from_str("constructor"))
		.ok()
		.and_then(|constructor| {
			js_sys::Reflect::get(&constructor, &JsValue::from_str("name")).ok()
		})
		.and_then(|name| name.as_string())
		.is_some_and(|name| name == "ServiceWorkerGlobalScope")
}

/// Whether `navigator.userAgent` is Cloudflare's, ie the host is a Worker:
/// exactly `Cloudflare-Workers`, which no other host reports, while the
/// Worker's other globals (a `ServiceWorkerGlobalScope`, `nodejs_compat`'s
/// `process`) are shared with other hosts.
fn has_cloudflare_marker() -> bool {
	navigator_value("userAgent")
		.and_then(|agent| agent.as_string())
		.map(|agent| agent == "Cloudflare-Workers")
		.unwrap_or(false)
}

/// The cached [`probe_webgpu`] outcome; unset until the probe has run.
static WEBGPU: OnceLock<bool> = OnceLock::new();

/// Probe whether the host grants a WebGPU adapter, caching the outcome for
/// [`has_webgpu`]. WebGPU is the one wgpu backend that can produce an adapter
/// without a canvas-backed surface, so a windowless render boot hinges on it;
/// probing `navigator.gpu`'s *presence* is not enough, since a browser may
/// define the API yet resolve `requestAdapter()` to `null` (eg Chrome on a
/// host without WebGPU support). A wasm render entry awaits this once before
/// building its `App`, which then reads the cached answer synchronously.
pub async fn probe_webgpu() -> bool {
	let granted = request_webgpu_adapter().await;
	*WEBGPU.get_or_init(|| granted)
}

/// The cached [`probe_webgpu`] outcome, `false` when the probe has not run.
/// Synchronous, so plugin construction can branch on it.
pub fn has_webgpu() -> bool { WEBGPU.get().copied().unwrap_or(false) }

/// Await `navigator.gpu.requestAdapter()`: `true` only when it resolves to an
/// adapter, `false` on absence, rejection or a `null` resolution.
async fn request_webgpu_adapter() -> bool {
	let Some(gpu) = navigator_value("gpu") else {
		return false;
	};
	let Some(request) =
		js_sys::Reflect::get(&gpu, &JsValue::from_str("requestAdapter"))
			.ok()
			.and_then(|func| func.dyn_into::<js_sys::Function>().ok())
	else {
		return false;
	};
	let Some(promise) = request
		.call0(&gpu)
		.ok()
		.and_then(|value| value.dyn_into::<js_sys::Promise>().ok())
	else {
		return false;
	};
	wasm_bindgen_futures::JsFuture::from(promise)
		.await
		.map(|adapter| !adapter.is_undefined() && !adapter.is_null())
		.unwrap_or(false)
}

/// Detect the host JavaScript runtime by probing its globals; see [`JsEnvironment`].
pub fn environment() -> JsEnvironment {
	let window = web_sys::window();
	let has_document = window.and_then(|win| win.document()).is_some();
	JsEnvironment::detect(
		global_defined("Deno"),
		has_node_marker(),
		web_sys::window().is_some(),
		has_document,
		has_service_worker_marker(),
		has_cloudflare_marker(),
	)
}

/// Current working directory, ie `Deno.cwd()`. `/` when the host has no cwd
/// (browser / Worker), matching a rooted virtual filesystem.
pub fn cwd() -> String {
	if has_global("cwd") {
		raw::cwd()
	} else {
		"/".to_string()
	}
}

/// Exit the runtime with a code, ie `Deno.exit()`. A no-op where unavailable (a
/// Worker has no process to exit).
pub fn exit(code: i32) {
	if has_global("exit") {
		raw::exit(code);
	}
}

/// Read a file, ie `Deno.readFileSync()`. `None` where the fs global is absent.
pub fn read_file(path: &str) -> Option<Vec<u8>> {
	if has_global("read_file") {
		raw::read_file(path)
	} else {
		None
	}
}

/// List the files under a directory recursively, returning each path relative to
/// `path` (forward-slash separated), ie a `Deno.readDirSync` walk. Empty where the
/// fs global is absent or the directory does not exist. This backs `ReadDir`'s wasm
/// directory walk (see `read_dir.rs`), so an `FsStore` lists the same files on wasm
/// as native.
pub fn read_dir(path: &str) -> Vec<SmolStr> {
	if has_global("read_dir") {
		js_strings(&raw::read_dir(path))
	} else {
		Vec::new()
	}
}

/// Ensure a directory exists, ie `Deno.mkdirSync()`. A no-op where unavailable.
pub fn create_dir_all(path: &str) {
	if has_global("create_dir_all") {
		raw::create_dir_all(path);
	}
}

/// Whether a path exists, ie `Deno.existsSync()`. `false` where unavailable.
pub fn exists(path: &str) -> bool {
	if has_global("exists") {
		raw::exists(path)
	} else {
		false
	}
}

/// Whether a path is a directory, ie `Deno.statSync().isDirectory`. `false` where
/// the path is absent or the fs global is.
pub fn is_dir(path: &str) -> bool {
	has_global("is_dir") && raw::is_dir(path)
}

/// The size of a file in bytes from its metadata, ie `Deno.statSync().size`.
/// `None` where the path is absent or the fs global is.
pub fn file_size(path: &str) -> Option<u64> {
	has_global("file_size")
		.then(|| raw::file_size(path))
		.flatten()
		.map(|size| size as u64)
}

/// Write a file, ie `Deno.writeFileSync()`, returning an error string on
/// failure. A no-op where the fs global is absent.
pub fn write_file(path: &str, content: &[u8]) -> Option<String> {
	if has_global("write_file") {
		raw::write_file(path, content)
	} else {
		None
	}
}

/// Recursively remove a file or directory, ie `Deno.removeSync(.., recursive)`
/// (a missing path errors, like `std::fs::remove_*`). A no-op where the fs global
/// is absent.
pub fn remove(path: &str) -> FsResult {
	match has_global("remove").then(|| raw::remove(path)).flatten() {
		Some(err) => Err(FsError::other(path, err)),
		None => Ok(()),
	}
}

/// Move a file or directory, ie `Deno.renameSync()`, its error of the kind the
/// native one is. Unsupported where the fs global is absent.
pub fn rename(from: &str, to: &str) -> std::io::Result<()> {
	use std::io::Error;
	use std::io::ErrorKind;
	if !has_global("rename") {
		return Err(ErrorKind::Unsupported.into());
	}
	match raw::rename(from, to) {
		Some(err) => {
			let kind = match err.split(' ').next() {
				Some("ENOENT") => ErrorKind::NotFound,
				Some("EXDEV") => ErrorKind::CrossesDevices,
				_ => ErrorKind::Other,
			};
			Err(Error::new(kind, err))
		}
		None => Ok(()),
	}
}

/// The origin a visitor's runtime was served from, ie
/// `https://beetmania.beet.org`, read from the global scope's `location`, so
/// a tab and its service worker answer alike; `None` for a host with no
/// location, ie Deno or a Worker.
pub fn origin() -> Option<String> {
	js_sys::Reflect::get(&js_sys::global(), &JsValue::from_str("location"))
		.ok()
		.filter(|location| !location.is_undefined() && !location.is_null())
		.and_then(|location| {
			js_sys::Reflect::get(&location, &JsValue::from_str("origin")).ok()
		})
		.and_then(|origin| origin.as_string())
		.filter(|origin| origin != "null")
}

/// The wasm equivalent of process argv (excluding the program name): the deno
/// runner's `Deno.args` when present, else the browser location as CLI args
/// followed by the page's bootstrap script ([`bootstrap_args`]), else a
/// service worker's launch as its script set it ([`BootstrapConfig::GLOBAL`]),
/// else empty (a Worker has none). The location is its path + query as positionals and
/// flags ([`search_params_ext::location_args`]), unless the script names the
/// command the page is served by, which the location then opens at as one
/// `--path` ([`search_params_ext::location_path_args`]), as a terminal does with
/// `serve --server=tui --path=..`. The global check comes first since deno also
/// polyfills a `window`, so a deno run must not fall to the browser path.
///
/// This is the single wasm arg decision; [`env_ext::args`](crate::prelude::env_ext)
/// delegates here rather than branching itself.
pub fn args() -> Vec<SmolStr> {
	if has_global("env_args") {
		return js_strings(&raw::env_args());
	}
	if environment() == JsEnvironment::Browser {
		let bootstrap = bootstrap_args();
		let mut args = match bootstrap.iter().any(|arg| !arg.starts_with("--"))
		{
			true => search_params_ext::location_path_args(),
			false => search_params_ext::location_args(),
		};
		args.extend(bootstrap);
		return args;
	}
	if environment() == JsEnvironment::ServiceWorker {
		return js_sys::Reflect::get(
			&js_sys::global(),
			&JsValue::from_str(BootstrapConfig::GLOBAL),
		)
		.ok()
		.and_then(|text| text.as_string())
		.map(|text| BootstrapConfig::script_argv(&text))
		.unwrap_or_default();
	}
	Vec::new()
}

/// The launch the served page describes: the argv of its
/// `<script type="application/vnd.beet.bootstrap">`
/// ([`BootstrapConfig::to_script`], led by the command a page served by one
/// names), empty for a page carrying none. Appended
/// after the location's own args, so the page's `--entry`/`--package`/`--server`
/// reach [`BootstrapConfig::get`] and the entry's start request through the
/// one channel every target reads, while the location keeps naming the page.
fn bootstrap_args() -> Vec<SmolStr> {
	web_sys::window()
		.and_then(|window| window.document())
		.and_then(|document| {
			document
				.query_selector(&format!(
					"script[type={:?}]",
					BootstrapConfig::SCRIPT_TYPE
				))
				.ok()
				.flatten()
		})
		.and_then(|script| script.text_content())
		.map(|text| BootstrapConfig::script_argv(&text))
		.unwrap_or_default()
}

thread_local! {
	/// The environment of a host defining no env globals (a browser tab, a
	/// Worker): consulted after the host on a read, written on a set when the
	/// host has no `set_env`, so a var a caller sets is the var it reads back on
	/// every js host. The runtime is single-threaded, so a thread-local is the
	/// isolate-global slot.
	static FALLBACK_ENV: RefCell<HashMap<SmolStr, SmolStr>> =
		RefCell::new(HashMap::default());
}

/// A single environment variable: the host's (`Deno.env.get(key)`) when it
/// defines one, else the in-memory `FALLBACK_ENV`.
pub fn env_var(key: &str) -> Option<SmolStr> {
	has_global("env_var")
		.then(|| raw::env_var(key).map(SmolStr::from))
		.flatten()
		.or_else(|| FALLBACK_ENV.with(|env| env.borrow().get(key).cloned()))
}

/// Set an environment variable, ie `Deno.env.set(key, value)`, into the
/// in-memory `FALLBACK_ENV` where the host has no environment to mutate.
pub fn set_env(key: &str, value: &str) {
	if has_global("set_env") {
		raw::set_env(key, value);
	} else {
		FALLBACK_ENV.with(|env| {
			env.borrow_mut().insert(key.into(), value.into());
		});
	}
}

/// Remove an environment variable, ie `Deno.env.delete(key)`, and from the
/// in-memory `FALLBACK_ENV` either way.
pub fn remove_env(key: &str) {
	if has_global("remove_env") {
		raw::remove_env(key);
	}
	FALLBACK_ENV.with(|env| {
		env.borrow_mut().remove(key);
	});
}

// There is deliberately no `load_dotenv` twin here: `env_ext::load_dotenv` reads
// through `fs_ext` (ie the fs globals above) and writes through `set_env`, so one
// implementation and one parser serve every platform.

/// All environment variables as native `(key, value)` pairs: the host's
/// (`Object.entries(Deno.env.toObject())`) followed by the in-memory
/// `FALLBACK_ENV`, the map's spelling winning on a shared key, as it does on
/// a single read.
///
/// Parses the host's 2D JS entries array here (skipping any malformed pair), so
/// callers receive native types rather than a `js_sys::Array` to walk.
pub fn env_all() -> Vec<(SmolStr, SmolStr)> {
	let fallback = FALLBACK_ENV.with(|env| {
		env.borrow()
			.iter()
			.map(|(key, value)| (key.clone(), value.clone()))
			.collect::<Vec<_>>()
	});
	if !has_global("env_all") {
		return fallback;
	}
	let entries = raw::env_all();
	let mut vars = (0..entries.length())
		.filter_map(|i| {
			let pair = js_sys::Array::from(&entries.get(i));
			Some((
				SmolStr::from(pair.get(0).as_string()?),
				SmolStr::from(pair.get(1).as_string()?),
			))
		})
		.filter(|(key, _)| {
			!fallback.iter().any(|(fallback_key, _)| fallback_key == key)
		})
		.collect::<Vec<_>>();
	vars.extend(fallback);
	vars
}

/// Collect a JS array of strings into native [`SmolStr`]s, skipping any element
/// that is not a string.
fn js_strings(array: &js_sys::Array) -> Vec<SmolStr> {
	(0..array.length())
		.filter_map(|i| array.get(i).as_string())
		.map(SmolStr::from)
		.collect()
}

/// Runs a function and catches panics without aborting the wasm module.
///
/// This provides a wasm-compatible alternative to [`std::panic::catch_unwind`],
/// executing the function in JavaScript to catch panics gracefully. Where the
/// host has no `catch_no_abort_inner` global the function is run directly (a
/// panic then traps, as there is no JS frame to catch it).
///
/// ## Sunset
/// This is an interim shim for wasm's default `panic = abort` builds, where a
/// panic is an uncatchable trap. Real `catch_unwind` on wasm32 works today,
/// but only on nightly with a rebuilt std: `-Cpanic=unwind` plus
/// `-Zbuild-std=std,panic_unwind` (wasm-bindgen then also surfaces panics
/// escaping exported fns as JS `PanicError`; needs a Wasm-EH runtime, ie
/// Node 22.22.3+/24.15+ or a recent browser). No stabilization timeline as of
/// 2026-08; see
/// <https://wasm-bindgen.github.io/wasm-bindgen/reference/catch-unwind.html>.
///
/// Delete this mechanism when either `build-std`/`panic=unwind` reach stable
/// or beet declares wasm testing nightly-only: this fn, the
/// `catch_no_abort_inner` host globals (deno.ts / browser.js), the wasm branch
/// of `PanicContext::catch_poll`, and the catch wrapper in
/// `tick_bridge_executor` — the native `catch_unwind` paths then cover wasm.
/// Production browser artifacts may stay `panic = abort` for size
/// (`beet-min`); `catch_unwind` under abort catches nothing and degrades to
/// today's trap behavior, so the unified path still holds. The escape-buffer
/// attribution design is platform-independent and stays.
///
/// A trap runs no destructor between the panic and here, so what a guard
/// there was to restore stays as it was. Those of the test runner are ended
/// here (`OpenGuards`), any other is its caller's to restore. Whatever `func`
/// was changing stays half changed, so a future polled here is never dropped
/// after a trap: it would drop again what that poll already had.
///
/// Returns `Ok(Ok(()))` on success, `Ok(Err(msg))` if the function returned
/// an error string, or `Err(())` if a panic occurred.
pub fn catch_no_abort(
	func: impl FnOnce() -> Result<(), String>,
) -> Result<Result<(), String>, ()> {
	if !has_global("catch_no_abort_inner") {
		// no JS catch frame available: run directly and map the error string.
		return Ok(func());
	}
	#[cfg(feature = "testing")]
	let guards = OpenGuards::note();
	let mut opt = Some(func);
	let outcome = raw::catch_no_abort_inner(&mut || {
		opt.take().expect("function already called")()
	});
	match outcome {
		Ok(()) => Ok(Ok(())),
		Err(err) if err.is_string() => {
			Ok(Err(err.as_string().expect("checked")))
		}
		Err(_) => {
			#[cfg(feature = "testing")]
			guards.close_later();
			Err(())
		}
	}
}

#[cfg(test)]
mod test {
	use super::*;

	// the marker matrix: Deno wins even when it polyfills `window`; Browser needs
	// both `window` and `document`; Node is the `process` host without a DOM;
	// Cloudflare's exact user agent beats the service worker scope and the
	// `nodejs_compat` process a Worker also carries;
	// Unknown is the marker-less catch-all.
	#[crate::test]
	fn detect_matrix() {
		// (deno, node, window, document, service worker, cloudflare) -> env
		JsEnvironment::detect(true, false, false, false, false, false)
			.xpect_eq(JsEnvironment::Deno);
		// deno polyfills window: still Deno, never Browser.
		JsEnvironment::detect(true, false, true, false, false, false)
			.xpect_eq(JsEnvironment::Deno);
		JsEnvironment::detect(false, false, true, true, false, false)
			.xpect_eq(JsEnvironment::Browser);
		// window without a document is not a browser.
		JsEnvironment::detect(false, false, true, false, false, false)
			.xpect_eq(JsEnvironment::Unknown);
		JsEnvironment::detect(false, false, false, false, true, false)
			.xpect_eq(JsEnvironment::ServiceWorker);
		JsEnvironment::detect(false, true, false, false, false, false)
			.xpect_eq(JsEnvironment::Node);
		JsEnvironment::detect(false, false, false, false, false, true)
			.xpect_eq(JsEnvironment::Cloudflare);
		// a Worker as workerd presents it: a `ServiceWorkerGlobalScope` with
		// `nodejs_compat`'s `process.versions.node`, never a service worker
		// (which would reach for an `indexedDB` the Worker lacks)
		JsEnvironment::detect(false, true, false, false, true, true)
			.xpect_eq(JsEnvironment::Cloudflare);
		JsEnvironment::has_indexed_db(&JsEnvironment::Cloudflare).xpect_false();
		// the Deno runner wins even over the user-agent string.
		JsEnvironment::detect(true, false, false, false, false, true)
			.xpect_eq(JsEnvironment::Deno);
		JsEnvironment::detect(false, false, false, false, false, false)
			.xpect_eq(JsEnvironment::Unknown);
		JsEnvironment::has_fs(&JsEnvironment::Deno).xpect_true();
		JsEnvironment::has_fs(&JsEnvironment::Browser).xpect_false();
		JsEnvironment::has_fs(&JsEnvironment::ServiceWorker).xpect_false();
		JsEnvironment::has_fs(&JsEnvironment::Cloudflare).xpect_false();
	}

	// the wasm test harness runs under Deno, so live detection resolves to Deno
	// (a real `Deno` global), exercising the global-probing path end to end.
	#[crate::test]
	fn detects_the_deno_runner() {
		environment().xpect_eq(JsEnvironment::Deno);
	}

	// the in-memory env a global-less host reads: a var lands, reads back
	// through every surface, and leaves on removal. Seeded directly since the
	// deno runner defines the host globals, which the map sits behind.
	#[crate::test]
	fn fallback_env_round_trips() {
		let key = "BEET_FALLBACK_ENV_TEST";
		FALLBACK_ENV.with(|env| {
			env.borrow_mut().insert(key.into(), "1".into());
		});
		env_var(key).xpect_eq(Some(SmolStr::new("1")));
		env_all()
			.iter()
			.any(|(name, value)| name == key && value == "1")
			.xpect_true();
		remove_env(key);
		env_var(key).xpect_none();
	}
}
