use crate::commands::PackagePath;
use beet::prelude::*;

/// Lists the runtimes a package declares as json, each at the features it
/// builds with ([`PackageCompiler::buildable_runtimes`]), what a build of its
/// own toolchain reads, ie a board's firmware. The entry is a document or the
/// folder holding it, relative to the package store; `--name` lists the one
/// runtime of that name, or those of that name for several platforms:
///
/// ```sh
/// beet runtimes . --name=m5-stick-s3 | jq '.[0].features'
/// ```
#[action(exchange)]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn Runtimes(
	package: Params<PackagePath>,
	/// The one runtime to list, every one declared when absent.
	#[param]
	name: Option<RuntimeName>,
	cx: ActionContext<RequestParts>,
) -> Result<Response> {
	let (_, runtimes) =
		Runtimes::declared(&cx.world(), &package, name.as_ref()).await?;
	Response::with_json(&runtimes.0)
}

impl Runtimes {
	/// The entry of `package` and the runtimes it declares, the ones named
	/// `name` alone where one is named.
	///
	/// ## Errors
	/// Errors when the package declares no such runtime.
	pub(super) async fn declared(
		world: &AsyncWorld,
		package: &FwdPath,
		name: Option<&RuntimeName>,
	) -> Result<(FwdPath, ExportRuntimes)> {
		let source = world.with(PackageStore::get).await?;
		let (entry, mut runtimes) =
			PackageCompiler::buildable_runtimes(world, &source, package)
				.await?;
		runtimes
			.0
			.retain(|runtime| name.is_none_or(|name| &runtime.name == name));
		if runtimes.0.is_empty() {
			bevybail!(
				"`{entry}` declares no runtime{}",
				name.map(|name| format!(" named `{name}`"))
					.unwrap_or_default()
			);
		}
		(entry, runtimes).xok()
	}
}
