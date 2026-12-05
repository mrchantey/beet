//! Building a package's browser runtimes as a deploy step.
use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_scene::prelude::*;

/// `<WasmRuntime package="examples/beetmania"/>`: a deploy step that builds
/// the browser runtimes the package declares ([`Runtime`] under its
/// `<Package>`) into the package, so the step after it publishes the
/// runtimes this deploy built. `runtime` builds the one of that name alone.
///
/// A runtime is never borrowed as a stored file: whatever an earlier build
/// (or a bucket pull) left in the package's `runtime/` is overwritten here,
/// immediately before the publish reads it. Declare it directly before the
/// step that compiles and publishes the package.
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
	/// The one runtime to build, every browser runtime declared when absent.
	#[field]
	runtime: Option<RuntimeName>,
	cx: ActionContext<Request>,
) -> Result<Outcome<Request, Response>> {
	let dir = package.into_abs();
	let source = BlobStore::new(FsStore::new(dir.clone()));
	let parsers = cx
		.world()
		.with(|world: &mut World| DocParsers::of(world))
		.await;
	let entry = FwdPath::new(entry.as_deref().unwrap_or_default())?;
	let (_, mut runtimes) =
		PackageCompiler::declared_runtimes(&parsers, &source, &entry).await?;
	runtimes.0.retain(|declared| {
		declared.platform == Platform::Browser
			&& runtime.as_ref().is_none_or(|name| &declared.name == name)
	});
	if runtimes.0.is_empty() {
		bevybail!(
			"`{dir}` declares no browser runtime{} to build",
			runtime
				.map(|name| format!(" named `{name}`"))
				.unwrap_or_default()
		);
	}
	RuntimeBuild::default().build(&dir, &runtimes).await?;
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
