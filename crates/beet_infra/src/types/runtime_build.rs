//! [`RuntimeBuild`]: the runtimes a package declares, built into it.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_ui::prelude::ThinWebRuntime;

/// Builds the runtimes a package declares ([`Runtime`], under its
/// `<Package>`) into the package, each at `runtime/<name>/<platform>/`, at
/// exactly the cargo features its declaration names, default features off, or
/// those its documents need where it names none: the declaration is the one
/// place a runtime's features are written, and a compile then lists its files.
///
/// A runtime is a build of the binary crate the compiling binary is
/// ([`cargo_package`](Self::cargo_package), `beet-cli`), which is how the
/// compile knows its crates before it is built. A browser runtime is a
/// [`BuildWasm`] under the size profile, a native one a cargo build for its
/// platform, cross compiled where that is not this machine's
/// ([`NativeRuntime`]), and a thin web one the script this binary holds
/// ([`ThinWebRuntime`]), with no cargo in it; bare metal is refused, naming
/// it.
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
/// 	size_budget_kib: None,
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
	/// The cargo profile a native runtime builds under, one its workspace
	/// declares, ie for a smaller binary than `release`.
	#[set_with(into)]
	native_profile: SmolStr,
	/// The cargo workspace a native runtime builds in, for a package whose
	/// own checkout holds no beet crates; the current one when `None`.
	#[set_with(unwrap_option)]
	workspace_dir: Option<AbsPath>,
	/// The root of the system a native runtime will run on, whose C
	/// libraries it links ([`CargoBuild::sysroot`]).
	#[set_with(unwrap_option)]
	sysroot: Option<AbsPath>,
}

impl Default for RuntimeBuild {
	fn default() -> Self {
		Self {
			cargo_package: "beet-cli".into(),
			bin: "beet".into(),
			wasm_profile: "wasm-release".into(),
			native_profile: "release".into(),
			workspace_dir: None,
			sysroot: None,
		}
	}
}

impl RuntimeBuild {
	/// The runtimes the package in `dir` declares whose platform `keep`
	/// keeps, the one named `runtime` alone where one is named, read off its
	/// entry (`entry` within `dir`, its one entry when absent), each at the
	/// features it builds with ([`PackageCompiler::buildable_runtimes`]).
	///
	/// ## Errors
	/// Errors when no entry is found, or none of its runtimes is kept.
	#[cfg(feature = "deploy")]
	pub async fn declared(
		world: &AsyncWorld,
		dir: &AbsPath,
		entry: Option<&str>,
		runtime: Option<&RuntimeName>,
		keep: impl Fn(Platform) -> bool,
	) -> Result<ExportRuntimes> {
		use beet_net::prelude::*;
		use beet_scene::prelude::*;
		let source = BlobStore::new(FsStore::new(dir.clone()));
		let parsers =
			world.with(|world: &mut World| DocParsers::of(world)).await;
		let entry = FwdPath::new(entry.unwrap_or_default())?;
		let (_, mut runtimes) =
			PackageCompiler::buildable_runtimes(&parsers, &source, &entry)
				.await?;
		runtimes.0.retain(|declared| {
			keep(declared.platform)
				&& runtime.is_none_or(|name| &declared.name == name)
		});
		if runtimes.0.is_empty() {
			bevybail!(
				"`{dir}` declares no {} runtime{} to build",
				match keep(Platform::Browser) {
					true => "web",
					false => "native",
				},
				runtime
					.map(|name| format!(" named `{name}`"))
					.unwrap_or_default()
			);
		}
		runtimes.xok()
	}

	/// The build of the native runtime the package in `dir` declares for
	/// `platform`, the one named `runtime` where one is named, refused where
	/// it was not built: what a step shipping it reads after the
	/// [`NativeRuntime`] that built it.
	///
	/// ## Errors
	/// Errors when the package declares no such runtime or it is not built.
	#[cfg(feature = "deploy")]
	pub async fn built(
		world: &AsyncWorld,
		dir: &AbsPath,
		platform: Platform,
		runtime: Option<&RuntimeName>,
	) -> Result<AbsPath> {
		let runtimes = Self::declared(world, dir, None, runtime, |found| {
			found == platform
		})
		.await?;
		let [declared] = runtimes.0.as_slice() else {
			bevybail!(
				"`{dir}` declares several `{platform}` runtimes: name the one \
				 to ship"
			);
		};
		let main = dir.join(declared.files()[0].as_str());
		if !fs_ext::exists(&main)? {
			bevybail!(
				"`{main}` is not built: declare a `<NativeRuntime package=\"..\"/>` \
				 before this step"
			);
		}
		main.xok()
	}

