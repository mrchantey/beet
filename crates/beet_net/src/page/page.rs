use crate::prelude::*;
use beet_core::prelude::*;
use bevy::math::UVec2;
use bevy::platform::sync::Arc;
use bytes::Bytes;
use core::time::Duration;

/// A page being worked, whoever drives it, its [`PageProvider`].
///
/// Its finds, clicks and matchers wait for the page, bounded by
/// [`Page::timeout`], while [`Page::locate`] looks once.
#[derive(Clone, Component)]
pub struct Page {
	provider: Arc<dyn PageProvider>,
	/// The auto-wait deadline, which every element found from the page keeps:
	/// 4s by default, under the 5s default test timeout.
	timeout: Duration,
}

impl core::fmt::Debug for Page {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.debug_struct("Page")
			.field("provider", &self.describe())
			.field("timeout", &self.timeout)
			.finish()
	}
}

impl Page {
	/// What the handle asks of a page.
	pub(super) const FUNCTIONS: [PageFunction; 2] = [Self::TITLE, Self::URL];
	const TITLE: PageFunction =
		PageFunction::new("beet/title", "function(){ return document.title; }");
	const URL: PageFunction =
		PageFunction::new("beet/url", "function(){ return location.href; }");

	/// The erased handle over `provider`.
	pub fn new(provider: impl PageProvider) -> Self {
		Self {
			provider: Arc::new(provider),
			timeout: poll_ext::DEFAULT_TIMEOUT,
		}
	}

	/// The auto-wait deadline of the finds, the clicks and the matchers.
	pub fn timeout(&self) -> Duration { self.timeout }

	/// Set the auto-wait deadline of the finds, the clicks and the matchers.
	pub fn with_timeout(mut self, timeout: Duration) -> Self {
		self.set_timeout(timeout);
		self
	}

	/// [`Self::with_timeout`] in place, ie on the page of a test's harness.
	pub fn set_timeout(&mut self, timeout: Duration) -> &mut Self {
		self.timeout = timeout;
		self
	}

	/// What drives the page.
	pub fn provider(&self) -> &dyn PageProvider { self.provider.as_ref() }

	/// The kind of provider, ie `webdriver`.
	pub fn id(&self) -> SmolStr { self.provider.id() }

	/// The page as a log names it.
	pub fn describe(&self) -> String { self.provider.describe() }

	/// Whether the provider has `ability`.
	pub fn supports(&self, ability: PageAbility) -> bool {
		self.provider.supports(ability)
	}

	/// Navigate to `url`, resolving once it has loaded.
	pub async fn navigate(&self, url: &str) -> Result {
		self.provider.navigate(&Url::parse(url)?).await
	}

	/// Lay the page out at a size in css px, so screen-media layout and any
	/// `innerWidth`-driven script render at it.
	pub async fn set_viewport(&self, width: u32, height: u32) -> Result {
		self.provider.set_viewport(UVec2::new(width, height)).await
	}

	/// Run a script among the page's own globals, answering its completion
	/// value as [`Self::call`] answers: what [`value!`] builds compares with it
	/// directly. Refused without [`PageAbility::Evaluate`].
	pub async fn evaluate(&self, script: &str) -> Result<Value> {
		self.provider.evaluate(Realm::Page, script.into()).await
	}

	/// Call `function` with `args`, any promise it returns awaited, answering
	/// as plain data. An exception is an error carrying its text.
	pub async fn call(
		&self,
		realm: Realm,
		function: PageFunction,
		args: Vec<Value>,
	) -> Result<Value> {
		self.provider.call(realm, function, None, args).await
	}

	/// The realm the handles read through: Beet's own where the provider has
	/// one, so a page cannot redefine what it is read by.
	pub(super) fn reading_realm(&self) -> Realm {
		match self.supports(PageAbility::IsolatedRealm) {
			true => Realm::Beet,
			false => Realm::Page,
		}
	}

	/// The document title.
	pub async fn title(&self) -> Result<String> {
		self.call(self.reading_realm(), Self::TITLE, default())
			.await?
			.as_str()
			.map(str::to_string)
			.map_err(|_| bevyhow!("missing document title"))
	}

	/// The page's url, auto-waiting through a navigation: a page mid-navigation
	/// has no document to ask, so a url read right after a click that navigates
	/// tries again rather than fails, bounded by [`Page::timeout`]. Which of the
	/// two urls it answers with is the caller's race; [`Self::wait_for_url`] is
	/// the one that waits for a particular one.
	///
	/// Open-coded rather than through `poll_ext` for the same reasons as
	/// [`Self::poll_for`]: the expired deadline answers with the last read error
	/// rather than a generic timeout.
	pub async fn current_url(&self) -> Result<String> {
		let clock = OwnClock::start();
		loop {
			let expired = clock.elapsed() >= self.timeout;
			match self.read_url().await {
				Ok(url) => return url.xok(),
				Err(err) if expired || !BrowserError::is_stale(&err) => {
					return Err(err);
				}
				Err(_) => time_ext::sleep(poll_ext::DEFAULT_INTERVAL).await,
			}
		}
	}

	/// Poll the url until `predicate` holds, bounded by `timeout`, answering
	/// the url that satisfied it: the wait after a click that navigates, for
	/// a destination named by a property rather than a full string (left the
	/// login page, reached the dashboard). A stale read is a miss, as in
	/// [`Self::current_url`]; the error names the last url seen, so a wait
	/// that expires says where it got stuck.
	pub async fn wait_for_url(
		&self,
		timeout: Duration,
		predicate: impl Send + Fn(&str) -> bool,
	) -> Result<String> {
		let clock = OwnClock::start();
		let mut last = None;
		loop {
			let expired = clock.elapsed() >= timeout;
			match self.read_url().await {
				Ok(url) if predicate(&url) => return url.xok(),
				Ok(url) => last = Some(url),
				Err(err) if !BrowserError::is_stale(&err) => return Err(err),
				Err(_) => {}
			}
			if expired {
				bevybail!(
					"url did not satisfy the predicate within {timeout:?}: {}",
					match &last {
						Some(url) => format!("still at {url}"),
						None => "no url was read".to_string(),
					}
				);
			}
			time_ext::sleep(poll_ext::DEFAULT_INTERVAL).await;
		}
	}

