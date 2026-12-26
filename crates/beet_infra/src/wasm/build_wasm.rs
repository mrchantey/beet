use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// Settings for the [`BuildWasmAction`] on this entity (its defaults when
/// absent), surfaced in `--help`. Request params apply over these
/// field-by-field, so a preset still yields to an explicit `--features` per
/// call. Two presets are two named routes:
///
/// ```bsx
/// <Route path="build-wasm" {BuildWasm}/>
/// <Route path="build-app" {BuildWasm{cargo_package:"beet-cli", features:"web", out:"app.wasm"}}/>
/// ```
///
/// A hand-written pair rather than a `#[field]` action: these are a PATCH BASE
/// the request writes over through reflect, not values bound once per call, so
/// the action needs the whole struct rather than its fields.
#[derive(Debug, Clone, Default, Get, SetWith, Component, Reflect)]
#[reflect(Component, Default)]
#[require(BuildWasmAction)]
pub struct BuildWasm {
	/// Build in release mode and optimize the artifact with `wasm-opt -Oz`.
	release: bool,
	/// A named cargo profile in place of `release`, the artifact optimized
	/// the same way, ie the workspace's size profile `wasm-release`, which
	/// builds a browser binary at well under half the size.
	#[set_with(unwrap_option)]
	profile: Option<String>,
	/// The cargo package to build (`--cargo-package`), apart from the launch's
	/// `--package`. Omit to build the current directory's crate, a
	/// non-workspace `main.bsx` wasm build.
	#[set_with(unwrap_option)]
	cargo_package: Option<String>,
	/// The cargo workspace it builds in, absolute or from this one's root, ie
	/// `../beet`, for a package whose own checkout holds no beet crates. Omit
	/// for this one.
	#[set_with(unwrap_option)]
	workspace_dir: Option<String>,
	/// The binary target to build (`--bin`).
	#[set_with(unwrap_option)]
	bin: Option<String>,
	/// The example target to build, ie `--example example_scene`, overriding
	/// `bin`.
	#[set_with(unwrap_option)]
	example: Option<String>,
	/// Comma-separated features to activate (`--features`).
	#[set_with(unwrap_option)]
	features: Option<String>,
	/// Activate all features (`--all-features`), overriding `features`.
	all_features: bool,
	/// Also activate the crate's `default` feature. Off by default, so the build is
	/// `--no-default-features` like the wasm-safe `web`/`cloudflare` targets.
	default_features: bool,
	/// The output `.wasm` path (required); the sibling `.js` is written alongside
	/// it. The `wasm-bindgen` `<name>_bg.wasm`/`<name>.js` pair is renamed to these
	/// exact names, eg `--out=dist/wasm/min.wasm` yields `min.wasm` + `min.js`.
	#[set_with(unwrap_option)]
	out: Option<String>,
}

/// Compiles a package to wasm and prepares it for the browser.
///
/// Target-agnostic: the invoking entry (a `main.bsx`, a justfile recipe)
/// supplies the cargo package, features and `--out` path through
/// [`BuildWasm`] presets and/or request params, so nothing here defaults to a
/// beet binary.
/// With no `--cargo-package` it builds the current directory's crate (a
/// non-workspace `main.bsx` build).
///
/// Runs [`BuildWasm::build`], answering with the artifact size raw and
/// brotli-compressed, the latter what a static host sends.
#[action(exchange)]
#[derive(Component, Reflect)]
#[reflect(Component)]
#[component(on_add = RouteParams::declare::<Self, BuildWasm>)]
pub async fn BuildWasmAction(cx: ActionContext<Request>) -> Result<String> {
	// markup-declared defaults on this entity, request params applying over them
	let mut params = cx
		.caller
		.get_cloned::<BuildWasm>()
		.await
		.unwrap_or_default();
	cx.input.apply_params(&mut params)?;
	params.build().await?.to_string().xok()
}

/// The size of a built wasm module.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WasmSize {
	/// The module's file name.
	pub name: String,
	/// Its bytes.
	pub raw: usize,
	/// Its bytes brotli-compressed, as a static host sends it.
	pub brotli: usize,
}

impl core::fmt::Display for WasmSize {
	fn fmt(&self, fmt: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		write!(
			fmt,
			"🌱 wasm size: {} KB raw, {} KB brotli ({})",
			self.raw / 1024,
			self.brotli / 1024,
			self.name
		)
	}
}

