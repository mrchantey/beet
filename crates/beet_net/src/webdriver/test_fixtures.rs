//! Shared utilities for the webdriver smoketests: local html fixtures so no
//! test touches the live network, and per-test driver ports (via
//! [`Client::unique`]) so concurrently running tests never fight over one
//! chromedriver.

use super::*;
use crate::prelude::*;
use beet_core::prelude::*;

/// Write `{name}.html` under `target/webdriver-fixtures/` and return its
/// `file://` url.
pub(crate) fn page_url(name: &str, html: &str) -> String {
	let path = fs_ext::workspace_root()
		.join("target/webdriver-fixtures")
		.join(format!("{name}.html"));
	fs_ext::write(&path, html).unwrap();
	format!("file://{}", path.display())
}

/// A uniquely-ported [`Client`], so concurrently running tests each own their
/// driver process.
pub(crate) fn client() -> Client { Client::unique().unwrap() }

/// Spawn a uniquely-ported chromedriver and visit `url`.
pub(crate) async fn visit(url: &str) -> DrivenPage {
	DrivenPage::visit_with(client(), url).await.unwrap()
}

/// Whether `driver` and its browser are installed: a machine lacking Firefox
/// skips its cases, saying so.
pub(crate) async fn installed(driver: Driver) -> bool {
	ClientProcess::check_installed(driver)
		.await
		.map_err(|err| warn!("skipping: {err}"))
		.is_ok()
}

/// Serve pages over http, answering the url of each html given.
pub(crate) fn serve_pages() -> impl Fn(&str) -> Url {
	let pages = Store::<Vec<String>>::default();
	let (mut server, on_spawn) =
		HttpServer::bind_loopback(HttpServer::start_mini_on);
	server.canonical = false;
	let origin = server.local_url();
	std::thread::spawn({
		let pages = pages.clone();
		move || {
			App::new()
				.add_plugins((WakeRunnerPlugin::minimal(), ServerPlugin))
				.spawn((server, on_spawn, children![exchange_ext::handler(
					move |cx| {
						cx.input
							.path_string()
							.trim_start_matches('/')
							.parse::<usize>()
							.ok()
							.and_then(|index| pages.get().get(index).cloned())
							.map(|page| {
								Response::ok_body(page, MediaType::Html)
							})
							.unwrap_or_else(|| {
								Response::from_status(StatusCode::NOT_FOUND)
							})
					}
				)]))
				.run();
		}
	});
	move |html| {
		let mut held = pages.get();
		held.push(html.to_string());
		let index = held.len() - 1;
		pages.set(held);
		Url::coerce(format!("{}/{index}", origin.trim_end_matches('/')))
	}
}
