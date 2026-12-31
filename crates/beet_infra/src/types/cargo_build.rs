#[allow(unused)]
use crate::prelude::*;
use beet_core::prelude::*;
use std::path::Path;
use std::path::PathBuf;

/// What a cargo build compiles for.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum BuildTarget {
	/// This machine, no target named.
	#[default]
	Native,
	/// WebAssembly via wasm32-unknown-unknown.
	Wasm,
	/// A Linux platform through `cargo-zigbuild`, zig linking against an
	/// older glibc than the building machine's, so the binary runs on a
	/// deployed box whatever built it.
	Zigbuild(Platform),
	/// Another platform's triple through plain cargo, its toolchain and
	/// linker the machine's to provide.
	Cross(Platform),
}

impl BuildTarget {
	/// The rustc target triple, if cross-compiling.
	pub fn target_triple(&self) -> Option<&'static str> {
		match self {
			BuildTarget::Native => None,
			BuildTarget::Wasm => Some("wasm32-unknown-unknown"),
			BuildTarget::Zigbuild(platform) | BuildTarget::Cross(platform) => {
				platform.triple()
			}
		}
	}

	/// The program building it, `cargo-zigbuild` for a zig linked target.
	pub fn program(&self) -> &'static str {
		match self {
			BuildTarget::Zigbuild(_) => "cargo-zigbuild",
			_ => "cargo",
		}
	}
}

/// A cargo build of one binary: the arguments to run it with and where its
/// output lands.
#[derive(Debug, Clone, Default, SetWith)]
pub struct CargoBuild {
	/// Build in release mode with optimizations.
	pub release: bool,
	/// A named cargo profile in place of [`release`](Self::release), ie
	/// `wasm-release`.
	#[set_with(unwrap_option, into)]
	pub profile: Option<SmolStr>,
	/// Cross-compilation target.
	pub target: BuildTarget,
	/// Used as -p my-crate
	#[set_with(unwrap_option, into)]
	pub package: Option<SmolStr>,
	/// Name of the binary target.
	#[set_with(unwrap_option, into)]
	pub binary: Option<SmolStr>,
	/// Name of the example target.
	#[set_with(unwrap_option, into)]
	pub example: Option<SmolStr>,
	/// Root package used to resolve the binary name for a non-workspace main.rs.
	#[set_with(unwrap_option, into)]
	pub root_crate_name: Option<SmolStr>,
	/// Do not activate the `default` feature.
	pub no_default_features: bool,
	/// Activate all features, ie `--all-features`.
	pub all_features: bool,
	/// Features to activate, ie `--features client`.
	pub features: Vec<SmolStr>,
	/// Additional arguments passed to cargo.
	pub additional_args: Vec<SmolStr>,
	/// The cargo workspace the build runs in, ie the child's working directory,
	/// for building a binary that lives in a DIFFERENT checkout to the one being
	/// deployed (a site package carrying no beet crates of its own). Its `target/`
	/// holds the output, so the artifact path resolves there too. `None` builds
	/// in the current workspace.
	#[set_with(unwrap_option)]
	pub workspace_dir: Option<AbsPath>,
	/// The root of the system the binary will run on, whose C libraries a
	/// cross build links in place of this machine's: a binding finds them
	/// through the `pkg-config` files under its `usr/lib` and `usr/share`. A
	/// [`BuildTarget::Zigbuild`] also links the glibc its headers name, zig's
	/// default being older than what the system's own libraries need.
	#[set_with(unwrap_option)]
	pub sysroot: Option<AbsPath>,
}

impl CargoBuild {
	/// Resolve the binary name from the available fields.
	/// Panics if no name can be determined.
	pub fn binary_name(&self) -> SmolStr {
		if let Some(bin) = &self.binary {
			bin.clone()
		} else if let Some(example) = &self.example {
			example.clone()
		} else if let Some(pkg) = &self.package {
			pkg.clone()
		} else if let Some(name) = &self.root_crate_name {
			name.clone()
		} else {
			panic!("No binary, example, package, or root crate name provided")
		}
	}

