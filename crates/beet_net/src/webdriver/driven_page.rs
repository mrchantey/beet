use super::*;
use crate::prelude::*;
use beet_core::prelude::*;

/// A page and the browser started for it, as one value: the driver process, its
/// session and the first tab, [`Deref`](core::ops::Deref)ing to [`Page`]. What
/// a test or a script holds, where a [`WebDriverBrowser`] is declared.
///
/// Beside the page is what only a driver has: the console, network and response
/// collectors, and the [`session`](Self::session) they read.
pub struct DrivenPage {
	driver: DriverSession,
	bidi: BidiPage,
	page: Page,
}

impl DrivenPage {
	/// Spawn a default (chromium, headless) driver and open a session without
	/// navigating (`about:blank`), eg to attach collectors before the first
	/// navigation.
	pub async fn new() -> Result<Self> {
		Self::new_with(Client::default()).await
	}

	/// [`Self::new`] with a custom `client` (ports, driver, log level).
	pub async fn new_with(client: Client) -> Result<Self> {
		Self::new_with_opts(client, default()).await
	}

	/// [`Self::new_with`] with custom session options (headless, gpu, extra
	/// browser flags), eg a WebGPU-granting chrome via
	/// `NewSessionOptions::default().with_disable_gpu(false).with_extra_args(..)`.
	pub async fn new_with_opts(
		client: Client,
		opts: NewSessionOptions,
	) -> Result<Self> {
		let driver = DriverSession::launch(client, opts).await?;
		let bidi = BidiPage::first(driver.session().clone()).await?;
		Self {
			driver,
			page: Page::new(bidi.clone()),
			bidi,
		}
		.xok()
	}

	/// Spawn a default (chromium, headless) driver and visit `url`.
	pub async fn visit(url: &str) -> Result<Self> {
		Self::visit_with(Client::default(), url).await
	}

	/// Spawn a driver for `client` (custom ports, driver, log level) and
	/// visit `url`.
	pub async fn visit_with(client: Client, url: &str) -> Result<Self> {
		let page = Self::new_with(client).await?;
		page.navigate(url).await?;
		Ok(page)
	}

	/// The page (also reachable through deref).
	pub fn page(&self) -> &Page { &self.page }

	/// The session, for what the handles do not cover.
	pub fn session(&self) -> &Session { self.driver.session() }

	/// The browser it is a tab of, which lives no longer than this.
	pub fn browser(&self) -> Browser {
		Browser::new(BidiBrowser::new(self.session().clone()))
	}

	/// See [`BidiPage::console`].
	pub async fn console(&self) -> Result<Collector<ConsoleEntry>> {
		self.bidi.console().await
	}

	/// See [`BidiPage::network`].
	pub async fn network(&self) -> Result<Collector<RequestEvent>> {
		self.bidi.network().await
	}

	/// See [`BidiPage::responses`].
	pub async fn responses(&self) -> Result<Collector<ResponseEvent>> {
		self.bidi.responses().await
	}

	/// Run `function`, a function declaration's source, in every document
	/// the browser opens from here on, before any script of its own.
	pub async fn add_preload_script(&self, function: &str) -> Result {
		self.session()
			.command(
				"script.addPreloadScript",
				value!({ "functionDeclaration": function }),
			)
			.await?;
		OK
	}

	/// Close the browser, then kill the driver process.
	pub async fn kill(self) -> Result { self.driver.kill().await }
}

impl core::ops::Deref for DrivenPage {
	type Target = Page;
	fn deref(&self) -> &Self::Target { &self.page }
}

impl core::ops::DerefMut for DrivenPage {
	fn deref_mut(&mut self) -> &mut Self::Target { &mut self.page }
}
