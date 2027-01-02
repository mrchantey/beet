//! DOM helpers for working with `web_sys::Document` in a cohesive, extension-free style.
//!
//! This module provides small, focused functions that wrap common DOM patterns.
//! Functions are named to read clearly at call-sites and return typed elements
//! whenever possible.
//!
//! Design:
//! - Prefer simple, ergonomic free functions over ad-hoc extension traits.
//! - Panic on missing `window`/`document` (tests run in a DOM-enabled wasm environment).
//! - Return `Result<_, JsValue>` only when interacting with DOM APIs that already return errors (e.g., creating script/link elements).
//!
//! Examples
//!
//! Create and append a div to the body:
//! ```
//! use beet_core::web_utils::document_ext::*;
//! let div = create_div();
//! div.set_inner_html("hello");
//! append_child(&div);
//! ```
//!
//! Find a typed element via CSS selector:
//! ```
//! use beet_core::web_utils::document_ext::*;
//! let div = create_div();
//! div.set_id("my-div");
//! append_child(&div);
//! let found = query_selector::<web_sys::HtmlDivElement>("#my-div").unwrap();
//! assert_eq!(found.id(), "my-div");
//! ```
//!
//! Add a style to the page head:
//! ```
//! use beet_core::web_utils::document_ext::*;
//! let link = add_style_src_to_head("data:text/css,body{display:block}").unwrap();
//! assert_eq!(link.rel(), "stylesheet");
//! ```

use crate::prelude::*;
use std::cell::Cell;
use std::rc::Rc;
use futures_lite::future::race;
use wasm_bindgen::JsCast;
use wasm_bindgen::JsValue;
use web_sys::Document;
use web_sys::Event;
use web_sys::HtmlAnchorElement;
use web_sys::HtmlButtonElement;
use web_sys::HtmlCanvasElement;
use web_sys::HtmlDivElement;
use web_sys::HtmlElement;
use web_sys::HtmlHeadElement;
use web_sys::HtmlInputElement;
use web_sys::HtmlLinkElement;
use web_sys::HtmlParagraphElement;
use web_sys::HtmlScriptElement;
use web_sys::KeyboardEvent;
use web_sys::MouseEvent;
use web_sys::Node;
use web_sys::Window;

/// The moments a page is worth bringing up to date: shown again after being
/// hidden, ie its tab returned to or a phone woken, and back online.
pub fn shown_listener() -> HtmlEventListener<Event> {
	HtmlEventListener::queue()
		.listen_filtered("visibilitychange", document(), |_| {
			!document().hidden()
		})
		.listen("online", window())
}

/// Whether the page is being left, as it is heard from the first
/// [`listen`](Self::listen). A browser may break off a page's connections
/// before the page is gone, ie Firefox its requests and its websockets, which
/// is no fault of theirs.
pub struct LeavingPage {
	/// When the page last began to be left.
	since: Rc<Cell<Option<Instant>>>,
	_listener: Option<HtmlEventHandler>,
}

impl LeavingPage {
	/// How long a page being left may take to be gone.
	const GONE_WITHIN: Duration = Duration::from_secs(5);

	/// Hear the page being left from now on, which a worker, having no page,
	/// never is.
	pub fn listen() { LEAVING_PAGE.with(|_| {}) }

	/// Wait, where the page is being left, until it would be gone: what a lost
	/// connection calls before saying so, a page that is gone never saying it
	/// and one that stays after all, ie as a link downloads, saying it late.
	pub async fn outlast() {
		let left = LEAVING_PAGE
			.with(|page| page.since.get())
			.map(|since| Self::GONE_WITHIN.saturating_sub(since.elapsed()))
			.filter(|left| !left.is_zero());
		if let Some(left) = left {
			time_ext::sleep(left).await;
		}
	}

	fn new() -> Self {
		let since = Rc::new(Cell::new(None));
		let listener = web_sys::window().map(|window| {
			let since = since.clone();
			HtmlEventHandler::new("beforeunload", window, move |_| {
				since.set(Some(Instant::now()))
			})
		});
		Self {
			since,
			_listener: listener,
		}
	}
}

thread_local! {
	static LEAVING_PAGE: LeavingPage = LeavingPage::new();
}

/// Return the browser `Window` global.
pub fn window() -> Window { web_sys::window().unwrap() }

