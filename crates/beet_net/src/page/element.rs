use crate::prelude::*;
use beet_core::prelude::*;
use bevy::math::Rect;
use bytes::Bytes;

/// One element of a [`Page`]: the page and the provider's [`NodeRef`].
///
/// Once its document has gone, ie its page navigated, it answers
/// [`BrowserError::Stale`]. Only removed from it, it may read as it last stood.
#[derive(Debug, Clone)]
pub struct WebElement {
	page: Page,
	node: NodeRef,
}

impl WebElement {
	pub(super) fn new(page: Page, node: NodeRef) -> Self { Self { page, node } }

	/// The page it is on.
	pub fn page(&self) -> &Page { &self.page }

	/// The provider's id for it, which tells two elements apart.
	pub fn node(&self) -> &NodeRef { &self.node }

	/// Find the first descendant matching `locator`, polling until one appears,
	/// bounded by [`Page::timeout`].
	pub async fn try_find(
		&self,
		locator: impl Into<Locator>,
	) -> Result<WebElement> {
		self.page
			.poll_for(&locator.into(), Some(self.node.clone()))
			.await
	}

	/// Every descendant matching `locator` now, without waiting.
	pub async fn locate(
		&self,
		locator: impl Into<Locator>,
	) -> Result<Vec<WebElement>> {
		self.page
			.locate_within(locator.into(), Some(self.node.clone()), None)
			.await
	}

	/// [`Self::try_find`], panicking on timeout.
	#[cfg_attr(feature = "nightly", track_caller)]
	pub async fn find(&self, locator: impl Into<Locator>) -> WebElement {
		self.try_find(locator)
			.await
			.unwrap_or_else(|err| panic!("{err}"))
	}

	/// [`Self::locate`], panicking on error.
	#[cfg_attr(feature = "nightly", track_caller)]
	pub async fn find_all(
		&self,
		locator: impl Into<Locator>,
	) -> Vec<WebElement> {
		self.locate(locator)
			.await
			.unwrap_or_else(|err| panic!("{err}"))
	}

	/// Call `function` with `this` bound to the element, answering
	/// as [`Page::call`] does.
	pub async fn call(
		&self,
		realm: Realm,
		function: PageFunction,
		args: Vec<Value>,
	) -> Result<Value> {
		self.page
			.provider()
			.call(realm, function, Some(self.node.clone()), args)
			.await
	}

	/// [`Self::call`] through the realm the handles read by.
	pub(super) async fn read(
		&self,
		function: PageFunction,
		args: Vec<Value>,
	) -> Result<Value> {
		self.call(self.page.reading_realm(), function, args).await
	}

	/// Get an attribute value (None if absent).
	pub async fn get_attribute(&self, name: &str) -> Result<Option<String>> {
		self.read(Self::GET_ATTRIBUTE, vec![name.into()])
			.await?
			.xmap(optional_text)
			.xok()
	}

	/// Set an attribute value.
	pub async fn set_attribute(&self, name: &str, value: &str) -> Result {
		self.read(Self::SET_ATTRIBUTE, vec![name.into(), value.into()])
			.await?;
		Ok(())
	}

	/// Remove an attribute if present.
	pub async fn remove_attribute(&self, name: &str) -> Result {
		self.read(Self::REMOVE_ATTRIBUTE, vec![name.into()]).await?;
		Ok(())
	}

	/// Get a JavaScript property as the page's own scripts see it, one they
	/// defined included, as plain data.
	pub async fn get_property(&self, name: &str) -> Result<Value> {
		self.call(Realm::Page, Self::GET_PROPERTY, vec![name.into()])
			.await
	}

	/// Set a JavaScript property as the page's own scripts do, answering what
	/// it then holds.
	pub async fn set_property(
		&self,
		name: &str,
		value: Value,
	) -> Result<Value> {
		self.call(Realm::Page, Self::SET_PROPERTY, vec![name.into(), value])
			.await
	}

	/// The element's `innerHTML`.
	pub async fn inner_html(&self) -> Result<String> {
		self.read(Self::INNER_HTML, default())
			.await?
			.xmap(optional_text)
			.ok_or_else(|| bevyhow!("the element has no innerHTML"))
	}

	/// Set the element's `innerHTML`.
	pub async fn set_inner_html(&self, html: &str) -> Result {
		self.read(Self::SET_INNER_HTML, vec![html.into()]).await?;
		Ok(())
	}

	/// The element's text as it is rendered, its `innerText`.
	pub async fn inner_text(&self) -> Result<String> {
		self.read(Self::INNER_TEXT, default())
			.await?
			.xmap(optional_text)
			.ok_or_else(|| bevyhow!("the element has no innerText"))
	}

