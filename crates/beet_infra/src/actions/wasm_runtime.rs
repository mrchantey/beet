//! Building a package's browser runtimes as a deploy step.
use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// `<WasmRuntime package="examples/beetmania"/>`: a deploy step that builds
/// the web runtimes the package declares, the wasm ones and the thin
/// ([`Platform::is_web`], [`Runtime`] under its `<Package>`) into the package, so the [`PackagePush`] after it releases
/// the runtimes this deploy built. `runtime` builds the one of that name
/// alone. The twin of [`NativeRuntime`].
///
/// A runtime is never borrowed as a stored file: whatever an earlier build
/// (or a bucket pull) left in the package's `runtime/` is overwritten here,
/// immediately before the push reads it. Declare it before the step that
/// compiles and publishes the package.
///
/// The build is the declaration's ([`RuntimeBuild`]), the same one
/// `beet build-runtimes` and the `just build-wasm-*` recipes run, so its
/// features are written once, on the `<Runtime>`.
#[action]
#[derive(Debug, Default, Component, Reflect)]
#[reflect(Component, Default)]
pub async fn WasmRuntime(
	/// The package's directory, holding its entry, workspace relative.
	#[field(required)]
	package: WsPath,
	/// The entry document within it, where the directory holds several.
	#[field]
	entry: Option<SmolStr>,
	/// The one runtime to build, every web runtime declared when absent.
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
		|platform| platform.is_web(),
	)
	.await?;
	let mut build = RuntimeBuild::default();
	if let Some(dir) = workspace_dir {
		build = build.with_workspace_dir(AbsPath::from_workspace(&dir));
	}
	// built outside the log line: a disabled level never evaluates its
	// arguments, so a build inside one would never run
	let report = build.build(&dir, &runtimes).await?;
	info!("{report}");
	Pass(cx.input).xok()
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_action::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;
	use beet_router::prelude::*;

	/// The step runs where it is declared: a deploy sequence calls it, so an
	/// unset field fails the verb by name. An action the sequence could not
	/// call would be skipped instead, and the publish after it would ship
	/// whatever an earlier build left at `out`.
	#[beet_core::test]
	async fn runs_as_a_deploy_step() {
		(AsyncPlugin, InfraPlugin)
			.into_world()
			.spawn((ExchangeSequence, children![WasmRuntime::default()]))
			.call::<Request, Outcome<Request, Response>>(Request::get(""))
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("missing required field `package`");
	}
}
