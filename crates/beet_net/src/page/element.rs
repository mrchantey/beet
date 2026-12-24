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

	/// Call a JavaScript `function` with `this` bound to the element, answering
	/// as [`Page::call`] does.
	pub async fn call(
		&self,
		realm: Realm,
		function: &str,
		args: Vec<Value>,
	) -> Result<Value> {
		self.page
			.provider()
			.call(realm, function.into(), Some(self.node.clone()), args)
			.await
	}

	/// [`Self::call`] through the realm the handles read by.
	pub(super) async fn read(
		&self,
		function: &str,
		args: Vec<Value>,
	) -> Result<Value> {
		self.call(self.page.reading_realm(), function, args).await
	}

	/// Get an attribute value (None if absent).
	pub async fn get_attribute(&self, name: &str) -> Result<Option<String>> {
		self.read("function(name){ return this.getAttribute(name); }", vec![
			name.into(),
		])
		.await?
		.xmap(optional_text)
		.xok()
	}

	/// Set an attribute value.
	pub async fn set_attribute(&self, name: &str, value: &str) -> Result {
		self.read(
			"function(name, value){ this.setAttribute(name, value); }",
			vec![name.into(), value.into()],
		)
		.await?;
		Ok(())
	}

	/// Remove an attribute if present.
	pub async fn remove_attribute(&self, name: &str) -> Result {
		self.read("function(name){ this.removeAttribute(name); }", vec![
			name.into(),
		])
		.await?;
		Ok(())
	}

	/// Get a JavaScript property as the page's own scripts see it, one they
	/// defined included, as plain data.
	pub async fn get_property(&self, name: &str) -> Result<Value> {
		self.call(Realm::Page, "function(name){ return this[name]; }", vec![
			name.into(),
		])
		.await
	}

	/// Set a JavaScript property as the page's own scripts do, answering what
	/// it then holds.
	pub async fn set_property(
		&self,
		name: &str,
		value: Value,
	) -> Result<Value> {
		self.call(
			Realm::Page,
			"function(name, value){ this[name] = value; return this[name]; }",
			vec![name.into(), value],
		)
		.await
	}

	/// The element's `innerHTML`.
	pub async fn inner_html(&self) -> Result<String> {
		self.read("function(){ return this.innerHTML; }", default())
			.await?
			.xmap(optional_text)
			.ok_or_else(|| bevyhow!("the element has no innerHTML"))
	}

	/// Set the element's `innerHTML`.
	pub async fn set_inner_html(&self, html: &str) -> Result {
		self.read("function(html){ this.innerHTML = html; }", vec![
			html.into(),
		])
		.await?;
		Ok(())
	}

	/// The element's text as it is rendered, its `innerText`.
	pub async fn inner_text(&self) -> Result<String> {
		self.read("function(){ return this.innerText; }", default())
			.await?
			.xmap(optional_text)
			.ok_or_else(|| bevyhow!("the element has no innerText"))
	}

	/// Set the element's `innerText`.
	pub async fn set_inner_text(&self, text: &str) -> Result {
		self.read("function(text){ this.innerText = text; }", vec![
			text.into(),
		])
		.await?;
		Ok(())
	}

	/// The element's `textContent`, rendered or not.
	pub async fn text_content(&self) -> Result<Option<String>> {
		self.read("function(){ return this.textContent; }", default())
			.await?
			.xmap(optional_text)
			.xok()
	}

	/// The viewport-relative bounding rect (`getBoundingClientRect`), in css px.
	/// The layout-assertion primitive: an overlay proves itself by overlapping
	/// the box it covers, a squeezed column by its width.
	pub async fn bounding_rect(&self) -> Result<Rect> {
		self.rect(
			"function(){ const box = this.getBoundingClientRect(); \
			 return [box.left, box.top, box.right, box.bottom]; }",
		)
		.await
	}

	/// Capture just this element as png bytes, scrolled into view or not.
	pub async fn screenshot(&self) -> Result<Bytes> {
		let clip = self
			.rect(
				"function(){ const box = this.getBoundingClientRect(); \
				 return [box.left + scrollX, box.top + scrollY, \
				 box.right + scrollX, box.bottom + scrollY]; }",
			)
			.await?;
		self.page
			.screenshot_with_options(&ScreenshotOptions {
				clip: Some(clip),
				..ScreenshotOptions::full_page()
			})
			.await
	}

	/// The rect whose left, top, right and bottom `function` answers.
	async fn rect(&self, function: &str) -> Result<Rect> {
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

/// The text a script answered, `None` where it answered none.
fn optional_text(value: Value) -> Option<String> {
	value.as_str().ok().map(str::to_string)
}
