//! The guestbook's extension, driven in each browser as its user would: a site
//! shared from the panel, read, replied to and taken back.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_infra::prelude::*;
use beet_net::prelude::*;
use beet_net::webdriver::*;
use std::sync::Arc;
use std::sync::Mutex;

/// The id Firefox is told to give the extension, which is otherwise random.
const GECKO_UUID: &str = "5a3b4d3e-0000-4000-8000-00000000beef";
const SITE: &str = "http://127.0.0.1/*";

#[beet_core::test(timeout_ms = 3_600_000)]
#[ignore = "builds a browser runtime"]
async fn shares_reads_replies_and_takes_back() {
	let out = AbsPath::new_workspace_rel("target/extension/guestbook").unwrap();
	(AsyncPlugin, InfraPlugin, ExtensionPlugin)
		.into_world()
		.run_async_local_then({
			let out = out.clone();
			async move |world| {
				ExtensionBuild::default()
					.with_runtime(RuntimeName::parse("guestbook")?)
					.build(
						&world,
						&AbsPath::new_workspace_rel(
							"crates/beet_browser/tests/guestbook",
						)?,
						&out,
					)
					.await
			}
		})
		.await
		.unwrap();
	// Windows, where most users unpack one, holds no such name
	for path in ReadDir::files_recursive(&*out).unwrap() {
		path.strip_prefix(&*out)
			.unwrap()
			.to_string_lossy()
			.contains([':', '<', '>', '"', '|', '?', '*'])
			.xpect_false();
	}
	for driver in [Driver::Chromedriver, Driver::Geckodriver] {
		ClientProcess::check_installed(driver).await.unwrap();
		drive(driver, &out).await;
	}
}

async fn drive(driver: Driver, extension: &AbsPath) {
	let (origin, signed) = serve();
	let profile = TempDir::new().unwrap();
	let (scheme, args) = match driver {
		Driver::Chromedriver => ("chrome-extension", vec![
			"--enable-unsafe-extension-debugging".to_string(),
		]),
		Driver::Geckodriver => {
			let uuids = format!(
				"{{\\\"guestbook@example.org\\\":\\\"{GECKO_UUID}\\\"}}"
			);
			fs_ext::write(
				profile.join("user.js"),
				format!(
					"user_pref(\"extensions.webextensions.uuids\", \"{uuids}\");\n\
					 user_pref(\"extensions.webextOptionalPermissionPrompts\", false);\n\
					 user_pref(\"extensions.background.idle.timeout\", 3000);\n"
				),
			)
			.unwrap();
			("moz-extension", vec![])
		}
	};
	let driven = DriverSession::launch(
		Client::unique()
			.unwrap()
			.with_driver(driver)
			.with_system_access(true),
		NewSessionOptions::default()
			.with_extra_args(args)
			.with_user_data_dir(profile.path().clone()),
	)
	.await
	.unwrap();
	let session = driven.session().clone();
	let id = session.install_extension(extension).await.unwrap();
	let browser = Browser::new(BidiBrowser::new(session.clone()));
	let open = async |url: String| {
		let tab = browser.open(Url::coerce(url), true).await.unwrap();
		Page::new(BidiPage::new(session.clone(), tab.as_str()))
	};
	let id = match driver {
		Driver::Geckodriver => GECKO_UUID.into(),
		Driver::Chromedriver => {
			// what the prompt would answer, which no driver can press
			open("chrome://extensions/".into())
				.await
				.evaluate(&format!(
					"chrome.developerPrivate.addHostPermission('{id}', \
					 '{SITE}').then(() => null)"
				))
				.await
				.unwrap();
			id
		}
	};
	let book = open(format!("{origin}/")).await;
	// a site its user never shares
	let elsewhere = open(origin.replace("127.0.0.1", "localhost") + "/").await;
	elsewhere.find_text("Not shared").await;
	let panel = open(format!("{scheme}://{id}/panel.html")).await;

	// nothing is read before it is shared
	let share = Locator::css(format!("[data-share='{SITE}']"));
	panel.find(share.clone()).await;
	kept(&panel).await.xpect_eq(Vec::<String>::new());
	panel.click(share.clone()).await.unwrap();
	until(&panel, "Welcome").await;

	// the site is shared, so only the policy stops the extension writing to it:
	// its entry declares nothing sent
	panel
		.evaluate(&format!(
			"fetch('{origin}/sign?text=Unasked').then(() => 'sent', () => 'refused')"
		))
		.await
		.unwrap()
		.xpect_eq(Value::from("refused"));

	// a reply is signed through the page and seen there
	panel
		.find("#reply input")
		.await
		.type_text("From the panel")
		.await
		.unwrap();
	panel.click("#reply button").await.unwrap();
	until(&panel, "From the panel").await;
	panel.find_text("Sent").await;
	signed
		.lock()
		.unwrap()
		.clone()
		.xpect_eq(vec!["From the panel".to_string()]);

	// the browser stops the background, and the page's next change wakes it
	asleep(&panel, driver).await;
	book.evaluate(
		"document.querySelector('#messages').insertAdjacentHTML('beforeend', \
		 '<li id=\"late\"><b>Ida</b> <q>While it slept</q></li>')",
	)
	.await
	.unwrap();
	until(&panel, "While it slept").await;

	// taken back, what was read goes with it
	stored(&panel, "Welcome").await.xpect_true();
	panel.click_text("Take back").await.unwrap();
	panel.find(share).await;
	poll_ext::poll_async(async || {
		match !stored(&panel, "Welcome").await && kept(&panel).await.is_empty()
		{
			true => ControlFlow::Break(()),
			false => ControlFlow::Continue(()),
		}
		.xok()
	})
	.await
	.unwrap();
	stored(&panel, "Not shared").await.xpect_false();
	driven.kill().await.unwrap();
}

