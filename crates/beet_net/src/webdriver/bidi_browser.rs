use super::*;
use crate::prelude::*;
use beet_core::exports::async_channel;
use beet_core::exports::futures_lite::stream;
use beet_core::prelude::*;
use std::collections::VecDeque;
use std::sync::Arc;

/// A [`BrowserProvider`] over a WebDriver BiDi [`Session`], its tabs the
/// session's top-level browsing contexts.
///
/// A tab [moves](TabChange::Moved) as a document loads and as a script or a
/// fragment changes its url.
#[derive(Clone, Get)]
pub struct BidiBrowser {
	/// The session it is driven through.
	session: Session,
	/// The driver it owns, closed with its last clone.
	#[get(skip)]
	#[expect(dead_code, reason = "held for its drop")]
	driver: Option<Arc<DriverSession>>,
}

impl BidiBrowser {
	/// The browser of a session another owns.
	pub fn new(session: Session) -> Self {
		Self {
			session,
			driver: None,
		}
	}

	/// Start a driver for `client` and open a session on it, both closed with
	/// this browser's last clone.
	pub async fn launch(
		client: Client,
		opts: NewSessionOptions,
	) -> Result<Self> {
		let driver = DriverSession::launch(client, opts).await?;
		Self {
			session: driver.session().clone(),
			driver: Some(Arc::new(driver)),
		}
		.xok()
	}
}

impl BrowserProvider for BidiBrowser {
	fn box_clone(&self) -> Box<dyn BrowserProvider> { Box::new(self.clone()) }

	fn id(&self) -> SmolStr { "webdriver".into() }

	fn describe(&self) -> String {
		format!("a WebDriver browser, session {}", self.session.id())
	}

	fn open(&self, url: &Url, focus: bool) -> SendBoxedFuture<Result<TabId>> {
		let (session, url) = (self.session.clone(), url.clone());
		Box::pin(async move {
			let created = session
				.command(
					"browsingContext.create",
					value!({ "type": "tab", "background": !focus }),
				)
				.await?;
			let context = created["result"]["context"].as_str()?;
			BidiPage::new(session.clone(), context)
				.navigate(&url)
				.await?;
			TabId::new(context).xok()
		})
	}

	fn close(&self, tab: &TabId) -> SendBoxedFuture<Result> {
		let (session, tab) = (self.session.clone(), tab.clone());
		Box::pin(async move {
			session
				.command(
					"browsingContext.close",
					value!({ "context": tab.as_str() }),
				)
				.await?;
			Ok(())
		})
	}

	fn changes(&self) -> SendBoxedFuture<Result<TabChanges>> {
		let session = self.session.clone();
		Box::pin(async move {
			// listen before looking, so no tab slips between the two
			let events = session.events("browsingContext.");
			session.subscribe(&BidiTabs::EVENTS, None).await?;
			let tree = session
				.command("browsingContext.getTree", value!({"maxDepth": 0}))
				.await?;
			let mut tabs = BidiTabs {
				session,
				events,
				open: default(),
				pending: default(),
			};
			for context in tree["result"]["contexts"].as_list()? {
				tabs.opened(context).await?;
			}
			tabs.into_changes().xok()
		})
	}
}

/// One [`BrowserProvider::changes`].
struct BidiTabs {
	session: Session,
	/// Every `browsingContext` event of the session.
	events: async_channel::Receiver<Value>,
	/// The tabs told of and not yet closed.
	open: HashSet<TabId>,
	pending: VecDeque<TabChange>,
}

impl BidiTabs {
	const EVENTS: [&'static str; 5] = [
		"browsingContext.contextCreated",
		"browsingContext.contextDestroyed",
		"browsingContext.load",
		"browsingContext.fragmentNavigated",
		"browsingContext.historyUpdated",
	];

	/// Tell of a context that is a tab, once.
	async fn opened(&mut self, context: &Value) -> Result {
		// a frame, whose parent is its page
		if context["parent"].as_str().is_ok() {
			return Ok(());
		}
		let tab = self.tab(context).await?;
		if self.open.insert(tab.id.clone()) {
			self.pending.push_back(TabChange::Opened {
				page: Page::new(BidiPage::new(
					self.session.clone(),
					tab.id.as_str(),
				)),
				tab,
			});
		}
		Ok(())
	}

