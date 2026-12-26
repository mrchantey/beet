use beet_core::prelude::*;

/// Runs [`page_test`](beet_net::prelude::page_test), the suite every provider
/// passes, in the extension whose entry declares it, on the first tab to open at
/// `/start`. The origin it opened from serves the suite's pages, a page's html
/// written in hex as its path, and is told how it went by a tab opened at
/// `/passed` or `/failed`, what failed in hex below it.
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
#[component(on_add = on_add)]
pub struct PageSuite;

impl PageSuite {
	/// The page whose tab starts the suite.
	pub const START: &'static str = "/start";
	/// The page opened once it has passed.
	pub const PASSED: &'static str = "/passed";
	/// The folder of the page opened as a case fails, below it what failed.
	pub const FAILED: &'static str = "/failed";
}

#[cfg(not(target_arch = "wasm32"))]
fn on_add(_world: DeferredWorld, _cx: HookContext) {}

#[cfg(target_arch = "wasm32")]
fn on_add(_world: DeferredWorld, _cx: HookContext) {
	wasm_bindgen_futures::spawn_local(async {
		if let Err(err) = suite::run().await {
			error!("the page suite did not run: {err}");
		}
	});
}

#[cfg(target_arch = "wasm32")]
mod suite {
	use super::*;
	use crate::prelude::*;
	use beet_net::prelude::*;

	pub(super) async fn run() -> Result {
		let browser = Browser::new(ExtensionTabs::default());
		let origin = origin(&browser).await?;
		// a wasm panic aborts, so the hook is the last to speak
		let hook = std::panic::take_hook();
		std::panic::set_hook(Box::new({
			let origin = origin.clone();
			move |info| {
				hook(info);
				let what = info.to_string();
				let url = format!(
					"{origin}{}/{}",
					PageSuite::FAILED,
					digest_ext::to_hex(
						what[..what.floor_char_boundary(1500)].as_bytes()
					)
				);
				wasm_bindgen_futures::spawn_local(async move {
					Browser::new(ExtensionTabs::default())
						.open(Url::coerce(url), false)
						.await
						.ok();
				});
			}
		}));
		// a case that fails panics, so what returns has passed
		page_test::run(browser.clone(), {
			let origin = origin.clone();
			move |html| {
				Url::coerce(format!(
					"{origin}/{}",
					digest_ext::to_hex(html.as_bytes())
				))
			}
		})
		.await;
		refuses_what_it_was_not_given(&browser, &origin).await;
		#[cfg(feature = "debugger")]
		holds_the_debugger(&browser, &origin).await;
		browser
			.open(Url::coerce(format!("{origin}{}", PageSuite::PASSED)), false)
			.await?;
		Ok(())
	}

	/// A function the build did not write in and a site not shared are each
	/// refused, the one before a page hears of it and the other before a tab
	/// opens.
	async fn refuses_what_it_was_not_given(browser: &Browser, origin: &str) {
		let start = Url::coerce(format!("{origin}{}", PageSuite::START));
		let tab = browser.open(start.clone(), false).await.unwrap();
		let page = Page::new(
			ExtensionPage::new(
				tab.as_str().parse().unwrap(),
				&start.to_string(),
			)
			.unwrap(),
		);
		let undeclared = PageFunction::new("suite/undeclared", "function(){}");
		for realm in [Realm::Page, Realm::Beet] {
			page.call(realm, undeclared, default())
				.await
				.unwrap_err()
				.to_string()
				.xpect_contains("built with no page function");
		}
		let shared = origin.trim_start_matches("http://");
		for elsewhere in [
			"http://elsewhere.example.org/".to_string(),
			// a browser reads `\` as `/`, so this names no shared site
			format!("http://elsewhere.example.org\\@{shared}/"),
			format!("http://{shared}@elsewhere.example.org/"),
		] {
			for refused in [
				browser
					.open(Url::coerce(elsewhere.as_str()), false)
					.await
					.map(|_| ()),
				page.navigate(elsewhere.as_str()).await.map(|_| ()),
			] {
				refused
					.unwrap_err()
					.to_string()
					.xpect_contains("elsewhere.example.org/* is not shared");
			}
		}
		browser.close(&tab).await.unwrap();
	}

	/// The debugger is sent nothing off its list and reaches no tab that has
	/// left its site, and a page whose user stops it carries on without it.
	#[cfg(feature = "debugger")]
	async fn holds_the_debugger(browser: &Browser, origin: &str) {
		let html = "<button onclick=\"this.textContent = event.isTrusted\">\
			Press</button>";
		let url = Url::coerce(format!(
			"{origin}/{}",
			digest_ext::to_hex(html.as_bytes())
		));
		let tab = browser.open(url.clone(), false).await.unwrap();
		let id = tab.as_str().parse::<i32>().unwrap();
		let extension = ExtensionPage::new(id, &url.to_string()).unwrap();
		let page = Page::new(extension.clone());
		for method in ["Network.getCookies", "Runtime.evaluate"] {
			Debugger::send(&extension, method, value!({}))
				.await
				.unwrap_err()
				.to_string()
				.xpect_contains(method)
				.xpect_contains("not a command");
		}
		// a page of a site its tab is not on
		Debugger::send(
			&ExtensionPage::new(id, "http://elsewhere.example.org/").unwrap(),
			"Page.captureScreenshot",
			value!({}),
		)
		.await
		.unwrap_err();

		page.supports(PageAbility::TrustedInput).xpect_true();
		page.click(Locator::role("button").named("Press"))
			.await
			.unwrap();
		page.find("button").await.xpect_text("true").await;

		// as `Cancel` on the browser's bar does
		ExtensionApi::set_debugger_stopped(true).await.unwrap();
		Debugger::let_go(id).await;
		for ability in Debugger::ABILITIES {
			page.supports(ability).xpect_false();
		}
		page.screenshot().await.unwrap_err();
		page.click("button").await.unwrap();
		page.find("button").await.xpect_text("false").await;

		ExtensionApi::set_debugger_stopped(false).await.unwrap();
		page.click("button").await.unwrap();
		page.find("button").await.xpect_text("true").await;
		browser.close(&tab).await.unwrap();
	}

	/// The origin of the first tab at [`PageSuite::START`].
	async fn origin(browser: &Browser) -> Result<String> {
		let mut changes = browser.changes().await?;
		while let Some(change) = changes.next().await {
			if let TabChange::Opened { tab, .. } | TabChange::Moved(tab) =
				change? && let Some(origin) =
				tab.url.to_string().strip_suffix(PageSuite::START)
			{
				return origin.to_string().xok();
			}
		}
		bevybail!("no tab opened at {}", PageSuite::START)
	}
}