/// The origin the page was served from, ie `http://127.0.0.1:8337`.
pub fn origin() -> Result<String> {
	window()
		.location()
		.origin()
		.map_err(|err| bevyhow!("the page has no origin: {err:?}"))
}

/// The tab's address within its origin, its path and query, ie
/// `/docs?tab=home`.
pub fn location_path() -> String {
	let location = window().location();
	format!(
		"{}{}",
		location.pathname().unwrap_or_default(),
		location.search().unwrap_or_default()
	)
}

/// The tab's fragment with its `#`, empty where it has none.
pub fn location_hash() -> String {
	window().location().hash().unwrap_or_default()
}

/// The tab's whole address, its query and fragment with it.
pub fn location_href() -> Result<String> {
	window()
		.location()
		.href()
		.map_err(|err| bevyhow!("the page has no address: {err:?}"))
}

/// Leave the page for `url`, which the tab's back button returns from.
pub fn assign_location(url: &str) -> Result {
	window()
		.location()
		.assign(url)
		.map_err(|err| bevyhow!("the page would not leave for `{url}`: {err:?}"))
}

/// Leave the page for `url` in its place, so the tab's back button never
/// returns to it.
pub fn replace_location(url: &str) -> Result {
	window()
		.location()
		.replace(url)
		.map_err(|err| bevyhow!("the page would not leave for `{url}`: {err:?}"))
}

/// Set the attribute `name` on the page's root element, `<html>`, to
/// `value`.
pub fn set_root_attribute(name: &str, value: &str) -> Result {
	document()
		.document_element()
		.ok_or_else(|| bevyhow!("the page has no root element"))?
		.set_attribute(name, value)
		.map_err(|err| bevyhow!("`{name}` was refused: {err:?}"))
}

/// Return the current document.
pub fn document() -> Document { window().document().unwrap() }

/// The page's [`MediaDevices`](web_sys::MediaDevices), erroring with remedies
/// when unavailable.
///
/// Browsers expose `navigator.mediaDevices` only in a secure context: https,
/// `localhost` or `127.0.0.1`. A page served over plain http on a LAN address
/// (eg a phone opening `http://192.168.x.x:8337`) gets `undefined`, which
/// otherwise surfaces as a cryptic `TypeError` deep inside `getUserMedia`.
pub fn media_devices() -> Result<web_sys::MediaDevices> {
	let window = window();
	let devices = window.navigator().media_devices().map_jserr()?;
	if !window.is_secure_context() || devices.is_undefined() {
		bevybail!(
			"navigator.mediaDevices is unavailable: camera/microphone access \
			requires a secure context (https, localhost or 127.0.0.1) and this \
			page's origin is insecure. Remedies: serve over https by adding a \
			`Tls` component to the http and socket servers (requires the \
			`secure` feature), open https://<host>:<port> and accept the \
			one-time certificate warning; or open the page on the serving \
			machine via localhost"
		);
	}
	Ok(devices)
}

/// Return the `<head>` element of the current document.
pub fn head() -> HtmlHeadElement { document().head().unwrap() }

/// Return the `<body>` element of the current document.
pub fn body() -> HtmlElement { document().body().unwrap() }

/// Append a node to the end of `<body>`.
pub fn append_child(node: &Node) { body().append_child(node).unwrap(); }

/// Remove all children from `<body>`.
pub fn clear_body() {
	let body_el = body();
	while let Some(child) = body_el.first_child() {
		body_el.remove_child(&child).unwrap();
	}
}

/// Query the document and, if found, downcast the element to `T`.
///
/// Returns `None` if no element matches the selector.
pub fn query_selector<T>(selector: &str) -> Option<T>
where
	T: JsCast,
{
	document()
		.query_selector(selector)
		.unwrap()
		.map(|el| el.dyn_into::<T>().unwrap())
}

/// [`query_selector`] with a poll: wait until `selector` matches, the in-page
/// counterpart of the webdriver's auto-waiting `find`. Requires a runner that
/// yields to the js event loop between attempts.
#[cfg(feature = "std")]
pub async fn get<T>(selector: &str) -> crate::prelude::Result<T>
where
	T: JsCast,
{
	use crate::prelude::*;
	poll_ext::poll_result(|| {
		query_selector::<T>(selector)
			.ok_or_else(|| bevyhow!("no element matching {selector:?}"))
	})
	.await
}