	/// The build's target directory, absolute: under
	/// [`workspace_dir`](Self::workspace_dir) when the build runs in another
	/// checkout, else this workspace's, so a caller resolving the artifact
	/// finds it whatever its cwd (a test runs in its crate's directory).
	pub(crate) fn target_dir(&self) -> PathBuf {
		self.target_dir_of(
			env_ext::var("CARGO_TARGET_DIR")
				.unwrap_or_else(|_| "target".into())
				.as_str(),
		)
	}

	/// `configured`, a `CARGO_TARGET_DIR`, as cargo reads it: an absolute
	/// one as it is, a relative one under the workspace the build runs in.
	fn target_dir_of(&self, configured: &str) -> PathBuf {
		if Path::new(configured).is_absolute() {
			return configured.into();
		}
		match &self.workspace_dir {
			Some(dir) => dir.join(configured).into(),
			None => AbsPath::workspace_root().join(configured).into(),
		}
	}

	/// Resolve the expected executable path after a standard cargo build.
	pub fn exe_path(&self) -> PathBuf {
		let mut path = self.target_dir();
		// cross-compilation targets put output in a subdirectory
		if let Some(triple) = self.target.target_triple() {
			path.push(triple);
		}
		path.push(self.profile_dir());
		if self.example.is_some() {
			path.push("examples");
		}
		path.push(self.binary_name().as_str());
		if self.target == BuildTarget::Wasm {
			path.set_extension("wasm");
		}
		path
	}

	/// The directory cargo writes this build's profile to: a named
	/// profile's own, `dev` and `test` writing `debug` and `bench` writing
	/// `release`, else `release` or `debug`.
	fn profile_dir(&self) -> &str {
		match self.profile.as_deref() {
			Some("dev" | "test") => "debug",
			Some("bench") => "release",
			Some(profile) => profile,
			None if self.release => "release",
			None => "debug",
		}
	}

	/// Build the cargo command arguments, beginning with the `build` subcommand.
	pub fn cargo_args(&self) -> Vec<SmolStr> {
		self.cargo_args_for(self.target.target_triple())
	}

	/// The [`cargo_args`](Self::cargo_args) naming `target`, none for this
	/// machine's own.
	fn cargo_args_for(&self, target: Option<&str>) -> Vec<SmolStr> {
		let mut args: Vec<SmolStr> = vec!["build".into()];
		if let Some(pkg) = &self.package {
			args.push("--package".into());
			args.push(pkg.clone());
		}
		if let Some(bin) = &self.binary {
			args.push("--bin".into());
			args.push(bin.clone());
		}
		if let Some(example) = &self.example {
			args.push("--example".into());
			args.push(example.clone());
		}
		match &self.profile {
			Some(profile) => {
				args.push("--profile".into());
				args.push(profile.clone());
			}
			None if self.release => args.push("--release".into()),
			None => {}
		}
		if let Some(target) = target {
			args.push("--target".into());
			args.push(target.into());
		}
		if self.no_default_features {
			args.push("--no-default-features".into());
		}
		if self.all_features {
			args.push("--all-features".into());
		} else if !self.features.is_empty() {
			args.push("--features".into());
			args.push(self.features.join(",").into());
		}
		for arg in &self.additional_args {
			args.push(arg.clone());
		}
		args
	}

