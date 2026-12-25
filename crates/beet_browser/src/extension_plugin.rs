use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// The extension's declarations, and the functions its pages are asked by the
/// provider itself. On a native binary they are what an
/// `ExtensionBuild` reads and writes.
#[derive(Default)]
pub struct ExtensionPlugin;

impl Plugin for ExtensionPlugin {
	fn build(&self, app: &mut App) {
		app.install_types::<PagePlugin>()
			.register_type::<BrowserExtension>()
			.register_type::<ExtensionBrowser>()
			.register_type::<SharedSites>()
			.register_type::<Sends>()
			.register_type::<SitePattern>()
			.register_type::<SiteList>()
			.register_type::<TakeBackSite>()
			.install((
				Self::LOCATE,
				Self::LOOK,
				Self::PLACE,
				Self::INPUT,
				Self::PASS_NODE,
			));
		#[cfg(any(test, feature = "testing"))]
		app.register_type::<PageSuite>()
			.register_type::<Guestbook>()
			.register_type::<GuestbookReply>()
			.install_types::<GuestbookPanel>()
			.install(Guestbook::MESSAGES)
			.add_observer(Guestbook::follow);
	}
}

/// What the provider asks of a page through `page.js`, in the isolated world.
impl ExtensionPlugin {
	/// The nodes a locator matches: the locator, the node to look within, how
	/// many to answer.
	pub(crate) const LOCATE: PageFunction = PageFunction::new(
		"extension/locate",
		"function(...args){ return beet.locate(...args); }",
	);
	/// The nodes a locator matches, each with its text.
	pub(crate) const LOOK: PageFunction = PageFunction::new(
		"extension/look",
		"function(locator){ return beet.look(locator); }",
	);
	/// The document there now, where it is, and whether it has loaded.
	pub(crate) const PLACE: PageFunction = PageFunction::new(
		"extension/place",
		"function(){ return [beet.key, location.href, document.readyState]; }",
	);
	/// One step of synthetic input: the step, then its key where it has one,
	/// a node being the function's own.
	pub(crate) const INPUT: PageFunction = PageFunction::new(
		"extension/input",
		"function(action, key){ 'use strict'; beet.input(action, this ?? key); }",
	);
	/// Give the page's own realm a node, answering an event of this name with
	/// one dispatched on the node.
	pub(crate) const PASS_NODE: PageFunction = PageFunction::new(
		"extension/pass-node",
		"function(token){
			document.addEventListener(token, () => this.dispatchEvent(
				new Event(`${token}-node`, { bubbles: true, composed: true })), { once: true });
		}",
	);
}
