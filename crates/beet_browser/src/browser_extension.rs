use beet_core::prelude::*;

/// Declares the browser extension a package builds into, beside its
/// `<Package>`, what a browser and a store are told of it. The runtime it
/// carries is the browser [`Runtime`] the package declares.
///
/// ```bsx
/// <BrowserExtension title="Garden" gecko_id="garden@example.org"/>
/// ```
#[derive(Debug, Default, Clone, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, Default)]
pub struct BrowserExtension {
	/// What it is called, the package's name where empty.
	pub title: SmolStr,
	/// The id Firefox knows it by, ie `garden@example.org`, which its store
	/// takes once and never lets change. Chromium gives an extension its own.
	pub gecko_id: SmolStr,
	/// The sites it holds as it is installed, each a match pattern, ie
	/// `http://127.0.0.1/*`: a test's own. Any other is its user's to share.
	pub sites: Vec<SmolStr>,
}
