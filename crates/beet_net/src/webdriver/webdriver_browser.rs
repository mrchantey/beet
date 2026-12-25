use super::*;
use crate::prelude::*;
use async_lock::OnceCell;
use beet_core::exports::futures_lite::stream;
use beet_core::prelude::*;
use std::sync::Arc;
use std::sync::Mutex;

/// Declares a browser driven through WebDriver, landing a [`Browser`] on its
/// entity, its tabs the entity's children. It starts with the first tab asked
/// of it, so a runtime that opens no page starts no browser, and closes with
/// the entity.
///
/// ```bsx
/// <WebDriverBrowser bx:ref="browser" profile="mail"/>
/// ```
///
/// Its driver, `chromedriver` or `geckodriver`, and the browser it drives must
/// be on `PATH`, which the first tab asked for errors without.
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
#[component(on_add = hook_ext::entity_hook(|entity| entity.queue_async(WebDriverBrowser::declare)))]
pub struct WebDriverBrowser {
	/// The driver, and so the browser: Chromium unless said.
	pub driver: Driver,
	/// The profile it runs on, kept under its name in the user's data directory,
	/// so its user signs in to a site once. A temporary one where unset.
	pub profile: Option<SmolStr>,
	/// Whether it runs with no window. Its user cannot sign in to one that does.
	pub headless: bool,
}

/// The [`BrowserProvider`] of a [`WebDriverBrowser`], a [`BidiBrowser`] once a
/// tab is asked of it.
#[derive(Clone)]
struct StartedOnUse {
	driver: Driver,
	options: NewSessionOptions,
	/// The browser once it has started, its driver closed with the last clone.
	/// One that could not start is tried again by the next tab.
	browser: Arc<OnceCell<BidiBrowser>>,
	/// Who follows its tabs from before it started.
	followers: Arc<Mutex<Vec<OnceValue<Session>>>>,
}

impl StartedOnUse {
	/// The browser, started unless it has been.
	async fn start(&self) -> Result<&BidiBrowser> {
		let browser = self
			.browser
			.get_or_try_init(|| async {
				ClientProcess::check_installed(self.driver).await?;
				BidiBrowser::launch(
					Client::unique()?.with_driver(self.driver),
					self.options.clone(),
				)
				.await
			})
			.await?;
		for follower in std::mem::take(&mut *self.followers.lock().unwrap()) {
			follower.signal(browser.session().clone());
		}
		browser.xok()
	}
}

impl BrowserProvider for StartedOnUse {
	fn box_clone(&self) -> Box<dyn BrowserProvider> { Box::new(self.clone()) }

	fn id(&self) -> SmolStr { "webdriver".into() }

	fn describe(&self) -> String {
		match self.browser.get() {
			Some(browser) => browser.describe(),
			None => "a WebDriver browser, not started".into(),
		}
	}

	fn open(&self, url: &Url, focus: bool) -> SendBoxedFuture<Result<TabId>> {
		let (this, url) = (self.clone(), url.clone());
		Box::pin(async move { this.start().await?.open(&url, focus).await })
	}

	fn close(&self, tab: &TabId) -> SendBoxedFuture<Result> {
		match self.browser.get() {
			Some(browser) => browser.close(tab),
			// it has no tab
			None => Box::pin(async { Ok(()) }),
		}
	}

	/// Those of a browser not started begin once it does, and hold only its
	/// session, so following them keeps no browser open.
	fn changes(&self) -> SendBoxedFuture<Result<TabChanges>> {
		// held across the look, so a start is either seen or tells of itself
		let mut followers = self.followers.lock().unwrap();
		if let Some(browser) = self.browser.get() {
			return browser.changes();
		}
		let (follower, started) = OnceValue::oneshot();
		followers.push(follower);
		let changes: TabChanges = Box::pin(
			stream::once_future(async move {
				match started.answer().await {
					Some(session) => BidiBrowser::new(session)
						.changes()
						.await
						.unwrap_or_else(|err| Box::pin(stream::once(Err(err)))),
					// it closed without ever starting
					None => Box::pin(stream::empty()),
				}
			})
			.flatten(),
		);
		Box::pin(async move { changes.xok() })
	}
}

impl WebDriverBrowser {
	/// The directory below the data dir the profiles live in.
	const DIR: &'static str = "beet/browsers";

