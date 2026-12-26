//! The page suite run by a real extension in each browser.
use super::guestbook_test;
use crate::prelude::*;
use beet_core::exports::async_channel;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_net::webdriver::*;

/// The extension passes the suite every provider passes, in both browsers.
#[beet_core::test(timeout_ms = 3_600_000)]
#[ignore = "builds a browser runtime"]
async fn passes_in_each_browser() {
	passes("page-suite", [Driver::Chromedriver, Driver::Geckodriver]).await;
}

/// The one given the debugger passes it with all that the debugger adds, in
/// the one browser that has it.
#[beet_core::test(timeout_ms = 3_600_000)]
#[ignore = "builds a browser runtime"]
async fn passes_with_the_debugger() {
	passes("page-suite-full", [Driver::Chromedriver]).await;
}

/// Build the suite's extension on `runtime` and run it in each of `drivers`.
async fn passes(runtime: &str, drivers: impl IntoIterator<Item = Driver>) {
	let out = guestbook_test::build("page_suite", runtime).await;
	for driver in drivers {
		ClientProcess::check_installed(driver).await.unwrap();
		let (origin, verdict) = serve().await;
		// held until its verdict, closed as it drops
		let browser = Browser::new(
			BidiBrowser::launch(
				Client::unique().unwrap().with_driver(driver),
				NewSessionOptions::default().with_extensions(vec![out.clone()]),
			)
			.await
			.unwrap(),
		);
		browser
			.open(Url::coerce(format!("{origin}{}", PageSuite::START)), true)
			.await
			.unwrap();
		let verdict = beet_core::exports::futures_lite::future::or(
			async { verdict.recv().await.unwrap() },
			async {
				time_ext::sleep(Duration::from_secs(120)).await;
				"no verdict came".to_string()
			},
		)
		.await;
		drop(browser);
		if !verdict.is_empty() {
			panic!("{driver:?}: {verdict}");
		}
	}
}

/// Serve the pages the suite writes into its urls, answering the origin and
/// what the suite says of itself, nothing where it passed.
async fn serve() -> (String, async_channel::Receiver<String>) {
	let (verdict, verdicts) = async_channel::unbounded();
	let origin = guestbook_test::serve_pages(move |request| {
		let path = request.path_string();
		let html = match path.as_str() {
			PageSuite::START => "<title>Start</title>".to_string(),
			PageSuite::PASSED => {
				verdict.try_send(String::new()).ok();
				"<title>Passed</title>".to_string()
			}
			path => match path
				.strip_prefix(PageSuite::FAILED)
				.map(|what| unhex(what.trim_start_matches('/')))
			{
				Some(what) => {
					verdict.try_send(what).ok();
					"<title>Failed</title>".to_string()
				}
				None => unhex(path.trim_start_matches('/')),
			},
		};
		Response::ok_body(html, MediaType::Html)
	})
	.await;
	(origin, verdicts)
}

/// The text spelled in hex, empty where it is none, ie a `favicon.ico`.
fn unhex(hex: &str) -> String {
	digest_ext::from_hex(hex)
		.map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
		.unwrap_or_default()
}
