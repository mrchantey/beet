//! WebElement location via `browsingContext.locateNodes`.
//!
//! [`Page::find`] and friends poll until a match appears (the playwright and
//! cypress auto-wait shape), bounded by [`Page::timeout`];
//! [`Page::query_selector`] in `page.rs` remains the immediate probe.

use super::Page;
use super::WebElement;
use super::*;
use beet_core::prelude::*;
use core::time::Duration;

/// A node locator strategy for `browsingContext.locateNodes`.
#[derive(Debug, Clone)]
pub(crate) enum Locator<'a> {
	/// A css selector, eg `#count`.
	Css(&'a str),
	/// An exact rendered-text match.
	InnerText(&'a str),
}

impl Locator<'_> {
	fn to_json(&self) -> Value {
		match self {
			Self::Css(value) => value!({"type": "css", "value": *value}),
			Self::InnerText(value) => {
				value!({"type": "innerText", "value": *value})
			}
		}
	}
}

/// Issue a single `browsingContext.locateNodes`, returning a [`WebElement`]
/// per matched node, each keeping `timeout` as its auto-wait deadline.
pub(crate) async fn locate_nodes(
	session: &Session,
	context_id: &str,
	locator: &Locator<'_>,
	start_node: Option<&WebElement>,
	max_count: Option<u64>,
	timeout: Duration,
) -> Result<Vec<WebElement>> {
	let mut params = value!({
		"context": context_id,
		"locator": locator.to_json(),
	});
	if let Some(max_count) = max_count {
		params.insert("maxNodeCount", max_count)?;
	}
	if let Some(start_node) = start_node {
		params.insert("startNodes", value!([start_node.shared_ref()?]))?;
	}
	session
		.command("browsingContext.locateNodes", params)
		.await?["result"]["nodes"]
		.as_list()
		.map_err(|_| bevyhow!("locateNodes: missing nodes array"))?
		.iter()
		.map(|node| {
			WebElement::from_node_value(session, context_id, timeout, node)
		})
		.collect::<Result<Vec<_>>>()
}

/// Poll [`locate_nodes`] until at least one node matches, bounded by
/// `timeout`, returning the first match.
///
/// A transient refusal ([`BiDiError::is_transient`]) is retried like a miss
/// until the deadline: a page reloading itself under the locator (a live
/// reload, a form submit) briefly has no document to search, and the driver
/// answers that with an error rather than an empty match. Any other error (a
/// bad selector) fails at once.
///
/// Open-coded rather than through `poll_ext`: an expired deadline has to
/// answer with an error naming the locator, which the generic timeout of
/// [`poll_ext::poll_async_with`] cannot, and the async-closure's
/// higher-ranked environment lifetime has broken `Send` inference for callers
/// whose action futures must be `Send` (rustc's "implementation of `Send` is
/// not general enough").
pub(crate) async fn find_polling(
	session: &Session,
	context_id: &str,
	locator: &Locator<'_>,
	start_node: Option<&WebElement>,
	timeout: Duration,
) -> Result<WebElement> {
	let start = Instant::now();
	loop {
		let expired = start.elapsed() >= timeout;
		let located =
			locate_nodes(
				session,
				context_id,
				locator,
				start_node,
				Some(1),
				timeout,
			)
				.await
				.map(|nodes| nodes.into_iter().next());
		match located {
			Ok(Some(element)) => return Ok(element),
			Ok(None) if expired => {
				bevybail!("no node matching {locator:?}")
			}
			Err(err) if expired => {
				bevybail!("no node matching {locator:?}: {err}")
			}
			Err(err)
				if !err
					.downcast_ref::<BiDiError>()
					.is_some_and(BiDiError::is_transient) =>
			{
				return Err(err);
			}
			_ => time_ext::sleep(poll_ext::DEFAULT_INTERVAL).await,
		}
	}
}

impl Page {
	/// Find the first element matching the css `selector`, polling until one
	/// appears, bounded by [`Page::timeout`].
	pub async fn try_find(&self, selector: &str) -> Result<WebElement> {
		find_polling(
			&self.session,
			&self.context_id,
			&Locator::Css(selector),
			None,
			self.timeout(),
		)
		.await
	}

	/// Find the first element whose rendered text is exactly `text`, polling
	/// until one appears, bounded by [`Page::timeout`].
	pub async fn try_find_text(&self, text: &str) -> Result<WebElement> {
		find_polling(
			&self.session,
			&self.context_id,
			&Locator::InnerText(text),
			None,
			self.timeout(),
		)
		.await
	}

	/// All elements currently matching the css `selector`, without waiting.
	pub async fn try_find_all(
		&self,
		selector: &str,
	) -> Result<Vec<WebElement>> {
		locate_nodes(
			&self.session,
			&self.context_id,
			&Locator::Css(selector),
			None,
			None,
			self.timeout(),
		)
		.await
	}
}

impl WebElement {
	/// Find the first descendant matching the css `selector`, polling until
	/// one appears, bounded by [`Self::timeout`].
	pub async fn try_find(&self, selector: &str) -> Result<WebElement> {
		find_polling(
			self.session(),
			self.context_id(),
			&Locator::Css(selector),
			Some(self),
			self.timeout(),
		)
		.await
	}

	/// All descendants currently matching the css `selector`, without
	/// waiting.
	pub async fn try_find_all(
		&self,
		selector: &str,
	) -> Result<Vec<WebElement>> {
		locate_nodes(
			self.session(),
			self.context_id(),
			&Locator::Css(selector),
			Some(self),
			None,
			self.timeout(),
		)
		.await
	}
}

impl Page {
	/// [`Self::try_find`], panicking on timeout: the test-and-script shape,
	/// so chains read without unwraps.
	#[cfg_attr(feature = "nightly", track_caller)]
	pub async fn find(&self, selector: &str) -> WebElement {
		self.try_find(selector)
			.await
			.unwrap_or_else(|err| panic!("{err}"))
	}

	/// [`Self::try_find_text`], panicking on timeout.
	#[cfg_attr(feature = "nightly", track_caller)]
	pub async fn find_text(&self, text: &str) -> WebElement {
		self.try_find_text(text)
			.await
			.unwrap_or_else(|err| panic!("{err}"))
	}

	/// [`Self::try_find_all`], panicking on error (an empty match is `[]`,
	/// not a panic).
	#[cfg_attr(feature = "nightly", track_caller)]
	pub async fn find_all(&self, selector: &str) -> Vec<WebElement> {
		self.try_find_all(selector)
			.await
			.unwrap_or_else(|err| panic!("{err}"))
	}
}

impl WebElement {
	/// [`Self::try_find`], panicking on timeout.
	#[cfg_attr(feature = "nightly", track_caller)]
	pub async fn find(&self, selector: &str) -> WebElement {
		self.try_find(selector)
			.await
			.unwrap_or_else(|err| panic!("{err}"))
	}

	/// [`Self::try_find_all`], panicking on error.
	#[cfg_attr(feature = "nightly", track_caller)]
	pub async fn find_all(&self, selector: &str) -> Vec<WebElement> {
		self.try_find_all(selector)
			.await
			.unwrap_or_else(|err| panic!("{err}"))
	}
}
