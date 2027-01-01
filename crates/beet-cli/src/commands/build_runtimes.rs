use crate::commands::PackagePath;
use crate::commands::Runtimes;
use beet::prelude::*;

/// Builds the runtimes a package declares into the package, each at
/// `runtime/<name>/<platform>/` at the features its `<Runtime>` names, or
/// those its documents need where it names none ([`RuntimeBuild`]), so a compile
/// lists them as files of the package. The entry is a document or the folder
/// holding it, relative to the package store; `--name` builds the one runtime
/// of that name, and `--extra-features` builds each with features beside its own,
/// so runtimes differing only in those share one build:
///
/// ```sh
/// beet build-runtimes examples/beetmania
/// beet build-runtimes examples/ui/scene_editor.bsx --name=beet-sw
/// beet build-runtimes tests/records --extra-features=web_thread,project
/// ```
#[action(exchange)]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn BuildRuntimes(
	package: Params<PackagePath>,
	/// The one runtime to build, every one declared when absent.
	#[param]
	name: Option<RuntimeName>,
	/// Cargo features each runtime is built with beside its own, comma
	/// separated.
	#[param]
	extra_features: Option<SmolStr>,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	let world = cx.world();
	let source = world.with(PackageStore::get).await?;
	let (entry, runtimes) =
		Runtimes::declared(&world, &package, name.as_ref()).await?;
	let package = source
		.base_dir()
		.ok_or_else(|| {
			bevyhow!(
				"the package store `{}` is no directory to build into",
				source.describe()
			)
		})?
		.join(source.subfolder().as_str())
		.join(entry.parent().unwrap_or_default().as_str());
	RuntimeBuild::default()
		.with_extra_features(
			str_ext::csv(&extra_features.unwrap_or_default())
				.map(SmolStr::new)
				.collect::<Vec<_>>(),
		)
		.build(&package, &runtimes)
		.await
}
