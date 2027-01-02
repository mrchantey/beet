//! Building a package's native runtimes as a deploy step.
use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// `<NativeRuntime package="site"/>`: a deploy step that builds the native
/// runtimes the package declares ([`Runtime`] under its `<Package>`, a
/// `linux-x64` server among them) into the package, so the
/// [`PackagePush`] after it releases the binaries this deploy built and
/// every compute booting the release runs one of them. `runtime` builds the
/// one of that name alone. The twin of [`WebRuntime`].
///
/// A build is the declaration's ([`RuntimeBuild`]), the same one
/// `beet build-runtimes` runs, its features written once on the
/// `<Runtime>`, and cross compiled where the platform is not this
/// machine's: a Linux one through `cargo-zigbuild`, so a deploy from any
/// machine runs on the box's older glibc. A runtime is never borrowed as a
/// stored file: whatever an earlier build left in the package's `runtime/`
/// is rebuilt here, and cargo makes an unchanged one a no-op, so its bytes
/// and its blob are the same and a push skips it.
///
/// A runtime is a build of `beet-cli`'s `beet` by default. A downstream
/// registering types of its own deploys its own thin binary instead,
/// naming its crate and target:
/// `<NativeRuntime package="crates/discord/examples" entry="chatbot_deploy.bsx" cargo_package="beet_adapters" bin="beet-adapters"/>`.
#[action]
#[derive(Debug, Default, Component, Reflect)]
#[reflect(Component, Default)]
pub async fn NativeRuntime(
	/// The package's directory, holding its entry, workspace relative.
	#[field(required)]
	package: WsPath,
	/// The entry document within it, where the directory holds several.
	#[field]
	entry: Option<SmolStr>,
	/// The one runtime to build, every native runtime declared when absent.
	#[field]
	runtime: Option<RuntimeName>,
	/// The beet checkout the runtime is built out of: an absolute path, or
	/// one relative to the workspace root that may climb out of it, ie
	/// `../beet`, for a package carrying no beet crates of its own. The
	/// current workspace when absent.
	#[field]
	workspace_dir: Option<SmolPath>,
	/// The binary crate each runtime is a build of, `beet-cli` when absent.
	#[field]
	cargo_package: Option<SmolStr>,
	/// Its binary target, `beet` when absent.
	#[field]
	bin: Option<SmolStr>,
	cx: ActionContext<Request>,
) -> Result<Outcome<Request, Response>> {
	let dir = package.into_abs();
	let runtimes = RuntimeBuild::declared(
		&cx.world(),
		&dir,
		entry.as_deref(),
		runtime.as_ref(),
		|platform| platform.is_native(),
	)
	.await?;
	let mut build = RuntimeBuild::default();
	if let Some(dir) = workspace_dir {
		build = build.with_workspace_dir(AbsPath::from_workspace(&dir));
	}
	if let Some(cargo_package) = cargo_package {
		build = build.with_cargo_package(cargo_package);
	}
	if let Some(bin) = bin {
		build = build.with_bin(bin);
	}
	// built outside the log line: a disabled level never evaluates its
	// arguments, so a build inside one would never run
	let report = build.build(&dir, &runtimes).await?;
	info!("{report}");
	Pass(cx.input).xok()
}

impl NativeRuntime {
	/// A build of every native runtime the package in `package` declares.
	pub fn new(package: impl Into<WsPath>) -> Self {
		Self {
			package: Some(package.into()),
			entry: None,
			runtime: None,
			workspace_dir: None,
			cargo_package: None,
			bin: None,
		}
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_action::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;
	use beet_router::prelude::*;

	/// Run the step over a package declaring `runtimes`, answering its error.
	async fn build(runtimes: &str) -> String {
		let dir = TempDir::new_ws().unwrap();
		let site = dir.path().join("site");
		fs_ext::write(
			site.join("main.bsx"),
			format!(
				r#"<Package name="site" version="1.0.0">{runtimes}</Package>"#
			),
		)
		.unwrap();
		(AsyncPlugin, BootstrapPlugin, InfraPlugin)
			.into_world()
			.spawn((ExchangeSequence, children![NativeRuntime::new(
				site.into_ws_path().unwrap()
			)]))
			.call::<Request, Outcome<Request, Response>>(Request::get(""))
			.await
			.unwrap_err()
			.to_string()
	}

	/// A package declaring no native runtime fails the step by name, rather
	/// than a push shipping no binary for the compute after it to run.
	#[beet_core::test]
	async fn a_package_with_no_native_runtime_fails() {
		build(r#"<Runtime name="web" platform="browser"/>"#)
			.await
			.xpect_contains("declares no native runtime");
	}

	/// The build runs whatever the log level: a feature beet-cli does not
	/// have fails it, before anything compiles.
	///
	/// REGRESSION: the build sat inside an `info!`, whose arguments a
	/// disabled level never evaluates, so a deploy logging less built
	/// nothing and pushed a release naming a runtime it did not hold (found
	/// by the Lightsail lifecycle, whose test logs nothing).
	#[beet_core::test(timeout_ms = 300_000)]
	async fn builds_whatever_the_log_level() {
		build(
			r#"<Runtime name="server" platform="linux-x64" features=["no-such-feature"]/>"#,
		)
		.await
		.xpect_contains("no-such-feature");
	}
}