impl BuildWasm {
	/// The wasm features rustc's `wasm32-unknown-unknown` target enables,
	/// which `wasm-opt` otherwise reads from a section a stripped build drops.
	const WASM_FEATURES: [&'static str; 6] = [
		"--enable-bulk-memory",
		"--enable-multivalue",
		"--enable-mutable-globals",
		"--enable-nontrapping-float-to-int",
		"--enable-reference-types",
		"--enable-sign-ext",
	];

	/// Run the build these settings describe, returning the module's size.
	///
	/// Runs `cargo build --target wasm32-unknown-unknown` (`--no-default-features`
	/// plus the selected features), then `wasm-bindgen --target web`, then for
	/// an optimized build (`release` or a `profile`) `wasm-opt -Oz`, and finally renames the `<name>_bg.wasm`/`<name>.js`
	/// pair to the exact [`out`](Self::out) names (patching the glue's wasm URL to
	/// match). A relative `out` resolves against the cwd.
	pub async fn build(&self) -> Result<WasmSize> {
		let cargo = self.cargo();
		// the requested artifact names, parsed from the required `--out`: the
		// `.wasm` file, its `.js` sibling, and the interim `wasm-bindgen`
		// `<stem>_bg.wasm`.
		let out_raw = self.out.as_deref().ok_or_else(|| {
			bevyhow!("--out is required, eg --out=target/wasm/beet-min.wasm")
		})?;
		let out_path = std::path::Path::new(out_raw);
		let stem = out_path
			.file_stem()
			.and_then(|stem| stem.to_str())
			.ok_or_else(|| bevyhow!("--out `{out_raw}` has no file stem"))?
			.to_string();
		let wasm_name = out_path
			.file_name()
			.and_then(|name| name.to_str())
			.ok_or_else(|| bevyhow!("--out `{out_raw}` has no file name"))?
			.to_string();
		let dir_raw = out_path
			.parent()
			.map(|dir| dir.to_string_lossy().to_string())
			.unwrap_or_default();
		let out_dir = AbsPath::new(&dir_raw)
			.unwrap_or_else(|_| AbsPath::new_unchecked(&dir_raw));
		let bindgen_wasm = out_dir.join(format!("{stem}_bg.wasm"));
		let out_wasm = out_dir.join(&wasm_name);
		let out_js = out_dir.join(format!("{stem}.js"));

		// 1. cargo build
		cargo.run().await?;

		// 2. wasm-bindgen → <out_dir>/<stem>_bg.wasm + <out_dir>/<stem>.js
		fs_ext::create_dir_all(&out_dir)?;
		ChildProcess::new("wasm-bindgen")
			.with_args([
				"--out-dir".to_string(),
				out_dir.as_str().to_string(),
				"--out-name".to_string(),
				stem.clone(),
				"--target".to_string(),
				"web".to_string(),
				"--no-typescript".to_string(),
				cargo.exe_path().to_string_lossy().to_string(),
			])
			.run_async()
			.await?;

		// 3. wasm-opt (optimized builds only), in place over the bindgen
		// output, told the features a stripped build no longer declares, and
		// kept by the module it optimized, so the same build optimizes once
		if cargo.release || cargo.profile.is_some() {
			let digest =
				digest_ext::hex::<sha2::Sha256>(&fs_ext::read(&bindgen_wasm)?);
			let cached = cargo
				.target_dir()
				.join("wasm-opt")
				.join(format!("{digest}.wasm"));
			match fs_ext::exists(&cached)? {
				true => fs_ext::write(&bindgen_wasm, fs_ext::read(&cached)?)?,
				false => {
					ChildProcess::new("wasm-opt")
						.with_args(
							["-Oz"]
								.into_iter()
								.chain(Self::WASM_FEATURES)
								.map(str::to_string)
								.chain([
									"--output".to_string(),
									bindgen_wasm.as_str().to_string(),
									bindgen_wasm.as_str().to_string(),
								]),
						)
						.run_async()
						.await?;
					fs_ext::write(&cached, fs_ext::read(&bindgen_wasm)?)?;
				}
			}
		}

		// 4. rename `<stem>_bg.wasm` → the requested `.wasm` and patch the glue's
		// `new URL('<stem>_bg.wasm', import.meta.url)` reference to match, so the
		// `<name>.wasm`/`<name>.js` pair is self-consistent for a static load.
		if bindgen_wasm != out_wasm {
			fs_ext::write(&out_wasm, fs_ext::read(&bindgen_wasm)?)?;
			fs_ext::remove(&bindgen_wasm)?;
			let glue = fs_ext::read_to_string(&out_js)?
				.replace(&format!("{stem}_bg.wasm"), &wasm_name);
			fs_ext::write(&out_js, glue)?;
		}

		// 5. the report: the artifact raw and as the wire carries it. Compressing
		// the larger artifacts takes seconds, so it runs off the executor.
		let raw = fs_ext::read(&out_wasm)?;
		let size = WasmSize {
			name: wasm_name,
			raw: raw.len(),
			brotli: blocking::unblock(move || brotli_size(&raw)).await?,
		};
		info!("{size}");
		size.xok()
	}

