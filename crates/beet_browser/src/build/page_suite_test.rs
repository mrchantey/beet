//! The page suite run by a real extension in each browser.
use crate::prelude::*;
use beet_core::exports::async_channel;
use beet_core::prelude::*;
use beet_infra::prelude::*;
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
	let out =
		AbsPath::new_workspace_rel(format!("target/extension/{runtime}"))
			.unwrap();
	(AsyncPlugin, InfraPlugin, ExtensionPlugin)
		.into_world()
		.run_async_local_then({
			let out = out.clone();
			let runtime = RuntimeName::parse(runtime).unwrap();
			async move |world| {
				ExtensionBuild::default()
					.with_runtime(runtime)
					.build(
						&world,
						&AbsPath::new_workspace_rel(
							"crates/beet_browser/tests/page_suite",
						)?,
						&out,
					)
					.await
			}
		})
		.await
		.unwrap()
		.xprint();
	for driver in drivers {
		ClientProcess::check_installed(driver).await.unwrap();
		let (origin, verdict) = serve();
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
fn serve() -> (String, async_channel::Receiver<String>) {
	let (verdict, verdicts) = async_channel::unbounded();
	let (mut server, on_spawn) =
		HttpServer::bind_loopback(HttpServer::start_mini_on);
	server.canonical = false;
	let origin = server.local_url();
	std::thread::spawn(move || {
		App::new()
			.add_plugins((MinimalPlugins, ServerPlugin))
			.spawn((server, on_spawn, children![exchange_ext::handler(
				move |cx| {
					let path = cx.input.path_string();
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
				}
			)]))
			.run();
	});
	(origin.trim_end_matches('/').to_string(), verdicts)
}

/// The text written in hex.
fn unhex(hex: &str) -> String {
	hex.as_bytes()
		.chunks(2)
		.filter_map(|pair| core::str::from_utf8(pair).ok())
		.filter_map(|pair| u8::from_str_radix(pair, 16).ok())
		.collect::<Vec<_>>()
		.xmap(|bytes| String::from_utf8_lossy(&bytes).into_owned())
}
