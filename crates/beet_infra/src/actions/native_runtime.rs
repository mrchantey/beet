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
/// one of that name alone. The twin of [`WasmRuntime`].
///
/// A build is the declaration's ([`RuntimeBuild`]), the same one
/// `beet build-runtimes` runs, its features written once on the
/// `<Runtime>`, and cross compiled where the platform is not this
/// machine's: a Linux one through `cargo-zigbuild`, so a deploy from any
/// machine runs on the box's older glibc. A runtime is never borrowed as a
/// stored file: whatever an earlier build left in the package's `runtime/`
/// is rebuilt here, and cargo makes an unchanged one a no-op, so its bytes
/// and its blob are the same and a push skips it.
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
	let build = match workspace_dir {
		Some(dir) => RuntimeBuild::default()
			.with_workspace_dir(AbsPath::from_workspace(&dir)),
		None => RuntimeBuild::default(),
	};
	info!("{}", build.build(&dir, &runtimes).await?);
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

	/// A package declaring no native runtime fails the step by name, rather
	/// than a push shipping no binary for the compute after it to run.
	#[beet_core::test]
	async fn a_package_with_no_native_runtime_fails() {
		let dir = TempDir::new_ws().unwrap();
		let site = dir.path().join("site");
		fs_ext::write(
			site.join("main.bsx"),
			r#"<Package name="site" version="1.0.0"><Runtime name="web" platform="browser"/></Package>"#,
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
			.xpect_contains("declares no native runtime");
	}
}
