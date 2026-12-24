use super::*;
use crate::prelude::*;
use beet_core::prelude::*;

/// Declares a browser driven through WebDriver, landing a [`Browser`] on its
/// entity once it is up, its tabs the entity's children. The browser closes
/// with the entity.
///
/// ```bsx
/// <WebDriverBrowser bx:ref="browser" profile="mail"/>
/// ```
///
/// Its driver, `chromedriver` or `geckodriver`, and the browser it drives must
/// be on `PATH`.
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
#[component(on_add = hook_ext::entity_hook(|entity| entity.queue_async(WebDriverBrowser::launch)))]
pub struct WebDriverBrowser {
	/// The driver, and so the browser: Chromium unless said.
	pub driver: Driver,
	/// The profile it runs on, kept under its name in the user's data directory,
	/// so its user signs in to a site once. A temporary one where unset.
	pub profile: Option<SmolStr>,
	/// Whether it runs with no window. Its user cannot sign in to one that does.
	pub headless: bool,
}

impl WebDriverBrowser {
	/// The directory below the data dir the profiles live in.
	const DIR: &'static str = "beet/browsers";

	/// Start the browser and land its [`Browser`].
	async fn launch(entity: AsyncEntity) -> Result {
		let this = entity.get_cloned::<Self>().await?;
		ClientProcess::check_installed(this.driver).await?;
		let browser = BidiBrowser::launch(
			Client::unique()?.with_driver(this.driver),
			this.options()?,
		)
		.await?;
		entity.insert(Browser::new(browser)).await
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

	/// Declared, it lands its browser and tabs, and closes with its entity.
	#[beet_core::test(timeout_ms = 60_000)]
	#[ignore = "smoketest"]
	async fn lands_a_browser() {
		let mut app = App::new();
		app.add_plugins((MinimalPlugins, AsyncPlugin));
		let entity = app
			.world_mut()
			.spawn(WebDriverBrowser {
				headless: true,
				..default()
			})
			.id();
		let mut tab = None;
		for _ in 0..4000 {
			AsyncRunner::step(&mut app).await;
			tab =
				app.world_mut()
					.with_state::<Query<(&Tab, &Page)>, _>(|tabs| {
						tabs.iter()
							.next()
							.map(|(tab, page)| (tab.clone(), page.clone()))
					});
			if tab.is_some() {
				break;
			}
			time_ext::sleep(Duration::from_millis(5)).await;
		}
		let (tab, page) = tab.unwrap();
		tab.url.to_string().xpect_eq("about:blank");
		app.world().get::<Browser>(entity).is_some().xpect_true();
		page.evaluate("1 + 1").await.unwrap().xpect_eq(value!(2));
		app.world_mut().entity_mut(entity).despawn();
		AsyncRunner::step(&mut app).await;
		page.evaluate("1").await.unwrap_err();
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