	/// Run the build, so the file at [`exe_path`](Self::exe_path) is the one
	/// it just built, in [`workspace_dir`](Self::workspace_dir) where one is
	/// declared so cargo resolves the manifest of the checkout holding the
	/// binary.
	///
	/// ## Errors
	/// Errors when the build fails.
	pub async fn run(&self) -> Result {
		let sysroot = self.rustc_print("sysroot").await?;
		let triple = match self.target.target_triple() {
			Some(triple) => SmolStr::from(triple),
			None => SmolStr::from(self.rustc_print("host-tuple").await?),
		};
		let glibc_target = self.glibc_target()?;
		let mut args = self.cargo_args_for(
			glibc_target.as_deref().or(self.target.target_triple()),
		);
		args.push("--config".into());
		args.push(Self::remap_config(
			&triple,
			&self.beside_workspace()?,
			&Self::cargo_home()?,
			&sysroot,
		));
		let process = self
			.in_workspace(ChildProcess::new(self.target.program()))
			.with_args(args)
			.with_envs(self.sysroot_env());
		info!("building: {process}");
		process.run_async().await?;
		Ok(())
	}

	/// The target naming the glibc of [`sysroot`](Self::sysroot), ie
	/// `aarch64-unknown-linux-gnu.2.41`, which only `cargo-zigbuild` reads.
	/// `None` for any other build, or a sysroot of another C library.
	fn glibc_target(&self) -> Result<Option<SmolStr>> {
		let (BuildTarget::Zigbuild(_), Some(sysroot), Some(triple)) =
			(&self.target, &self.sysroot, self.target.target_triple())
		else {
			return None.xok();
		};
		let features =
			fs_ext::read_to_string(sysroot.join("usr/include/features.h"))?;
		let version = |name: &str| {
			features.lines().find_map(|line| {
				let mut words = line.split_whitespace();
				(words.next() == Some("#define") && words.next() == Some(name))
					.then(|| words.next())
					.flatten()
			})
		};
		version("__GLIBC__")
			.zip(version("__GLIBC_MINOR__"))
			.map(|(major, minor)| format!("{triple}.{major}.{minor}").into())
			.xok()
	}

	/// The environment pointing `pkg-config` at [`sysroot`](Self::sysroot)
	/// for the build's own target, a build script's still finding this
	/// machine's. Empty for a build with no sysroot or for this machine.
	fn sysroot_env(&self) -> Vec<(SmolStr, SmolStr)> {
		let (Some(sysroot), Some(triple)) =
			(&self.sysroot, self.target.target_triple())
		else {
			return Vec::new();
		};
		let target = triple.replace('-', "_");
		[
			("SYSROOT_DIR", sysroot.to_string()),
			(
				"LIBDIR",
				format!(
					"{sysroot}/usr/lib/pkgconfig:{sysroot}/usr/share/pkgconfig"
				),
			),
			("ALLOW_CROSS", "1".to_string()),
		]
		.into_iter()
		.map(|(name, value)| {
			(format!("PKG_CONFIG_{name}_{target}").into(), value.into())
		})
		.collect()
	}

	/// The cargo config naming the folder the checkout is in, which holds the
	/// crates it takes by path, this machine's cargo home and its toolchain by
	/// one name everywhere, so a build is the same bytes whoever's home folder it
	/// ran under and ships no path of it. Cargo joins it to the `rustflags`
	/// the workspace declares for `triple`, where a `RUSTFLAGS` env would
	/// replace them. The last to match a path names it, so the cargo home of a
	/// checkout beside it keeps its own.
	fn remap_config(
		triple: &str,
		beside: &str,
		cargo_home: &str,
		sysroot: &str,
	) -> SmolStr {
		format!(
			"target.{triple}.rustflags=[\
			 '--remap-path-prefix={beside}=/src',\
			 '--remap-path-prefix={cargo_home}=/cargo',\
			 '--remap-path-prefix={sysroot}=/toolchain']"
		)
		.into()
	}

	/// The folder holding the checkout the build runs in.
	fn beside_workspace(&self) -> Result<String> {
		let workspace = match &self.workspace_dir {
			Some(dir) => dir.clone(),
			None => AbsPath::new(fs_ext::workspace_root())?,
		};
		workspace.parent().unwrap_or(workspace).to_string().xok()
	}

