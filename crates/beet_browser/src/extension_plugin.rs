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
			.register_type::<DebuggerSwitch>()
			.register_type::<StartDebugger>()
			.register_type::<SharedSiteTableStore>()
			.register_type::<ExtensionSignIn>()
			.register_type::<ExtensionAccount>()
			.register_type::<SignUserIn>()
			.register_type::<SignUserOut>()
			.install((
				Self::LOCATE,
				Self::LOOK,
				Self::PLACE,
				Self::INPUT,
				Self::PASS_NODE,
			));
		// the panel shows whose extension it is
		app.add_observer(|_: On<UserAccountChanged>| {
			ExtensionPanel::show_again()
		});
		#[cfg(all(target_arch = "wasm32", feature = "atproto"))]
		if let Some(window) = crate::extension::ExtensionApi::sign_in_window() {
			app.insert_resource(window);
		}
		#[cfg(any(feature = "debugger", feature = "build"))]
		app.install((
			Self::CENTER,
			Self::TEXT,
			Self::AWAIT_NODES,
			Self::TAKE_NODES,
		));
		#[cfg(any(test, feature = "testing"))]
		app.register_type::<PageSuite>()
			.register_type::<Guestbook>()
			.register_type::<GuestbookReply>()
			.register_type::<GuestbookForward>()
			.register_type::<GuestbookAfterTakingBack>()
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

/// What a page is asked beside the debugger.
#[cfg(any(feature = "debugger", feature = "build"))]
impl ExtensionPlugin {
	/// The center of a node, refused where no pointer reaches it.
	pub(crate) const CENTER: PageFunction = PageFunction::new(
		"extension/center",
		"function(){
			const box = this.getBoundingClientRect();
			const [x, y] = [box.left + box.width / 2, box.top + box.height / 2];
			if (x < 0 || y < 0 || x >= innerWidth || y >= innerHeight)
				throw new Error('the pointer was moved out of view');
			return [x, y];
		}",
	);
	/// A node's text.
	pub(crate) const TEXT: PageFunction = PageFunction::new(
		"extension/text",
		"function(){ return this.textContent; }",
	);
	/// Hold each node an event of this name is dispatched on, for
	/// [`TAKE_NODES`](Self::TAKE_NODES).
	pub(crate) const AWAIT_NODES: PageFunction = PageFunction::new(
		"extension/await-nodes",
		"function(token){
			const found = [];
			const hear = (ev) => { found.push(ev.composedPath()[0]); };
			addEventListener(token, hear, true);
			beet.awaited.set(token, () => {
				removeEventListener(token, hear, true);
				beet.awaited.delete(token);
				return found;
			});
		}",
	);
	/// The nodes held under this name, in document order: those below the node
	/// it is asked of where there is one, and how many to answer.
	pub(crate) const TAKE_NODES: PageFunction = PageFunction::new(
		"extension/take-nodes",
		"function(token, limit){
			'use strict';
			return beet.awaited.get(token)()
				.filter((node) => node instanceof Element && (!this || (node !== this && this.contains(node))))
				.sort((left, right) => left.compareDocumentPosition(right) & Node.DOCUMENT_POSITION_FOLLOWING ? -1 : 1)
				.slice(0, limit ?? Infinity)
				.map(beet.name);
		}",
	);
}
