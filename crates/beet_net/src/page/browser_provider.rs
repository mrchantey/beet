use crate::prelude::*;
use beet_core::prelude::*;

/// What opens and closes a browser's tabs, behind a [`Browser`].
///
/// It compiles for every target and assumes no process, file or port of its
/// own.
pub trait BrowserProvider: 'static + Send + Sync {
	/// Clones into a boxed trait object.
	fn box_clone(&self) -> Box<dyn BrowserProvider>;
	/// The kind of provider, ie `webdriver`.
	fn id(&self) -> SmolStr;
	/// The browser as a log names it.
	fn describe(&self) -> String;
	/// Open a tab at `url`, resolving once it has loaded, in front of its user
	/// where `focus` is set.
	fn open(&self, url: &Url, focus: bool) -> SendBoxedFuture<Result<TabId>>;
	/// Close `tab`.
	fn close(&self, tab: &TabId) -> SendBoxedFuture<Result>;
	/// The tabs open now, each [`Opened`](TabChange::Opened), then every
	/// change, whoever made it, a popup's opening included. It ends with the
	/// browser.
	fn changes(&self) -> SendBoxedFuture<Result<TabChanges>>;
}

/// A provider's id for one of its tabs, ie a BiDi browsing context.
#[derive(Debug, Default, Clone, PartialEq, Eq, Hash, Reflect)]
pub struct TabId(SmolStr);

impl TabId {
	/// The tab a provider calls `id`.
	pub fn new(id: impl Into<SmolStr>) -> Self { Self(id.into()) }
	/// The provider's id for the tab.
	pub fn as_str(&self) -> &str { &self.0 }
}

/// What a [`BrowserProvider::changes`] saw.
#[derive(Debug, Clone)]
pub enum TabChange {
	/// A tab opened, or was open as the watch began.
	Opened {
		/// The tab.
		tab: Tab,
		/// Its page.
		page: Page,
	},
	/// A tab moved to another url.
	Moved(Tab),
	/// A tab closed.
	Closed(TabId),
	/// The browser's user took a tab's site back, so its page answers
	/// [`BrowserError::TakenBack`].
	TakenBack(TabId),
}

/// The changes of one [`BrowserProvider::changes`], in order.
pub type TabChanges = SendBoxedStream<Result<TabChange>>;