	/// Where cargo keeps the sources of the crates it fetched.
	fn cargo_home() -> Result<String> {
		match env_ext::var("CARGO_HOME") {
			Ok(home) => home.to_string(),
			Err(_) => fs_ext::home_dir()?
				.join(".cargo")
				.to_string_lossy()
				.into_owned(),
		}
		.xok()
	}

	/// What the workspace's `rustc` prints of `what`, ie its `sysroot`.
	async fn rustc_print(&self, what: &str) -> Result<String> {
		self.in_workspace(ChildProcess::new("rustc"))
			.with_args(["--print", what])
			.run_async_stdout()
			.await?
			.trim()
			.to_string()
			.xok()
	}

	/// `process` in the checkout the build runs in.
	fn in_workspace(&self, process: ChildProcess) -> ChildProcess {
		match &self.workspace_dir {
			Some(dir) => process.with_cwd(dir.clone()),
			None => process,
		}
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use std::path::PathBuf;

	#[beet_core::test]
	fn exe_path_named_profile() {
		let build = CargoBuild::default()
			.with_target(BuildTarget::Wasm)
			.with_profile("wasm-release")
			.with_binary("beet");
		build
			.exe_path()
			.ends_with("wasm32-unknown-unknown/wasm-release/beet.wasm")
			.xpect_true();
		build
			.cargo_args()
			.windows(2)
			.any(|pair| pair[0] == "--profile" && pair[1] == "wasm-release")
			.xpect_true();
	}

	/// No path of the building machine is left to the crates beside the
	/// checkout, its cargo home or its toolchain.
	#[beet_core::test]
	fn remaps_the_machines_paths() {
		CargoBuild::remap_config(
			"wasm32-unknown-unknown",
			"/home/ada",
			"/home/ada/.cargo",
			"/home/ada/.rustup/toolchains/nightly",
		)
		.as_str()
		.xpect_eq(
			"target.wasm32-unknown-unknown.rustflags=[\
			 '--remap-path-prefix=/home/ada=/src',\
			 '--remap-path-prefix=/home/ada/.cargo=/cargo',\
			 '--remap-path-prefix=/home/ada/.rustup/toolchains/nightly=/toolchain']",
		);
	}

	/// A sysroot is read for the build's own target alone, never by a build
	/// script of this machine's.
	#[beet_core::test]
	fn a_sysroot_is_the_targets() {
		let build = CargoBuild::default()
			.with_target(BuildTarget::Zigbuild(Platform::LinuxArm64))
			.with_sysroot(AbsPath::new("/image/staging").unwrap());
		build.sysroot_env().xpect_eq(vec![
			(
				"PKG_CONFIG_SYSROOT_DIR_aarch64_unknown_linux_gnu".into(),
				"/image/staging".into(),
			),
			(
				"PKG_CONFIG_LIBDIR_aarch64_unknown_linux_gnu".into(),
				"/image/staging/usr/lib/pkgconfig:\
				 /image/staging/usr/share/pkgconfig"
					.into(),
			),
			(
				"PKG_CONFIG_ALLOW_CROSS_aarch64_unknown_linux_gnu".into(),
				"1".into(),
			),
		]);
		build
			.with_target(BuildTarget::Native)
			.sysroot_env()
			.is_empty()
			.xpect_true();
	}

	/// zig links the glibc the sysroot's own libraries were built against,
	/// and no other build is told of one.
	#[beet_core::test]
	fn links_the_sysroots_glibc() {
		let dir = TempDir::new().unwrap();
		let features = dir.join("usr/include/features.h");
		fs_ext::write(
			&features,
			"#if defined __GLIBC__\n#endif\n#define\t__GLIBC__\t2\n\
			 #define\t__GLIBC_MINOR__\t41\n",
		)
		.unwrap();
		let build = CargoBuild::default()
			.with_target(BuildTarget::Zigbuild(Platform::LinuxArm64))
			.with_sysroot(dir.join(""));
		build
			.glibc_target()
			.unwrap()
			.unwrap()
			.xpect_eq("aarch64-unknown-linux-gnu.2.41");
		build
			.clone()
			.with_target(BuildTarget::Cross(Platform::LinuxArm64))
			.glibc_target()
			.unwrap()
			.xpect_none();
		// another C library names no glibc
		fs_ext::write(&features, "#define _FEATURES_H\n").unwrap();
		build.glibc_target().unwrap().xpect_none();
	}

	#[test]
	fn exe_path_example_release() {
		let build = CargoBuild::default()
			.with_release(true)
			.with_example("my-app");
		build.binary_name().as_str().xpect_eq("my-app");
		let path = build.exe_path();
		// exact path depends on CARGO_TARGET_DIR, just check it ends correctly
		path.ends_with("release/examples/my-app").xpect_true();
	}

	/// An absolute `CARGO_TARGET_DIR` is the target dir itself, never one
	/// under the workspace.
	///
	/// REGRESSION: `build-runtimes` from a second checkout sharing a target
	/// dir read its wasm from `<checkout>/<target dir>` and found none.
	#[beet_core::test]
	fn absolute_target_dir_is_kept() {
		let build = CargoBuild::default();
		build
			.target_dir_of("/shared/target")
			.xpect_eq(PathBuf::from("/shared/target"));
		build
			.target_dir_of("target")
			.xpect_eq(PathBuf::from(AbsPath::workspace_root().join("target")));
	}

	/// The artifact resolves from any cwd: a test runs in its crate's
	/// directory, where a relative `target/` names nothing.
	///
	/// REGRESSION: the Lightsail lifecycle's runtime build copied from
	/// `target/..` relative to `crates/beet_infra` and found no file.
	#[beet_core::test]
	fn exe_path_is_absolute() {
		CargoBuild::default()
			.with_target(BuildTarget::Zigbuild(Platform::LinuxX64))
			.with_binary("beet")
			.exe_path()
			.is_absolute()
			.xpect_true();
	}

	#[beet_core::test]
	fn exe_path_zigbuild_example_release() {
		let build = CargoBuild::default()
			.with_release(true)
			.with_target(BuildTarget::Zigbuild(Platform::LinuxX64))
			.with_example("my-app");
		let path = build.exe_path();
		path.ends_with("x86_64-unknown-linux-gnu/release/examples/my-app")
			.xpect_true();
	}

	/// A build in another checkout runs there and resolves its binary there, so
	/// a deploying package with no beet crates of its own still finds it.
	#[beet_core::test]
	fn workspace_dir_relocates_the_artifact() {
		let build = CargoBuild::default()
			.with_target(BuildTarget::Zigbuild(Platform::LinuxX64))
			.with_binary("beet")
			.with_workspace_dir(AbsPath::new("/tmp/beet").unwrap());
		// `exe_path` takes the target dir from the environment, which may name
		// one of its own
		build
			.target_dir_of("target")
			.xpect_eq(PathBuf::from("/tmp/beet/target"));
		build
			.exe_path()
			.ends_with("x86_64-unknown-linux-gnu/debug/beet")
			.xpect_true();
	}

	#[beet_core::test]
	fn cargo_args_wasm_features() {
		CargoBuild::default()
			.with_target(BuildTarget::Wasm)
			.with_package("beet-cli")
			.with_binary("beet")
			.with_no_default_features(true)
			.with_features(vec!["web".into()])
			.cargo_args()
			.join(" ")
			.xpect_eq(
				"build --package beet-cli --bin beet --target wasm32-unknown-unknown \
				 --no-default-features --features web",
			);
	}

	// `--all-features` wins over an explicit `--features` list.
	#[beet_core::test]
	fn cargo_args_all_features() {
		CargoBuild::default()
			.with_all_features(true)
			.with_features(vec!["web".into()])
			.cargo_args()
			.join(" ")
			.xpect_eq("build --all-features");
	}
}
