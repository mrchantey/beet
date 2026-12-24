use crate::prelude::*;
use beet_core::prelude::*;
use bevy::math::UVec2;
use bytes::Bytes;

/// What drives one page, behind a [`Page`]: the least a provider answers, every
/// convenience written once over it.
///
/// It compiles for every target and assumes no process, file or port of its
/// own. A call finding no document to act on, ie one mid-navigation, answers
/// [`BrowserError::Stale`].
pub trait PageProvider: 'static + Send + Sync {
	/// Clones into a boxed trait object.
	fn box_clone(&self) -> Box<dyn PageProvider>;
	/// The kind of provider, ie `webdriver`.
	fn id(&self) -> SmolStr;
	/// The page as a log names it.
	fn describe(&self) -> String;
	/// Whether the provider has `ability`.
	fn supports(&self, ability: PageAbility) -> bool;

	/// Load `url`, resolving once it has loaded.
	fn navigate(&self, url: &Url) -> SendBoxedFuture<Result>;

	/// The nodes matching `locator` now, in document order, among the
	/// descendants of `within` where given, at most `limit` of them.
	fn locate(
		&self,
		locator: Locator,
		within: Option<NodeRef>,
		limit: Option<u32>,
	) -> SendBoxedFuture<Result<Vec<NodeRef>>>;

	/// Call `function` with `this` bound to a node, awaiting any promise it
	/// returns. Its answer is plain data, whatever is not becoming null.
	fn call(
		&self,
		realm: Realm,
		function: PageFunction,
		this: Option<NodeRef>,
		args: Vec<Value>,
	) -> SendBoxedFuture<Result<Value>>;

	/// Run `script` in the global scope, answering its completion value as
	/// [`Self::call`] answers.
	fn evaluate(
		&self,
		_realm: Realm,
		_script: SmolStr,
	) -> SendBoxedFuture<Result<Value>> {
		BrowserError::refuse(self, PageAbility::Evaluate)
	}

	/// Send pointer and key actions, in order.
	fn input(&self, actions: Vec<InputAction>) -> SendBoxedFuture<Result>;

	/// Report the nodes matching `locator`: those there now, then each as it is
	/// added or its text changes, across the page's navigations. It ends with
	/// the page, and watches until dropped.
	fn watch(&self, locator: Locator) -> SendBoxedFuture<Result<PageChanges>>;

	/// Capture the page as a png.
	fn screenshot(
		&self,
		_options: ScreenshotOptions,
	) -> SendBoxedFuture<Result<Bytes>> {
		BrowserError::refuse(self, PageAbility::Screenshot)
	}

	/// Print the page to a pdf.
	fn export_pdf(
		&self,
		_options: PdfOptions,
	) -> SendBoxedFuture<Result<Bytes>> {
		BrowserError::refuse(self, PageAbility::Pdf)
	}

	/// Every cookie the browser holds, whatever its host.
	fn cookies(&self) -> SendBoxedFuture<Result<Vec<Cookie>>> {
		BrowserError::refuse(self, PageAbility::Cookies)
	}

	/// Lay the page out at `size`, in css px.
	fn set_viewport(&self, _size: UVec2) -> SendBoxedFuture<Result> {
		BrowserError::refuse(self, PageAbility::Viewport)
	}
}

/// What a provider may lack, asked with [`Page::supports`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PageAbility {
	/// Input the site cannot tell from a person's (`isTrusted`). Without it
	/// [`PageProvider::input`] still sends the same events, which a site may
	/// ignore.
	TrustedInput,
	/// [`PageProvider::evaluate`], any text run as code.
	Evaluate,
	/// [`Realm::Beet`], a world the page can neither see nor alter.
	IsolatedRealm,
	/// [`Locator::Role`].
	RoleLocator,
	/// [`PageProvider::screenshot`].
	Screenshot,
	/// [`PageProvider::export_pdf`].
	Pdf,
	/// [`PageProvider::cookies`].
	Cookies,
	/// [`PageProvider::set_viewport`].
	Viewport,
}

impl PageAbility {
	/// Every ability.
	pub const ALL: [Self; 8] = [
		Self::TrustedInput,
		Self::Evaluate,
		Self::IsolatedRealm,
		Self::RoleLocator,
		Self::Screenshot,
		Self::Pdf,
		Self::Cookies,
		Self::Viewport,
	];
}

/// Whose globals a script runs among.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Realm {
	/// The page's own, which it may have redefined.
	Page,
	/// Beet's isolated world over the same document, which the page can neither
	/// see nor alter. Refused without [`PageAbility::IsolatedRealm`], since
	/// the page's own would be no substitute.
	Beet,
}

/// A provider's stable id for one node, ie a BiDi `sharedId`. Meaningless to
/// any other provider, and stale once the node's document has gone.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct NodeRef(SmolStr);

impl NodeRef {
	/// The node a provider calls `id`.
	pub fn new(id: impl Into<SmolStr>) -> Self { Self(id.into()) }
	/// The provider's id for the node.
	pub fn as_str(&self) -> &str { &self.0 }
}

/// What a [`PageProvider::watch`] saw.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PageChange {
	/// A node came to match, or matched as the watch began.
	Added(NodeRef),
	/// A matching node's `textContent` changed.
	TextChanged(NodeRef),
}

impl PageChange {
	/// The node it is about.
	pub fn node(&self) -> &NodeRef {
		match self {
			Self::Added(node) | Self::TextChanged(node) => node,
		}
	}
}

/// The changes of one [`PageProvider::watch`], in the order they were seen.
pub type PageChanges = SendBoxedStream<Result<PageChange>>;