/// What the panel shows of the book.
async fn kept(panel: &Page) -> Vec<String> {
	panel
		.evaluate(
			"[...document.querySelectorAll('#messages q')].map((said) => \
			 said.textContent)",
		)
		.await
		.unwrap()
		.as_list()
		.unwrap()
		.iter()
		.map(|said| said.as_str().unwrap().to_string())
		.collect()
}

/// Wait for the panel to show a message saying `text`.
async fn until(panel: &Page, text: &str) {
	let start = Instant::now();
	while !kept(panel).await.iter().any(|said| said == text) {
		if start.elapsed() > Duration::from_secs(30) {
			panic!(
				"the panel never showed {text:?}: {}",
				panel
					.evaluate("document.documentElement.outerHTML")
					.await
					.unwrap()
			);
		}
		time_ext::sleep_millis(100).await;
	}
}

/// Whether the extension keeps anything saying `text` on its user's disk.
async fn stored(panel: &Page, text: &str) -> bool {
	panel
		.evaluate(&format!(
			"(async () => {{
				const result = (request) => new Promise((done, fail) => {{
					request.onsuccess = () => done(request.result);
					request.onerror = () => fail(request.error);
				}});
				for (const {{ name }} of await indexedDB.databases()) {{
					const db = await result(indexedDB.open(name));
					try {{
						for (const store of db.objectStoreNames) {{
							const values = await result(db.transaction(store).objectStore(store).getAll());
							if (values.some((value) => new TextDecoder().decode(value).includes({}))) return true;
						}}
					}} finally {{ db.close(); }}
				}}
				return false;
			}})()",
			Value::from(text).to_json_string()
		))
		.await
		.unwrap()
		.as_bool()
		.unwrap()
}

/// Wait for the browser to stop the extension's background.
async fn asleep(panel: &Page, driver: Driver) {
	let stopped = match driver {
		Driver::Chromedriver => {
			"chrome.runtime.getContexts({ contextTypes: ['BACKGROUND'] })\
			 .then((running) => running.length === 0)"
		}
		Driver::Geckodriver => "browser.extension.getBackgroundPage() === null",
	};
	let start = Instant::now();
	while !panel.evaluate(stopped).await.unwrap().as_bool().unwrap() {
		if start.elapsed() > Duration::from_secs(120) {
			panic!("{driver:?} never stopped the background");
		}
		time_ext::sleep(Duration::from_secs(1)).await;
	}
}

/// Serve the guestbook, answering its origin and what is signed in it. At
/// `localhost` it is another, nobody's to read.
fn serve() -> (String, Arc<Mutex<Vec<String>>>) {
	let signed = Arc::new(Mutex::new(Vec::<String>::new()));
	let (mut server, on_spawn) =
		HttpServer::bind_loopback(HttpServer::start_mini_on);
	server.canonical = false;
	let origin = server.local_url();
	std::thread::spawn({
		let signed = signed.clone();
		move || {
			App::new()
				.add_plugins((MinimalPlugins, ServerPlugin))
				.spawn((server, on_spawn, children![exchange_ext::handler(
					move |cx| {
						if cx.input.path_string() == "/sign" {
							if let Some(text) = cx.input.get_param("text") {
								signed.lock().unwrap().push(text.to_string());
							}
							return Response::see_other("/");
						}
						let elsewhere =
							cx.input.headers().first_raw("host").is_some_and(
								|host| host.starts_with("localhost"),
							);
						let seed = match elsewhere {
							true => "Not shared",
							false => "Welcome",
						};
						let messages = core::iter::once(("Ada", seed.into()))
							.chain(
								signed
									.lock()
									.unwrap()
									.iter()
									.map(|text| ("Visitor", text.clone())),
							)
							.enumerate()
							.map(|(i, (author, text))| GuestbookMessage {
								id: format!("m{i}").into(),
								author: author.into(),
								text,
							})
							.collect::<Vec<_>>();
						Response::ok_body(
							Guestbook::html(&messages),
							MediaType::Html,
						)
					}
				)]))
				.run();
		}
	});
	(origin.trim_end_matches('/').to_string(), signed)
}
