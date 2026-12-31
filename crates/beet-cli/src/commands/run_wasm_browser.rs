//! The browser host for the wasm runner, selected by `--wasm-host=browser` /
//! `BEET_WASM_HOST=browser` ([`WasmHost::Browser`]): where the deno
//! host gives a wasm module a js runtime with fs access and no dom, this
//! serves the `wasm-bindgen` output from an `HttpServer`,
//! boots a headless chromium through the in-house webdriver, streams the page
//! console to stdout, and exits with the module's verdict.
//!
//! The page itself is the standard browser embedding, nothing test-specific:
//! `index.html` loads `browser.js` (the browser twin of `deno.ts`), which
//! installs the `js_runtime` globals and awaits the module's exported
//! `test_start` / `start` per the shared host contract. Runner args and the
//! [`BootstrapConfig`] ride the url query, which the wasm side already parses
//! exactly like argv (`search_params_ext::location_args`); the one runner-fed
//! side channel is `env.json` (`BEET_WORKSPACE_ROOT`). No fs shims are installed,
//! so snapshot and store tests stay deno and native territory.

use beet::prelude::webdriver::*;
use beet::prelude::*;
use std::path::Path;
use std::time::Duration;

const INDEX_HTML: &str = include_str!("index.html");
const BROWSER_JS: &str = include_str!("browser.js");

/// How long the whole module may run before the driver gives up. Generous:
/// the runner's per-test timeouts are the real watchdog, this only catches a
/// module that never reports at all.
const SUITE_DEADLINE: Duration = Duration::from_secs(600);

/// Every suite's media flags: no test has a person to click, so an audio
/// context runs without a gesture, and `getUserMedia` answers chrome's
/// synthetic microphone and camera with no prompt, so a suite never opens a
/// real device.
const MEDIA_ARGS: &[&str] = &[
	"--autoplay-policy=no-user-gesture-required",
	"--use-fake-device-for-media-stream",
	"--use-fake-ui-for-media-stream",
];

/// Serve `runner_dir`, drive a headless browser at it, stream the console and
/// propagate the module's exit code.
pub(crate) async fn run(
	cx: &ActionContext<RequestParts>,
	runner_dir: &Path,
	bootstrap: &BootstrapConfig,
	args: Vec<SmolStr>,
	chrome_args: Vec<String>,
) -> Result {
	// the host page + the runner-provided env
	fs_ext::write_async(runner_dir.join("index.html"), INDEX_HTML).await?;
	fs_ext::write_async(runner_dir.join("browser.js"), BROWSER_JS).await?;
	fs_ext::write_async(runner_dir.join("env.json"), env_json()).await?;

	// serve the runner dir from an ephemeral `HttpServer`, with no router: a
	// page of one never runs an `eval`, which a suite works its page by
	let store =
		BlobStore::new(FsStore::new(AbsPath::new(runner_dir.to_path_buf())?));
	let root = cx
		.world()
		.with(move |world: &mut World| {
			// the dispatch host is the server's *child*, the server's own
			// action being its boot
			world
				.spawn((
					HttpServer {
						port: Some(0),
						..default()
					},
					children![exchange_ext::handler_async(move |request| {
						serve_file(store, request)
					})],
				))
				.id()
		})
		.await;
	// boot parks on the server's `Running`, so launch fire-and-forget and
	// wait for the bound port, mirroring `export-pdf`
	cx.world()
		.run_async_local(move |world| async move {
			CallOnReady::call(
				world.entity(root),
				Request::from_cli_str("--server=http --port=0"),
			)
			.await?;
			Ok(())
		})
		.await;
	let port = super::wait_for_port().await?;

	// the bootstrap and the module's args ride the query, parsed by the wasm
	// side exactly like argv
	let mut query_args = bootstrap.to_argv()?;
	query_args.extend(args);
	let url = format!("http://127.0.0.1:{port}/{}", args_to_query(&query_args));

	// drive: the console streams live, the verdict lands on `__beet_exit`.
	// `--chrome-args` rides the request (see `RunWasm`), passing extra browser
	// flags through to the session, eg `--enable-unsafe-webgpu --use-angle=gl`
	// (which also lifts the default `--disable-gpu`) so a dom test can exercise
	// a WebGPU-granting chrome.
	let session_opts = NewSessionOptions::default()
		.with_disable_gpu(chrome_args.is_empty())
		.with_extra_args(
			MEDIA_ARGS
				.iter()
				.map(|arg| arg.to_string())
				.chain(chrome_args)
				.collect(),
		);
	let browser =
		DrivenPage::new_with_opts(Client::unique()?, session_opts).await?;
	let console = browser.console().await?;
	browser.navigate(&url).await?;

	let start = Instant::now();
	let code = loop {
		for entry in console.drain() {
			cross_log!("{}", entry.text);
		}
		let exit = browser.evaluate("globalThis.__beet_exit").await?;
		if let Ok(code) = exit.as_i64() {
			break code;
		}
		if start.elapsed() > SUITE_DEADLINE {
			bevybail!(
				"wasm browser module gave no verdict within {SUITE_DEADLINE:?}"
			);
		}
		time_ext::sleep(Duration::from_millis(100)).await;
	};
	// the verdict can race the last console frames over the socket
	time_ext::sleep(Duration::from_millis(200)).await;
	for entry in console.drain() {
		cross_log!("{}", entry.text);
	}
	browser.kill().await?;

	// stop the server: removing the parked `Running` fires its teardown
	cx.world()
		.with(move |world: &mut World| {
			world
				.entity_mut(root)
				.remove_recursive::<Children, Running<Response>>();
		})
		.await;

	if code != 0 {
		bevybail!("wasm browser module exited with {code}");
	}
	Ok(())
}

/// The file of the runner dir `request` names, its page at the root.
async fn serve_file(store: BlobStore, request: Request) -> Response {
	let path = match request.path().is_empty() {
		true => fwd_path!("index.html"),
		false => match FwdPath::new(request.path().join("/")) {
			Ok(path) => path,
			Err(err) => return err.into_response(),
		},
	};
	match store.get_media(&path).await {
		Ok(file) => Response::ok().with_media(file),
		Err(_) => Response::not_found(),
	}
}

/// The runner-provided env the host page serves back to `env_var` probes.
fn env_json() -> String {
	format!(
		"{{\"{}\": \"{}\"}}",
		fs_ext::WORKSPACE_ROOT,
		fs_ext::workspace_root()
			.to_string_lossy()
			.replace('\\', "\\\\")
			.replace('"', "\\\"")
	)
}

/// Runner args to url query params: `--flag[=value]` becomes `flag[=value]`,
/// and a positional name filter becomes `include=<filter>`, since a path
/// segment would itself parse as a positional and filter everything out.
fn args_to_query(args: &[SmolStr]) -> String {
	let pairs = args
		.iter()
		.map(|arg| match arg.strip_prefix("--") {
			Some(flag) => flag.to_string(),
			None => format!("include={arg}"),
		})
		.collect::<Vec<_>>();
	match pairs.is_empty() {
		true => String::new(),
		false => format!("?{}", pairs.join("&")),
	}
}
