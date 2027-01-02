use beet::prelude::*;
use std::fmt;
use std::path::Path;
use std::path::PathBuf;
use std::str::FromStr;

/// The bundled Deno wasm runner script, written alongside the `wasm-bindgen`
/// output so its relative `./bindgen.js` import resolves.
const DENO_TS: &str = include_str!("deno.ts");

/// The host `beet run-wasm` executes a wasm module in.
///
/// ## Example
///
/// ```
/// # use beet::prelude::*;
/// # use beet_cli::prelude::*;
/// let host: WasmHost = "browser".parse().unwrap();
/// host.xpect_eq(WasmHost::Browser);
/// ```
#[derive(Debug, Default, Copy, Clone, PartialEq, Eq)]
pub enum WasmHost {
	/// The bundled deno runner: a js runtime with fs access and no dom.
	#[default]
	Deno,
	/// A headless browser driven through the webdriver: the host for
	/// `#[beet_core::test(browser)]` dom suites.
	Browser,
}

impl WasmHost {
	/// The selected host: `wasm_host` (the `--wasm-host` param) else
	/// `BEET_WASM_HOST`, the only channel cargo leaves open to a configured
	/// `runner` (see the justfile's browser test recipe), else `deno`.
	fn resolve(wasm_host: Option<SmolStr>) -> Result<Self> {
		wasm_host
			.or_else(|| env_ext::var("BEET_WASM_HOST").ok())
			.map(|host| host.parse::<Self>())
			.transpose()?
			.unwrap_or_default()
			.xok()
	}
}

impl FromStr for WasmHost {
	type Err = BevyError;
	fn from_str(value: &str) -> Result<Self> {
		match value.to_lowercase().as_str() {
			"deno" => Ok(WasmHost::Deno),
			"browser" => Ok(WasmHost::Browser),
			other => bevybail!(
				"invalid --wasm-host `{other}`, expected `deno` or `browser`"
			),
		}
	}
}

impl RunWasm {
	/// The browser host's extra chromium flags, each `--chrome-args` value
	/// split on whitespace so one flag can carry several.
	fn chrome_flags(chrome_args: Vec<String>) -> Vec<String> {
		chrome_args
			.iter()
			.flat_map(|value| value.split_whitespace())
			.map(str::to_string)
			.collect()
	}
}

impl fmt::Display for WasmHost {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		match self {
			WasmHost::Deno => write!(f, "deno"),
			WasmHost::Browser => write!(f, "browser"),
		}
	}
}

/// Runs a `wasm32-unknown-unknown` binary via `wasm-bindgen` + the bundled Deno
/// runner, or with `BEET_WASM_HOST=browser` via a headless chromium (see
/// `run_wasm_browser.rs`, the host for `#[beet_core::test(browser)]` dom
/// tests). Wire it up as the cargo runner:
///
/// ```toml
/// # .cargo/config.toml
/// [target.wasm32-unknown-unknown]
/// runner = "beet run-wasm --"
/// ```
///
/// Everything after the `--` is the module's, as `secrets/exec` takes the
/// command it runs, and this runner's own flags come before it, ie
/// `beet run-wasm --wasm-host=browser -- app.wasm --nocapture`: so an `--entry`
/// there is the module's launch and never this process's. The module's launch
/// knobs ([`BootstrapConfig::from_nested_args`]) are delivered through
/// [`ChildProcess::with_bootstrap`], and the rest as written.
#[action(exchange)]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn RunWasm(
	/// The host to execute the module in: `deno` (default) or `browser`. Also
	/// read from `BEET_WASM_HOST`.
	#[param]
	wasm_host: Option<SmolStr>,
	/// Extra flags for the browser host's chromium session, eg
	/// `--chrome-args='--enable-unsafe-webgpu --use-angle=gl'`. Repeatable, and
	/// ignored by the deno host.
	#[param]
	chrome_args: Vec<String>,
	/// The `.wasm` binary and its own arguments, everything after `--`.
	#[param]
	nested_args: Vec<SmolStr>,
	cx: ActionContext<RequestParts>,
) -> Result<Response> {
	let mut nested_args = nested_args.into_iter();
	let exe_path = nested_args.next().ok_or_else(|| {
		HttpError::bad_request(
			"a module is required after `--`, ie `run-wasm -- app.wasm`, so \
			 cargo's runner is `beet run-wasm --`",
		)
	})?;
	let (bootstrap, args) = BootstrapConfig::from_nested_args(nested_args)?;
	let host = WasmHost::resolve(wasm_host)?;

	let runner_dir = bindgen_wasm(Path::new(exe_path.as_str())).await?;
	// `--wasm-host=browser` / `BEET_WASM_HOST=browser`: serve the bindgen
	// output and run the module in a headless browser instead of deno, the
	// host for `#[beet_core::test(browser)]` dom suites
	if host == WasmHost::Browser {
		super::run_wasm_browser::run(
			&cx,
			&runner_dir,
			&bootstrap,
			args,
			RunWasm::chrome_flags(chrome_args),
		)
		.await?;
		return Response::ok().xok();
	}
	run_deno(&runner_dir, &bootstrap, args).await?;
	// the module's output already streamed via inherited stdio, so the runner's own
	// response carries no body, only a success status.
	Response::ok().xok()
}