	/// The cargo build these settings describe.
	fn cargo(&self) -> CargoBuild {
		let mut cargo = CargoBuild::default()
			.with_release(self.release)
			.with_target(BuildTarget::Wasm)
			.with_no_default_features(!self.default_features)
			.with_all_features(self.all_features);
		cargo.profile = self.profile.as_deref().map(SmolStr::from);
		cargo.workspace_dir = self
			.workspace_dir
			.as_ref()
			.map(|dir| AbsPath::from_workspace(&SmolPath::new(dir)));
		// no `--cargo-package` builds the current directory's crate (a non-workspace build).
		if let Some(package) = &self.cargo_package {
			cargo = cargo.with_package(package.as_str());
		}
		if !self.all_features
			&& let Some(features) = &self.features
		{
			cargo = cargo.with_features(
				features
					.split(',')
					.filter(|feature| !feature.is_empty())
					.map(SmolStr::from)
					.collect(),
			);
		}
		// an `--example` target overrides `--bin`
		match (&self.example, &self.bin) {
			(Some(example), _) => cargo.with_example(example.as_str()),
			(None, Some(bin)) => cargo.with_binary(bin.as_str()),
			(None, None) => cargo,
		}
	}
}

/// The size of `bytes` brotli-compressed at the quality and window a static
/// host precompresses with (`brotli -q 11`, a 4 MB window), so the number is
/// the one a browser downloads.
fn brotli_size(bytes: &[u8]) -> Result<usize> {
	let params = brotli::enc::BrotliEncoderParams {
		quality: 11,
		lgwin: 22,
		..Default::default()
	};
	let mut compressed = Vec::new();
	brotli::BrotliCompress(&mut &bytes[..], &mut compressed, &params)?;
	compressed.len().xok()
}

#[cfg(test)]
mod tests {
	use super::*;
	use beet_router::prelude::*;

	#[beet_core::test]
	fn brotli_size_shrinks_redundant_bytes() {
		let bytes = vec![0u8; 1 << 20];
		brotli_size(&bytes).unwrap().xpect_less_than(1024);
		brotli_size(&[]).unwrap().xpect_less_than(8);
	}

	/// Two presets mount as two named routes, each keeping its own settings.
	#[beet_core::test]
	fn two_presets_mount_at_two_paths() {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let root = world
			.spawn((Router, children![
				route::new("build-wasm", BuildWasm::default()),
				route::new(
					"build-app",
					BuildWasm::default().with_out("app.wasm")
				),
			]))
			.flush();
		let tree = RouteTree::of(&world, root).unwrap();
		let out = |path: &str| {
			let route = tree.find(&[path]).unwrap().entity;
			world.get::<BuildWasm>(route).unwrap().out().clone()
		};
		out("build-wasm").xpect_none();
		out("build-app").xpect_eq(Some("app.wasm".to_string()));
	}

	/// A package beside the checkout holding beet builds its browser runtime
	/// there.
	#[beet_core::test]
	fn builds_in_another_checkout() {
		let build = BuildWasm::default().with_cargo_package("beet-cli");
		build.cargo().workspace_dir.xpect_none();
		build
			.with_workspace_dir("../beet")
			.cargo()
			.workspace_dir
			.unwrap()
			.xpect_eq(AbsPath::from_workspace(&SmolPath::new("../beet")));
	}

	/// The author hook declares [`BuildWasm`] on its route, under names no
	/// launch knob takes, since the launch strips those before any route.
	#[beet_core::test]
	fn declares_its_settings() {
		let mut world = World::new();
		let entity = world.spawn(BuildWasm::default()).flush();
		let pattern = world
			.with_state::<ParamsQuery, _>(|query| query.of(entity))
			.unwrap();
		pattern.declares_flag("features").xpect_true();
		pattern.declares_flag("out").xpect_true();
	}
}
