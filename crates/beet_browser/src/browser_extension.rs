use crate::prelude::*;
use beet_core::prelude::*;

/// Declares the browser extension a package builds into, beside its
/// `<Package>`, what a browser and a store are told of it. The runtime it
/// carries is the browser [`Runtime`] the package declares.
///
/// ```bsx
/// <BrowserExtension title="Garden" gecko_id="garden@example.org" sites=["https://www.example.org/*"]/>
/// ```
#[derive(Debug, Default, Clone, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, Default)]
pub struct BrowserExtension {
	/// What it is called, the package's name where empty.
	pub title: SmolStr,
	/// The id Firefox knows it by, ie `garden@example.org`, which its store
	/// takes once and never lets change. Chromium gives an extension its own.
	pub gecko_id: SmolStr,
	/// The sites its user may share with it, one at a time, and the only ones a
	/// browser will ever let it have.
	pub sites: Vec<SitePattern>,
	/// The sites it holds as it is installed, asking nobody, and which its user
	/// cannot take back. A test's alone: no other runtime is built with any.
	pub granted_sites: Vec<SitePattern>,
}