/// The directory the runner artifacts (`bindgen*.js`, `deno.ts`) are written to.
fn runner_dir() -> PathBuf {
	fs_ext::workspace_root().join("target/wasm-runner")
}

/// Runs `wasm-bindgen`, returning the runner dir holding `bindgen*.js` +
/// `*_bg.wasm`, the input both hosts serve or import.
async fn bindgen_wasm(exe_path: &Path) -> Result<PathBuf> {
	if !fs_ext::exists(exe_path)? {
		bevybail!("wasm binary does not exist: {}", exe_path.display());
	}
	let runner_dir = runner_dir();
	ChildProcess::new("wasm-bindgen")
		.with_args([
			"--out-dir".to_string(),
			runner_dir.to_string_lossy().to_string(),
			"--out-name".to_string(),
			"bindgen".to_string(),
			"--target".to_string(),
			"web".to_string(),
			"--no-typescript".to_string(),
			exe_path.to_string_lossy().to_string(),
		])
		.run_async()
		.await?;
	Ok(runner_dir)
}

/// Writes the bundled Deno runner beside the bindgen output and executes the
/// module, forwarding `args` and inheriting stdio so the module's output
/// streams live.
///
/// The module's own [`BootstrapConfig`] is delivered explicitly through
/// [`ChildProcess::with_bootstrap`], which also scrubs the runner's inherited
/// `BEET_*` env: beet spawning beet never passes config ambiently, so a wasm test
/// isolate cannot pick up the host's stage, store or ports by accident.
async fn run_deno(
	runner_dir: &Path,
	bootstrap: &BootstrapConfig,
	args: Vec<SmolStr>,
) -> Result {
	assert_deno_installed().await?;
	let status = deno_process(runner_dir, bootstrap, args)
		.await?
		.spawn()?
		.status()
		.await?;
	if !status.success() {
		bevybail!("wasm module exited with {status}");
	}
	Ok(())
}

/// The process [`run_deno`] runs, its runner written beside the bindgen output.
async fn deno_process(
	runner_dir: &Path,
	bootstrap: &BootstrapConfig,
	args: Vec<SmolStr>,
) -> Result<ChildProcess> {
	fs_ext::create_dir_all_async(&runner_dir).await?;
	fs_ext::write_async(runner_dir.join("deno.ts"), DENO_TS).await?;

	// deno run <runner> <args>, inheriting stdio so the module's output
	// (test results, panics, logs) streams to the terminal live and its exit
	// code propagates — essential for a cargo runner.
	let deno_args = vec![
		"--allow-read".to_string(),
		// `FsStore` is cross-platform and writes through the runner's fs globals
		// (`Deno.writeFileSync`/`Deno.mkdirSync`), so its `insert`/`store_create`
		// need write access under the runner.
		"--allow-write".to_string(),
		"--allow-net".to_string(),
		"--allow-env".to_string(),
		// a worker ends the process by a signal where a test never gives the
		// thread back, the one way deno has, and the module has no binding to
		"--allow-run".to_string(),
		// the `Script` worker backend spawns each eval in a `permissions: "none"`
		// Worker, which deno still gates behind this flag. Without it the
		// permission descriptor is rejected and the isolate would inherit the
		// runner's own (wide) authority, so the backend refuses to run rather
		// than silently downgrading.
		"--unstable-worker-options".to_string(),
		runner_dir.join("deno.ts").to_string_lossy().to_string(),
	];
	let mut deno = ChildProcess::new("deno")
		.with_envs([(
			fs_ext::WORKSPACE_ROOT,
			fs_ext::workspace_root().to_string_lossy().to_string(),
		)])
		.with_args(deno_args)
		.with_bootstrap(bootstrap)?;
	// after the config, since the module's args may end in a `--` tail
	for arg in args {
		deno = deno.with_arg(arg);
	}
	deno.xok()
}

/// Errors with install instructions if Deno is not available.
async fn assert_deno_installed() -> Result {
	let installed = ChildProcess::new("deno")
		.with_args(["--version"])
		.run_async()
		.await
		.is_ok();
	if !installed {
		bevybail!(
			"
🦖 Beet uses Deno for the wasm runner 🦖

Install Deno via:
shell:      curl -fsSL https://deno.land/install.sh | sh
powershell: irm https://deno.land/install.ps1 | iex
website:    https://docs.deno.com/runtime/getting_started/installation/
"
		);
	}
	Ok(())
}

#[cfg(test)]
mod test {
	use super::*;

	/// A module whose test never gives the thread back is ended by its host,
	/// which has its name from it.
	#[beet::test]
	async fn ends_a_module_that_is_stuck() {
		let dir = TempDir::new().unwrap();
		fs_ext::write(
			dir.path().join("bindgen.js"),
			r#"
export default async () => {};
export async function test_start() {
	globalThis.watch_turn("loops_forever", 300);
	while (true) {}
}"#,
		)
		.unwrap();
		let output = deno_process(dir.path(), &default(), default())
			.await
			.unwrap()
			.run_async_unchecked()
			.await
			.unwrap();
		output.status.success().xpect_false();
		String::from_utf8_lossy(&output.stderr)
			.xpect_contains("never gave the thread back")
			.xpect_contains("loops_forever");
	}
}
