/// The path a macro names `pkg_name` by, one of beet's own packages, ie
/// `beet_core`: its own name in a package of beet's, and `beet`, which
/// reexports it, in any other.
///
/// A crate whose macros name it is named so within itself too, which its root
/// declares with `extern crate self as beet_core;`. The one path then resolves
/// in the library and in its doctests, integration tests and examples, each a
/// crate of its own where `crate` is not the library.
pub fn internal_or_beet(pkg_name: &str) -> syn::Path {
	let name = if is_internal() { pkg_name } else { "beet" };
	syn::parse_str(name).unwrap()
}

/// Resolve the path to the `bevy` crate for macro output.
///
/// Always reached through a `beet_core`/`beet` re-export (`exports::bevy`), so a
/// crate consuming the macro needs no direct `bevy` dependency, only the
/// `beet_core` (internal) or `beet` (downstream) it already depends on, as
/// [`internal_or_beet`] names it.
pub fn bevy() -> syn::Path {
	let mut path = internal_or_beet("beet_core");
	path.segments.push(syn::parse_quote!(exports));
	path.segments.push(syn::parse_quote!(bevy));
	path
}

/// checks the CARGO_PKG_NAME against a list of internal packages
pub fn is_internal() -> bool {
	const INTERNAL_PKGS: &[&str] = &[
		"beet_scene",
		"beet_thread",
		"beet_build",
		"beet_core",
		"beet_core_macros",
		"beet_core_shared",
		"beet_extra",
		"beet_factory",
		"beet_flow",
		"beet_flow_macros",
		"beet_ml",
		"beet_net",
		"beet_project",
		"beet_ui",
		"beet_router",
		"beet_spatial",
		"beet_action",
		"beet_infra",
		"beet_av",
		"beet_vector",
		"beet_browser",
	];
	let package = std::env::var("CARGO_PKG_NAME").unwrap();
	INTERNAL_PKGS.contains(&package.as_str())
}
