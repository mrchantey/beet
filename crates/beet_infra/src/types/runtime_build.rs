//! [`RuntimeBuild`]: the runtimes a package declares, built into it.
use crate::prelude::*;
use beet_core::prelude::*;

/// Builds the runtimes a package declares ([`Runtime`], under its
/// `<Package>`) into the package, each at `runtime/<name>/<platform>/`, at
/// exactly the cargo features its declaration names, default features off:
/// the declaration is the one place a runtime's features are written, and a
/// compile then lists its files.
///
/// A runtime is a build of the binary crate the compiling binary is
/// ([`cargo_package`](Self::cargo_package), `beet-cli`), which is how the
/// compile knows its crates before it is built. A browser runtime is a
/// [`BuildWasm`] under the size profile, a native one a cargo build for the
/// machine running it; another platform's is refused, naming it, since
/// nothing here cross compiles.
///
/// ```no_run
/// # use beet_core::prelude::*;
/// # use beet_infra::prelude::*;
/// # async_ext::block_on(async {
/// let package = AbsPath::new_workspace_rel("examples/ui")?;
/// let runtimes = ExportRuntimes(vec![Runtime {
/// 	name: RuntimeName::parse("beet-ui")?,
/// 	platform: Platform::Browser,
/// 	features: vec!["web_ui".into()],
/// 	crates: default(),
/// }]);
/// RuntimeBuild::default().build(&package, &runtimes).await?;
/// # Ok::<_, BevyError>(())
/// # });
/// ```
#[derive(Debug, Clone, Get, SetWith)]
pub struct RuntimeBuild {
	/// The binary crate each runtime is a build of.
	#[set_with(into)]
	cargo_package: SmolStr,
	/// Its binary target.
	#[set_with(into)]
	bin: SmolStr,
	/// The cargo profile a browser runtime builds under.
	#[set_with(into)]
	wasm_profile: SmolStr,
}

impl Default for RuntimeBuild {
	fn default() -> Self {
		Self {
			cargo_package: "beet-cli".into(),
			bin: "beet".into(),
			wasm_profile: "wasm-release".into(),
		}
	}
}

impl RuntimeBuild {
	/// Build each of `runtimes` into `package`, the package's directory,
	/// answering a line per runtime built.
	///
	/// ## Errors
	/// Errors when a build fails, or a runtime runs on a platform this
	/// machine cannot build for.
	pub async fn build(
		&self,
		package: &AbsPath,
		runtimes: &ExportRuntimes,
	) -> Result<String> {
		let mut built = Vec::new();
		for runtime in &runtimes.0 {
			let dir = package.join(runtime.dir().as_str());
			let features = runtime.features.join(",");
			match runtime.platform {
				Platform::Browser => {
					let report = BuildWasm::default()
						.with_release(true)
						.with_profile(self.wasm_profile.to_string())
						.with_cargo_package(self.cargo_package.to_string())
						.with_bin(self.bin.to_string())
						.with_features(features)
						.with_out(dir.join(Platform::WASM).as_str().to_string())
						.build()
						.await?;
					built.push(format!("{}: {report}", runtime.dir()));
				}
				platform if Some(platform) == Platform::host() => {
					let cargo = CargoBuild::default()
						.with_release(true)
						.with_package(self.cargo_package.clone())
						.with_binary(self.bin.clone())
						.with_no_default_features(true)
						.with_features(runtime.features.clone());
					ChildProcess::new("cargo")
						.with_args(cargo.cargo_args())
						.run_async()
						.await?;
					fs_ext::create_dir_all(&dir)?;
					let main = dir.join(platform.files()[0]);
					fs_ext::copy(cargo.exe_path(), &main)?;
					built.push(format!("{}: {main}", runtime.dir()));
				}
				platform => bevybail!(
					"the runtime `{}` runs on `{platform}` ({}), which this \
					 machine cannot build: build it on one",
					runtime.name,
					platform.triple()
				),
			}
		}
		built.join("\n").xok()
	}
}