/// Create an `HtmlElement` with the provided tag name.
pub fn create_element(local_name: &str) -> HtmlElement {
	document()
		.create_element(local_name)
		.unwrap()
		.dyn_into()
		.unwrap()
}

/// Create a typed anchor element.
pub fn create_anchor() -> HtmlAnchorElement {
	document().create_element("a").unwrap().dyn_into().unwrap()
}

/// Create a typed canvas element.
pub fn create_canvas() -> HtmlCanvasElement {
	document()
		.create_element("canvas")
		.unwrap()
		.dyn_into()
		.unwrap()
}

/// Create a typed div element.
pub fn create_div() -> HtmlDivElement {
	document()
		.create_element("div")
		.unwrap()
		.dyn_into()
		.unwrap()
}

/// Create a typed input element.
pub fn create_input() -> HtmlInputElement {
	document()
		.create_element("input")
		.unwrap()
		.dyn_into()
		.unwrap()
}

/// Create a typed button element.
pub fn create_button() -> HtmlButtonElement {
	document()
		.create_element("button")
		.unwrap()
		.dyn_into()
		.unwrap()
}

/// Await the user's first interaction with the document (mousedown, scroll, or keydown).
/// Implemented using a Stream-based HtmlEventListener and racing the first next() without polling.
pub async fn await_interaction() {
	// Create three event streams on the window
	let mut on_click = HtmlEventListener::<MouseEvent>::new("mousedown");
	let mut on_scroll = HtmlEventListener::<Event>::new("scroll");
	let mut on_key = HtmlEventListener::<KeyboardEvent>::new("keydown");

	// Race the first event from any of the streams
	let click = async {
		on_click.next().await;
	};
	let scroll = async {
		on_scroll.next().await;
	};
	let key = async {
		on_key.next().await;
	};
	let _ = race(click, race(scroll, key)).await;
}

/// Create a typed paragraph element.
pub fn create_paragraph() -> HtmlParagraphElement {
	document().create_element("p").unwrap().dyn_into().unwrap()
}

/// Create a `<script src="...">` in the `<head>`.
///
/// Returns the created `HtmlScriptElement`.
pub fn add_script_src_to_head(src: &str) -> Result<HtmlScriptElement, JsValue> {
	let el = document()
		.create_element("script")?
		.dyn_into::<HtmlScriptElement>()?;
	el.set_src(src);
	el.set_type("text/javascript");
	head().append_child(&el)?;
	Ok(el)
}

/// Create a `<link rel="stylesheet" href="...">` in the `<head>`.
///
/// Returns the created `HtmlLinkElement`.
pub fn add_style_src_to_head(src: &str) -> Result<HtmlLinkElement, JsValue> {
	let el = document()
		.create_element("link")?
		.dyn_into::<HtmlLinkElement>()?;
	el.set_href(src);
	el.set_rel("stylesheet");
	el.set_type("text/css");
	head().append_child(&el)?;
	Ok(el)
}

#[cfg(test)]
mod tests {
	use crate::prelude::*;
	use web_sys::HtmlDivElement;
	use web_sys::HtmlLinkElement;
	use web_sys::HtmlScriptElement;

	#[crate::test(browser)]
	fn runs_in_wasm() {
		// This ensures the test harness can reach the DOM.
		let _ = document_ext::document();
		let _ = document_ext::head();
		let _ = document_ext::body();
	}

	#[crate::test(browser)]
	fn creates_and_appends_div() {
		let div = document_ext::create_div();
		div.set_id("greeting");
		div.set_inner_html("hello");
		document_ext::append_child(&div);

		let found = document_ext::query_selector::<HtmlDivElement>("#greeting")
			.unwrap();
		found.inner_html().xpect_eq("hello");
	}

	#[crate::test(browser)]
	async fn adds_script_and_style() {
		let _script = document_ext::add_script_src_to_head(
			"data:text/javascript,window.__beet_flag=1",
		)
		.unwrap();
		let _style = document_ext::add_style_src_to_head(
			"data:text/css,body{outline:0}",
		)
		.unwrap();

		let script_el =
			document_ext::query_selector::<HtmlScriptElement>("head script");
		let style_el = document_ext::query_selector::<HtmlLinkElement>(
			"head link[rel='stylesheet']",
		);

		script_el.is_some().xpect_true();
		style_el.is_some().xpect_true();
	}
}