	/// The tab of a context and the url it is at. One already navigating on has
	/// no title yet, and is told of again once it loads.
	async fn tab(&self, context: &Value) -> Result<Tab> {
		let id = context["context"].as_str()?;
		Tab {
			id: TabId::new(id),
			url: Url::coerce(context["url"].as_str()?),
			title: Page::new(BidiPage::new(self.session.clone(), id))
				.title()
				.await
				.unwrap_or_default()
				.into(),
		}
		.xok()
	}

	/// Take in one event.
	async fn receive(&mut self, event: Value) -> Result {
		let params = &event["params"];
		match event["method"].as_str()? {
			"browsingContext.contextCreated" => self.opened(params).await?,
			"browsingContext.contextDestroyed" => {
				let id = TabId::new(params["context"].as_str()?);
				if self.open.remove(&id) {
					self.pending.push_back(TabChange::Closed(id));
				}
			}
			"browsingContext.load"
			| "browsingContext.fragmentNavigated"
			| "browsingContext.historyUpdated" => {
				let id = TabId::new(params["context"].as_str()?);
				if self.open.contains(&id) {
					let tab = self.tab(params).await?;
					self.pending.push_back(TabChange::Moved(tab));
				}
			}
			_ => {}
		}
		Ok(())
	}

	/// The changes, ending with the session.
	fn into_changes(self) -> TabChanges {
		Box::pin(stream::unfold(Some(self), |tabs| async move {
			let mut tabs = tabs?;
			loop {
				if let Some(change) = tabs.pending.pop_front() {
					return Some((Ok(change), Some(tabs)));
				}
				let event = tabs.events.recv().await.ok()?;
				if let Err(err) = tabs.receive(event).await {
					return Some((Err(err), None));
				}
			}
		}))
	}
}

#[cfg(test)]
mod test {
	use super::*;
	use crate::webdriver::test_fixtures;

	async fn passes_the_suite(driver: Driver) {
		if !test_fixtures::installed(driver).await {
			return;
		}
		let browser = BidiBrowser::launch(
			test_fixtures::client().with_driver(driver),
			default(),
		)
		.await
		.unwrap();
		page_test::run(Browser::new(browser), test_fixtures::serve_pages())
			.await;
	}

	#[beet_core::test(timeout_ms = 120_000)]
	#[ignore = "smoketest"]
	async fn chromium_passes_the_page_suite() {
		passes_the_suite(Driver::Chromedriver).await;
	}

	#[beet_core::test(timeout_ms = 120_000)]
	#[ignore = "smoketest"]
	async fn firefox_passes_the_page_suite() {
		passes_the_suite(Driver::Geckodriver).await;
	}

	/// A tab the page itself opened is followed as any other, and once the
	/// browser has closed nothing of it is left on its entity.
	#[beet_core::test(timeout_ms = 60_000)]
	#[ignore = "smoketest"]
	async fn follows_a_popup_until_the_browser_closes() {
		let page = test_fixtures::visit(&test_fixtures::page_url(
			"popup",
			"<h1>Opener</h1>",
		))
		.await;
		let mut app = App::new();
		app.add_plugins((MinimalPlugins, AsyncPlugin));
		let entity = app.world_mut().spawn(page.browser()).id();
		let mut tabs = async |count: usize| {
			for _ in 0..1000 {
				AsyncRunner::step(&mut app).await;
				let open = app
					.world_mut()
					.with_state::<Query<&Tab>, _>(|tabs| tabs.iter().count());
				if open == count {
					return app.world().get::<Browser>(entity).is_some();
				}
				time_ext::sleep(Duration::from_millis(5)).await;
			}
			panic!("never had {count} tabs")
		};
		tabs(1).await.xpect_true();
		page.evaluate("window.open('about:blank'); null")
			.await
			.unwrap();
		tabs(2).await.xpect_true();
		page.kill().await.unwrap();
		// the component goes in the same step as the last tab
		tabs(0).await.xpect_false();
	}
}