	/// Build each of `runtimes` into `package`, the package's directory,
	/// answering a line per runtime built.
	///
	/// ## Errors
	/// Errors when a build fails or is over its runtime's
	/// [budget](Runtime::size_budget_kib), or a runtime runs on a platform nothing
	/// here builds, bare metal.
	pub async fn build(
		&self,
		package: &AbsPath,
		runtimes: &ExportRuntimes,
	) -> Result<String> {
		let mut built = Vec::new();
		for runtime in &runtimes.0 {
			let dir = package.join(runtime.folder().as_str());
			let features = runtime.features.join(",");
			info!("building `{}` with {features}", runtime.folder());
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
					runtime.check_budget(report.brotli)?;
					built.push(format!("{}: {report}", runtime.folder()));
				}
				Platform::ThinWebRuntime => {
					let main = dir.join(Platform::JS);
					let body = ThinWebRuntime::body();
					runtime.check_budget(body.len())?;
					fs_ext::write(&main, body)?;
					built.push(format!("{}: {main}", runtime.folder()));
				}
				platform if platform.is_native() => {
					let cargo = self.native(platform, &runtime.features);
					cargo.run().await?;
					fs_ext::create_dir_all(&dir)?;
					let main = dir.join(platform.files()[0]);
					fs_ext::copy(cargo.exe_path(), &main)?;
					runtime.check_budget(fs_ext::read(&main)?.len())?;
					built.push(format!("{}: {main}", runtime.folder()));
				}
				platform => bevybail!(
					"the runtime `{}` runs on `{platform}`, which nothing here \
					 builds: build it with its own toolchain",
					runtime.name
				),
			}
		}
		built.join("\n").xok()
	}

	/// The cargo build of a native runtime for `platform`: this machine's own
	/// target where it is the platform and no Linux, else a cross build
	/// through `cargo-zigbuild`, which links a Linux binary against an older
	/// glibc than the machine building it has, so it runs on a deployed box.
	fn native(&self, platform: Platform, features: &[SmolStr]) -> CargoBuild {
		let target = match (Platform::host() == Some(platform), platform) {
			(_, Platform::LinuxX64 | Platform::LinuxArm64) => {
				BuildTarget::Zigbuild(platform)
			}
			(true, _) => BuildTarget::Native,
			(false, _) => BuildTarget::Cross(platform),
		};
		let build = CargoBuild::default()
			.with_profile(self.native_profile.clone())
			.with_target(target)
			.with_package(self.cargo_package.clone())
			.with_binary(self.bin.clone())
			.with_no_default_features(true)
			.with_features(features.to_vec());
		CargoBuild {
			workspace_dir: self.workspace_dir.clone(),
			sysroot: self.sysroot.clone(),
			..build
		}
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_ui::prelude::ThinWebRuntime;

	/// A Linux runtime is always cross linked through zigbuild, wherever it
	/// is built, so a box with an older glibc runs it, under the profile named.
	#[beet_core::test]
	fn a_linux_runtime_builds_through_zigbuild() {
		let build = RuntimeBuild::default()
			.native(Platform::LinuxX64, &["aws".into(), "ssh".into()]);
		build
			.target
			.xpect_eq(BuildTarget::Zigbuild(Platform::LinuxX64));
		build.cargo_args().join(" ").xpect_eq(
			"build --package beet-cli --bin beet --profile release --target \
				 x86_64-unknown-linux-gnu --no-default-features --features aws,ssh",
		);
		build
			.exe_path()
			.ends_with("x86_64-unknown-linux-gnu/release/beet")
			.xpect_true();
		RuntimeBuild::default()
			.with_native_profile("small")
			.native(Platform::LinuxX64, &[])
			.exe_path()
			.ends_with("x86_64-unknown-linux-gnu/small/beet")
			.xpect_true();
	}

	/// A thin web runtime is one script written into the package, built by no
	/// cargo.
	#[beet_core::test]
	async fn a_thin_runtime_is_written() {
		let dir = TempDir::new().unwrap();
		let runtime = Runtime {
			name: RuntimeName::parse("beet-thin").unwrap(),
			platform: Platform::ThinWebRuntime,
			features: default(),
			size_budget_kib: None,
			crates: default(),
		};
		RuntimeBuild::default()
			.build(&dir, &ExportRuntimes(vec![runtime]))
			.await
			.unwrap()
			.xpect_starts_with("runtime/beet-thin/thin-web: ");
		fs_ext::read_to_string(
			dir.join("runtime/beet-thin/thin-web").join(Platform::JS),
		)
		.unwrap()
		.xpect_eq(ThinWebRuntime::body());
	}
}
