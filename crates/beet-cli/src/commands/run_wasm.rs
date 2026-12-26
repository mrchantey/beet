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
	/// Whether `args` hands a module to this command, whatever path the entry
	/// mounts it at: a `.wasm` binary after the command's own name. The runner
	/// hosts the module in a child runtime, so the `--entry`/`--package` there
	/// belong to the module rather than to this process: the binary declares
	/// this as its [`ArgvPassthrough`] so the entry loader leaves them alone.
	pub fn hosts_module(args: &CliArgs) -> bool {
		Self::module_index(&args.path).is_some_and(|index| index > 0)
	}

	/// The segment ending the module's path, those after it being the
	/// module's own positionals.
	fn module_index(segments: &[SmolStr]) -> Option<usize> {
		segments
			.iter()
			.position(|segment| segment.ends_with(".wasm"))
	}

	/// The browser host's extra chromium flags, each `--chrome-args` value
	/// split on whitespace so one flag can carry several.
	fn chrome_flags(chrome_args: Vec<String>) -> Vec<String> {
		chrome_args
			.iter()
			.flat_map(|value| value.split_whitespace())
			.map(str::to_string)
			.collect()
	}

	/// The module's argv: every param `pattern` does not declare (the runner's
	/// own `--wasm-host`/`--chrome-args`, an inherited `--help` and the like),
	/// in order as written, then the `trailing` positionals (eg a libtest
	/// filter). Every launch knob is dropped in either spelling: a launch only
	/// one never reaches the request, and a request rank one (`--port`)
	/// reaches the module through its delivered config rather than twice.
	fn module_args(
		any: &AnyParams,
		pattern: &ParamsPattern,
		trailing: &[SmolStr],
	) -> Vec<String> {
		let mut params = any.undeclared(pattern);
		params.retain(|entry| !BootstrapConfig::is_knob(&entry.key));
		let mut args = CliArgs {
			path: default(),
			params,
		}
		.into_args();
		args.extend(trailing.iter().map(ToString::to_string));
		args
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
/// runner = "beet run-wasm"
/// ```
///
/// Its positionals are the binary path, absolute as cargo passes it, then the
/// module's own, and it takes any param ([`AnyParams`]): a param its route does not declare
/// belongs to the module, ie the test runner's `--nocapture`, so a strict CLI
/// refuses none. The module's launch knobs are this process's own
/// [`BootstrapConfig`], delivered through [`ChildProcess::with_bootstrap`]
/// rather than forwarded as flags.
#[action(exchange)]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn RunWasm(
	/// The `.wasm` binary's path, then the module's positional args, ie the
	/// test filter cargo appends. Named for this command, since every other
	/// param it is given is the module's own.
	#[param(path)]
	run_wasm_args: Vec<SmolStr>,
	/// The host to execute the module in: `deno` (default) or `browser`. Also
	/// read from `BEET_WASM_HOST`.
	#[param]
	wasm_host: Option<SmolStr>,
	/// Extra flags for the browser host's chromium session, eg
	/// `--chrome-args='--enable-unsafe-webgpu --use-angle=gl'`. Repeatable, and
	/// ignored by the deno host.
	#[param]
	chrome_args: Vec<String>,
	any: AnyParams,
	cx: ActionContext<RequestParts>,
) -> Result<Response> {
	// the binary path ends at the `.wasm` segment; segments after it are positional
	// module args (the filter), so the path is not over-joined into them.
	let wasm_idx = RunWasm::module_index(&run_wasm_args).ok_or_else(|| {
		HttpError::bad_request(
			"name the module to run, a path ending in `.wasm`, then its args",
		)
	})?;
	let exe_path = run_wasm_args[..=wasm_idx].join("/");
	let trailing = &run_wasm_args[wasm_idx + 1..];

	let pattern = cx
		.caller
		.with_state::<ParamsQuery, _>(|entity, query| query.of(entity))
		.await??;
	let forwarded = RunWasm::module_args(&any, &pattern, trailing);
	let bootstrap = BootstrapConfig::get();
	let host = WasmHost::resolve(wasm_host)?;

	let runner_dir = bindgen_wasm(Path::new(&exe_path)).await?;
	// `--wasm-host=browser` / `BEET_WASM_HOST=browser`: serve the bindgen
	// output and run the module in a headless browser instead of deno, the
	// host for `#[beet_core::test(browser)]` dom suites
	if host == WasmHost::Browser {
		super::run_wasm_browser::run(
			&cx,
			&runner_dir,
			bootstrap,
			forwarded,
			RunWasm::chrome_flags(chrome_args),
		)
		.await?;
		return Response::ok().xok();
	}
	run_deno(&runner_dir, bootstrap, forwarded).await?;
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
	args: Vec<String>,
) -> Result {
	// write the bundled Deno runner next to the bindgen output
	assert_deno_installed().await?;
	fs_ext::create_dir_all_async(&runner_dir).await?;
	fs_ext::write_async(runner_dir.join("deno.ts"), DENO_TS).await?;

	// 4. deno run <runner> <args>, inheriting stdio so the module's output
	// (test results, panics, logs) streams to the terminal live and its exit
	// code propagates — essential for a cargo runner.
	let mut deno_args = vec![
		"--allow-read".to_string(),
		// `FsStore` is cross-platform and writes through the runner's fs globals
		// (`Deno.writeFileSync`/`Deno.mkdirSync`), so its `insert`/`store_create`
		// need write access under the runner.
		"--allow-write".to_string(),
		"--allow-net".to_string(),
		"--allow-env".to_string(),
		// the `Script` worker backend spawns each eval in a `permissions: "none"`
		// Worker, which deno still gates behind this flag. Without it the
		// permission descriptor is rejected and the isolate would inherit the
		// runner's own (wide) authority, so the backend refuses to run rather
		// than silently downgrading.
		"--unstable-worker-options".to_string(),
		runner_dir.join("deno.ts").to_string_lossy().to_string(),
	];
	deno_args.extend(args);
	let status = ChildProcess::new("deno")
		.with_envs([(
			fs_ext::WORKSPACE_ROOT,
			fs_ext::workspace_root().to_string_lossy().to_string(),
		)])
		.with_args(deno_args)
		// appended last, so the config lands among the module's own args
		.with_bootstrap(bootstrap)?
		.spawn()?
		.status()
		.await?;
	if !status.success() {
		bevybail!("wasm module exited with {status}");
	}
	Ok(())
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

	/// The runner's argv is the module's wherever the entry mounts the
	/// command, and any other command's is this process's own.
	#[beet::test]
	fn hosts_a_module_at_any_mount() {
		for (args, hosts) in [
			("run-wasm /tmp/module.wasm --entry=main.bsx", true),
			(
				"tools/wasm run target/module.wasm filter --package=fs",
				true,
			),
			("serve --entry=main.bsx", false),
			("run-wasm", false),
			("", false),
		] {
			RunWasm::hosts_module(&CliArgs::parse(args)).xpect_eq(hosts);
		}
	}

	/// The module receives only what the route does not declare, in the
	/// order written: the runner's own flags and the launch knobs stay
	/// behind, its path capture is no param at all, and the test-runner flags
	/// and the trailing filter go through. `--exact filter` is the flag and
	/// the positional, never a flag swallowing its filter.
	#[beet::test]
	fn forwards_only_the_modules_args() {
		let mut world = crate::commands::render_world();
		let entity = world.spawn(RunWasm).flush();
		let pattern = world
			.with_state::<ParamsQuery, _>(|query| query.of(entity))
			.unwrap();
		let mut parts = RequestParts::from(CliArgs::parse(
			"run-wasm /tmp/module.wasm --nocapture --wasm-host=deno \
			 --chrome-args=--headless --port=8 --exact --test-threads=1",
		));
		let mut captures = PathCaptures::new();
		captures.push("run-wasm-args", ["tmp".into(), "module.wasm".into()]);
		parts.set_captures(captures);
		RunWasm::module_args(&AnyParams::from(&parts), &pattern, &[
			"example_filter".into(),
		])
		.xpect_eq(vec![
			"--nocapture".to_string(),
			"--exact".into(),
			"--test-threads=1".into(),
			"example_filter".into(),
		]);
	}
}