	/// Set the element's `innerText`.
	pub async fn set_inner_text(&self, text: &str) -> Result {
		self.read(Self::SET_INNER_TEXT, vec![text.into()]).await?;
		Ok(())
	}

	/// The element's `textContent`, rendered or not.
	pub async fn text_content(&self) -> Result<Option<String>> {
		self.read(Self::TEXT_CONTENT, default())
			.await?
			.xmap(optional_text)
			.xok()
	}

	/// The viewport-relative bounding rect (`getBoundingClientRect`), in css px.
	/// The layout-assertion primitive: an overlay proves itself by overlapping
	/// the box it covers, a squeezed column by its width.
	pub async fn bounding_rect(&self) -> Result<Rect> {
		self.rect(Self::BOUNDING_RECT).await
	}

	/// Capture just this element as png bytes, scrolled into view or not.
	pub async fn screenshot(&self) -> Result<Bytes> {
		let clip = self.rect(Self::PAGE_RECT).await?;
		self.page
			.screenshot_with_options(&ScreenshotOptions {
				clip: Some(clip),
				..ScreenshotOptions::full_page()
			})
			.await
	}

	/// The rect whose left, top, right and bottom `function` answers.
	async fn rect(&self, function: PageFunction) -> Result<Rect> {
		let sides = self
			.read(function, default())
			.await?
			.as_list()?
			.iter()
			.map(|side| side.as_f64().map(|side| side as f32))
			.collect::<Result<Vec<_>, _>>()?;
		match sides.as_slice() {
			[left, top, right, bottom] => {
				Rect::new(*left, *top, *right, *bottom).xok()
			}
			_ => bevybail!("the element answered no bounding rect"),
		}
	}
}

/// What the handle asks of a page.
impl WebElement {
	pub(super) const FUNCTIONS: [PageFunction; 12] = [
		Self::GET_ATTRIBUTE,
		Self::SET_ATTRIBUTE,
		Self::REMOVE_ATTRIBUTE,
		Self::GET_PROPERTY,
		Self::SET_PROPERTY,
		Self::INNER_HTML,
		Self::SET_INNER_HTML,
		Self::INNER_TEXT,
		Self::SET_INNER_TEXT,
		Self::TEXT_CONTENT,
		Self::BOUNDING_RECT,
		Self::PAGE_RECT,
	];
	const GET_ATTRIBUTE: PageFunction = PageFunction::new(
		"beet/get-attribute",
		"function(name){ return this.getAttribute(name); }",
	);
	const SET_ATTRIBUTE: PageFunction = PageFunction::new(
		"beet/set-attribute",
		"function(name, value){ this.setAttribute(name, value); }",
	);
	const REMOVE_ATTRIBUTE: PageFunction = PageFunction::new(
		"beet/remove-attribute",
		"function(name){ this.removeAttribute(name); }",
	);
	const GET_PROPERTY: PageFunction = PageFunction::new(
		"beet/get-property",
		"function(name){ return this[name]; }",
	);
	const SET_PROPERTY: PageFunction = PageFunction::new(
		"beet/set-property",
		"function(name, value){ this[name] = value; return this[name]; }",
	);
	const INNER_HTML: PageFunction = PageFunction::new(
		"beet/inner-html",
		"function(){ return this.innerHTML; }",
	);
	const SET_INNER_HTML: PageFunction = PageFunction::new(
		"beet/set-inner-html",
		"function(html){ this.innerHTML = html; }",
	);
	const INNER_TEXT: PageFunction = PageFunction::new(
		"beet/inner-text",
		"function(){ return this.innerText; }",
	);
	const SET_INNER_TEXT: PageFunction = PageFunction::new(
		"beet/set-inner-text",
		"function(text){ this.innerText = text; }",
	);
	const TEXT_CONTENT: PageFunction = PageFunction::new(
		"beet/text-content",
		"function(){ return this.textContent; }",
	);
	const BOUNDING_RECT: PageFunction = PageFunction::new(
		"beet/bounding-rect",
		"function(){ const box = this.getBoundingClientRect(); \
			 return [box.left, box.top, box.right, box.bottom]; }",
	);
	const PAGE_RECT: PageFunction = PageFunction::new(
		"beet/page-rect",
		"function(){ const box = this.getBoundingClientRect(); \
				 return [box.left + scrollX, box.top + scrollY, \
				 box.right + scrollX, box.bottom + scrollY]; }",
	);
}

/// The text a script answered, `None` where it answered none.
fn optional_text(value: Value) -> Option<String> {
	value.as_str().ok().map(str::to_string)
}
