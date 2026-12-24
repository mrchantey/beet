use beet::prelude::*;

/// Builds the browser extension a package declares into a folder both browsers
/// load ([`ExtensionBuild`]), the package its folder:
///
/// ```sh
/// beet build-extension garden --out=target/garden-extension
/// ```
#[action(route = "build-extension/*package")]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn BuildExtension(
	/// The folder built into, replacing the build before.
	#[param]
	out: SmolStr,
	/// The runtime it carries, for a package declaring several for a browser.
	#[param]
	runtime: Option<RuntimeName>,
	cx: ActionContext<RequestParts>,
) -> Result<String> {
	let package = AbsPath::new(crate::commands::package_arg(&cx.input)?)?;
	let mut build = ExtensionBuild::default();
	if let Some(runtime) = runtime {
		build = build.with_runtime(runtime);
	}
	build
		.build(&cx.world(), &package, &AbsPath::new(out.as_str())?)
		.await
}
