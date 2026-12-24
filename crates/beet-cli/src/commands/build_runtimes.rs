use beet::prelude::*;

/// Builds the runtimes a package declares into the package, each at
/// `runtime/<name>/<platform>/` at the features its `<Runtime>` names
/// ([`RuntimeBuild`]), so a compile lists them as files of the package. The
/// entry is a document or the folder holding it, relative to the package
/// store; `--name` builds the one runtime of that name:
///
/// ```sh
/// beet build-runtimes examples/beetmania
/// beet build-runtimes examples/ui/scene_editor.bsx --name=beet-sw
/// ```
#[action(exchange)]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn BuildRuntimes(
	/// The package, a path in the package store: its entry document, or the
	/// folder holding one.
	#[param(path, rest)]
	package: FwdPath,
	/// The one runtime to build, every one declared when absent.
	#[param]
	name: Option<RuntimeName>,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	let (source, parsers) = cx
		.world()
		.with(|world: &mut World| -> Result<_> {
			(PackageStore::get(world)?, DocParsers::of(world)).xok()
		})
		.await?;
	let (entry, mut runtimes) =
		PackageCompiler::declared_runtimes(&parsers, &source, &package).await?;
	runtimes.0.retain(|runtime| {
		name.as_ref().is_none_or(|name| &runtime.name == name)
	});
	if runtimes.0.is_empty() {
		bevybail!(
			"`{entry}` declares no runtime{} to build",
			name.map(|name| format!(" named `{name}`"))
				.unwrap_or_default()
		);
	}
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
	RuntimeBuild::default().build(&package, &runtimes).await
}