	/// Land its [`Browser`], starting nothing.
	async fn declare(entity: AsyncEntity) -> Result {
		let this = entity.get_cloned::<Self>().await?;
		entity.insert(Browser::new(this.provider()?)).await
	}

	fn provider(&self) -> Result<StartedOnUse> {
		StartedOnUse {
			driver: self.driver,
			options: self.options()?,
			browser: default(),
			followers: default(),
		}
		.xok()
	}

	/// The session it asks for.
	fn options(&self) -> Result<NewSessionOptions> {
		// a person watches and hears it where it has a window
		let opts = NewSessionOptions::default()
			.with_headless(self.headless)
			.with_disable_gpu(self.headless)
			.with_audio_output(!self.headless);
		match &self.profile {
			Some(profile) => {
				opts.with_user_data_dir(self.profile_dir(profile)?).xok()
			}
			None => opts.xok(),
		}
	}

	/// Where `profile` is kept, apart from another driver's of the same name,
	/// since neither browser reads the other's.
	fn profile_dir(&self, profile: &str) -> Result<AbsPath> {
		let name = FwdPath::new(profile)?;
		if name.segments().len() != 1 {
			bevybail!("a browser profile is one name, not a path: `{profile}`");
		}
		let driver = match self.driver {
			Driver::Chromedriver => "chromium",
			Driver::Geckodriver => "firefox",
		};
		AbsPath::new(fs_ext::data_dir()?.join(Self::DIR))?
			.join(driver)
			.join(name.as_str())
			.xok()
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// Declared, it lands its browser and starts nothing until a tab is asked
	/// of it, then lands its tabs, and closes with its entity.
	///
	/// REGRESSION: it started as it was declared, so an entry asked only for
	/// its help opened a window.
	#[beet_core::test(timeout_ms = 60_000)]
	#[ignore = "smoketest"]
	async fn starts_with_its_first_tab() {
		let mut app = App::new();
		app.add_plugins((MinimalPlugins, AsyncPlugin));
		let entity = app
			.world_mut()
			.spawn(WebDriverBrowser {
				headless: true,
				..default()
			})
			.id();
		for _ in 0..100 {
			AsyncRunner::step(&mut app).await;
			time_ext::sleep(Duration::from_millis(5)).await;
		}
		let browser = app.world().get::<Browser>(entity).unwrap().clone();
		browser.describe().xpect_ends_with("not started");
		let opened = browser.open("about:blank#first", false).await.unwrap();
		drop(browser);
		let mut page = None;
		for _ in 0..4000 {
			AsyncRunner::step(&mut app).await;
			page =
				app.world_mut()
					.with_state::<Query<(&Tab, &Page)>, _>(|tabs| {
						tabs.iter()
							.find(|(tab, _)| tab.id == opened)
							.map(|(_, page)| page.clone())
					});
			if page.is_some() {
				break;
			}
			time_ext::sleep(Duration::from_millis(5)).await;
		}
		let page = page.unwrap();
		page.evaluate("1 + 1").await.unwrap().xpect_eq(value!(2));
		app.world_mut().entity_mut(entity).despawn();
		AsyncRunner::step(&mut app).await;
		page.evaluate("1").await.unwrap_err();
	}

	/// One never asked for a tab says so, and ends whoever follows it as it
	/// goes, with no driver needed for either.
	#[beet_core::test]
	async fn one_never_used_starts_nothing() {
		let browser =
			Browser::new(WebDriverBrowser::default().provider().unwrap());
		browser.close(&TabId::new("none")).await.unwrap();
		let mut changes = browser.changes().await.unwrap();
		browser.describe().xpect_ends_with("not started");
		drop(browser);
		changes.next().await.is_none().xpect_true();
	}

	#[beet_core::test]
	fn keeps_each_drivers_profiles_apart() {
		let dir = |driver: Driver, profile: &str| {
			WebDriverBrowser {
				driver,
				..default()
			}
			.profile_dir(profile)
			.map(|dir| dir.to_string())
		};
		dir(Driver::Chromedriver, "mail")
			.unwrap()
			.xpect_ends_with("beet/browsers/chromium/mail");
		dir(Driver::Geckodriver, "mail")
			.unwrap()
			.xpect_ends_with("beet/browsers/firefox/mail");
		// a profile never climbs out of the profiles
		dir(Driver::Chromedriver, "../mail").unwrap_err();
		dir(Driver::Chromedriver, "a/b").unwrap_err();
	}
}
