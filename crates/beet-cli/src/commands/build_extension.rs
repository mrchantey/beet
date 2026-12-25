use beet::prelude::*;

/// Builds the browser extension a package declares into a folder both browsers
/// load ([`ExtensionBuild`]), the package its folder:
///
/// ```sh
/// beet build-extension garden --out=target/garden-extension
/// ```
#[action(exchange)]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn BuildExtension(
	/// The package built, its folder.
	#[param(path, rest)]
	package: SmolPath,
	/// The folder built into, replacing the build before.
	#[param]
	out: SmolStr,
	/// The runtime it carries, for a package declaring several for a browser.
	#[param]
	runtime: Option<RuntimeName>,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	let package = AbsPath::new(package.as_str())?;
	let mut build = ExtensionBuild::default();
	if let Some(runtime) = runtime {
		build = build.with_runtime(runtime);
	}
	build
		.build(&cx.world(), &package, &AbsPath::new(out.as_str())?)
		.await
}