	/// One `location.href` read, the probe both url methods poll.
	async fn read_url(&self) -> Result<String> {
		self.call(self.reading_realm(), Self::URL, default())
			.await?
			.as_str()
			.map(str::to_string)
			.map_err(|_| bevyhow!("missing location.href value"))
	}

	/// The element at a node this page's provider named, ie a
	/// [`PageChange::node`].
	pub fn element(&self, node: NodeRef) -> WebElement {
		WebElement::new(self.clone(), node)
	}

	/// Every element matching `locator` now, without waiting.
	pub async fn locate(
		&self,
		locator: impl Into<Locator>,
	) -> Result<Vec<WebElement>> {
		self.locate_within(locator.into(), None, None).await
	}

	/// Find the first element matching `locator`, polling until one appears,
	/// bounded by [`Page::timeout`].
	pub async fn try_find(
		&self,
		locator: impl Into<Locator>,
	) -> Result<WebElement> {
		self.poll_for(&locator.into(), None).await
	}

	/// Find the first element whose rendered text is exactly `text`, polling
	/// until one appears, bounded by [`Page::timeout`].
	pub async fn try_find_text(&self, text: &str) -> Result<WebElement> {
		self.try_find(Locator::text(text)).await
	}

	/// [`Self::try_find`], panicking on timeout: the test-and-script shape,
	/// so chains read without unwraps.
	#[cfg_attr(feature = "nightly", track_caller)]
	pub async fn find(&self, locator: impl Into<Locator>) -> WebElement {
		self.try_find(locator)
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

	/// [`Self::locate`], panicking on error (an empty match is `[]`, not a
	/// panic).
	#[cfg_attr(feature = "nightly", track_caller)]
	pub async fn find_all(
		&self,
		locator: impl Into<Locator>,
	) -> Vec<WebElement> {
		self.locate(locator)
			.await
			.unwrap_or_else(|err| panic!("{err}"))
	}

	/// Report the elements matching `locator`: those there now, then each as it
	/// is added or its text changes, see [`PageProvider::watch`].
	/// [`Self::element`] reaches one.
	pub async fn watch(
		&self,
		locator: impl Into<Locator>,
	) -> Result<PageChanges> {
		self.provider.watch(locator.into()).await
	}

	/// The elements matching `locator` now, among the descendants of `within`.
	pub(super) async fn locate_within(
		&self,
		locator: Locator,
		within: Option<NodeRef>,
		limit: Option<u32>,
	) -> Result<Vec<WebElement>> {
		self.provider
			.locate(locator, within, limit)
			.await?
			.into_iter()
			.map(|node| self.element(node))
			.collect::<Vec<_>>()
			.xok()
	}

	/// Poll until a node matches, bounded by [`Page::timeout`], answering the
	/// first.
	///
	/// A [`BrowserError::Stale`] is a miss until the deadline: a page reloading
	/// itself under the locator (a live reload, a form submit) briefly has no
	/// document to search. Any other error (a bad selector) fails at once.
	///
	/// Open-coded rather than through `poll_ext`: an expired deadline has to
	/// answer with an error naming the locator, which the generic timeout of
	/// [`poll_ext::poll_async_with`] cannot, and the async-closure's
	/// higher-ranked environment lifetime has broken `Send` inference for callers
	/// whose action futures must be `Send` (rustc's "implementation of `Send` is
	/// not general enough").
	pub(super) async fn poll_for(
		&self,
		locator: &Locator,
		within: Option<NodeRef>,
	) -> Result<WebElement> {
		let clock = OwnClock::start();
		loop {
			let expired = clock.elapsed() >= self.timeout;
			let located = self
				.locate_within(locator.clone(), within.clone(), Some(1))
				.await
				.map(|nodes| nodes.into_iter().next());
			match located {
				Ok(Some(element)) => return Ok(element),
				Ok(None) if expired => {
					bevybail!("no node matching {locator:?}")
				}
				Err(err) if !BrowserError::is_stale(&err) => return Err(err),
				Err(err) if expired => {
					bevybail!("no node matching {locator:?}: {err}")
				}
				_ => time_ext::sleep(poll_ext::DEFAULT_INTERVAL).await,
			}
		}
	}

	/// Every cookie the browser holds, whatever the host. Scope with
	/// [`Cookies::for_host`].
	pub async fn cookies(&self) -> Result<Cookies> {
		self.provider
			.cookies()
			.await?
			.into_iter()
			.collect::<Cookies>()
			.xok()
	}

	/// Capture the viewport as png bytes.
	pub async fn screenshot(&self) -> Result<Bytes> {
		self.screenshot_with_options(&default()).await
	}

	/// Capture with custom options as png bytes.
	pub async fn screenshot_with_options(
		&self,
		options: &ScreenshotOptions,
	) -> Result<Bytes> {
		self.provider.screenshot(options.clone()).await
	}

	/// Export the page as a pdf with the default options.
	pub async fn export_pdf(&self) -> Result<Bytes> {
		self.export_pdf_with_options(&default()).await
	}

	/// Export the page as a pdf.
	pub async fn export_pdf_with_options(
		&self,
		options: &PdfOptions,
	) -> Result<Bytes> {
		self.provider.export_pdf(options.clone()).await
	}
}
