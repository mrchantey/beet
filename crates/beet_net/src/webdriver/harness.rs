//! Define a layout, serve it, drive it: the cypress/playwright loop as one
//! value.
//!
//! [`PageHarness`] serves any exchange-shaped bundle (a `Router` subtree, a
//! plain handler) on an OS-assigned port in a background `App`, opens a
//! headless [`DrivenPage`] beside it, and [`Deref`]s to it so the whole webdriver
//! surface (auto-waiting finds, trusted input, async matchers, collectors) runs
//! against the served page:
//!
//! ```no_run
//! # use beet_core::prelude::*;
//! # use beet_net::prelude::*;
//! # use beet_net::prelude::webdriver::*;
//! # async fn demo() -> Result {
//! let page = PageHarness::visit(
//! 	(),
//! 	exchange_ext::handler(|_| {
//! 		Response::ok_body("<button id=\"go\">go</button>", MediaType::Html)
//! 	}),
//! 	"/",
//! )
//! .await?;
//! page.find("#go").await.click().await.unwrap();
//! page.kill().await?;
//! # Ok(())
//! # }
//! ```
//!
//! The served `App` lives on its own thread with the harness baking in
//! `MinimalPlugins` + [`ServerPlugin`]; `plugins` carries only the extras the
//! layout needs (eg `RouterPlugin`, a style plugin, an
//! `|app: &mut App|` closure seeding resources). The listener is pre-bound to
//! port 0 (no port race, parallel-test safe) and the driver rides
//! [`Client::unique`] (OS-assigned ports), so harnesses stack freely within
//! one test binary and across concurrently running ones.
//!
//! A tree that boots its own listener (a no-code entry declaring
//! `<HttpServer>`) goes through [`PageHarness::serve_app`] instead: the harness
//! learns the url from the first [`Listening`] the served `App` records.

use super::*;
use crate::prelude::*;
use beet_core::prelude::*;
use bevy::app::Plugins;

/// How long [`PageHarness::serve_app`] waits for the listener of a served
/// `App` that is still running: an entry compiles its whole package before it
/// binds, ten seconds of an unoptimized build's computing for a large one, so
/// generous for a loaded host.
const LISTENER_DEADLINE: Duration = Duration::from_secs(120);

/// One served beet `App` plus one driven browser: serve a bundle, visit it,
/// assert on the live page. See the [module docs](self).
pub struct PageHarness {
	browser: DrivenPage,
	/// The served `App`'s base url, `http://127.0.0.1:{port}`.
	url: String,
	/// Flags the served `App` to write `AppExit` on its next frame.
	exit: Store<bool>,
	/// The served `App`'s thread, joined on [`Self::stop_server`] or
	/// [`Self::kill`].
	thread: Option<std::thread::JoinHandle<AppExit>>,
}

impl PageHarness {
	/// Serve `host` as the dispatch child of a port-0 [`HttpServer`] in a
	/// background `App`, and open a headless browser page (not yet navigated,
	/// so collectors can attach first).
	///
	/// `plugins` extends the baked-in `MinimalPlugins` + [`ServerPlugin`], eg
	/// `RouterPlugin` plus a style plugin for a full document layout.
	pub async fn serve<M>(
		plugins: impl 'static + Send + Plugins<M>,
		host: impl Bundle,
	) -> Result<Self> {
		Self::serve_with_opts(plugins, host, default()).await
	}

	/// [`Self::serve`] with custom browser session options, eg chrome's fake
	/// camera flags via [`NewSessionOptions::with_extra_args`].
	pub async fn serve_with_opts<M>(
		plugins: impl 'static + Send + Plugins<M>,
		host: impl Bundle,
		opts: NewSessionOptions,
	) -> Result<Self> {
		let (mut server, on_spawn) =
			HttpServer::bind_loopback(HttpServer::start_mini_on);
		// leave the process-global loopback port to the `App` under test:
		// several harnesses may serve concurrently in one test binary.
		server.canonical = false;
		Self::serve_app_with_opts(
			move |app| {
				app.add_plugins(plugins);
				// the server owns the boot, its dispatch host is the child
				app.world_mut().spawn((server, on_spawn, children![host]));
			},
			opts,
		)
		.await
	}

	/// Serve an `App` of the caller's own making: `setup` runs on the harness
	/// thread against the baked-in `App` (`MinimalPlugins` paced +
	/// [`ServerPlugin`]) and boots a listener however it likes; the harness
	/// reads the url off the first [`Listening`] the `App` records, awaited
	/// before the browser opens. The shape behind [`Self::serve`]; reach for it
	/// when the served tree boots its own server, eg a no-code entry declaring
	/// `<HttpServer port=0>`.
	pub async fn serve_app(
		setup: impl 'static + Send + FnOnce(&mut App),
	) -> Result<Self> {
		Self::serve_app_with_opts(setup, default()).await
	}

	/// [`Self::serve_app`] with custom browser session options.
	pub async fn serve_app_with_opts(
		setup: impl 'static + Send + FnOnce(&mut App),
		opts: NewSessionOptions,
	) -> Result<Self> {
		Self::serve_app_in(default(), setup, opts).await
	}

	/// [`Self::serve_app_with_opts`] in the browser `driver` drives.
	pub async fn serve_app_in(
		driver: Driver,
		setup: impl 'static + Send + FnOnce(&mut App),
		opts: NewSessionOptions,
	) -> Result<Self> {
		let exit = Store::new(false);
		let listening = Store::<Option<StreamAddr>>::default();
		let thread = std::thread::spawn({
			let listening = listening.clone();
			move || {
				let mut app = App::new();
				app.add_plugins(MinimalPlugins.set(
					// a paced loop rather than the default spin: the `App` only
					// relays requests, so a millisecond cadence costs latency
					// nobody notices and spares a test-suite of harnesses
					// burning cores.
					bevy::app::ScheduleRunnerPlugin::run_loop(
						Duration::from_millis(1),
					),
				))
				.add_plugins(ServerPlugin)
				.add_systems(
					bevy::app::Update,
					move |mut writer: MessageWriter<AppExit>| {
						if exit.get() {
							writer.write(AppExit::Success);
						}
					},
				)
				// the first bind is the harness url; a rebind (a live reload
				// rebuild on a declared port) lands on the same address.
				.add_systems(
					bevy::app::Update,
					move |bound: Populated<&Listening, Added<Listening>>| {
						if listening.get().is_none() {
							listening.set(Some(
								bound.iter().next().unwrap().0.clone(),
							));
						}
					},
				);
				setup(&mut app);
				app.run()
			}
		});
		let url = Self::await_listening(&listening, &thread)
			.await?
			.local_url()
			.ok_or_else(|| {
				bevyhow!("the served `App` listens on a unix socket, not a url")
			})?;
		let client = Client::unique()?.with_driver(driver);
		let browser = DrivenPage::new_with_opts(client, opts).await?;
		Self {
			browser,
			url,
			exit,
			thread: Some(thread),
		}
		.xok()
	}

	/// Another browser launched with `opts` for the same served `App`, which
	/// goes on being this harness's to stop.
	///
	/// ## Errors
	/// Errors where the browser does not start.
	pub async fn another_browser(
		&self,
		opts: NewSessionOptions,
	) -> Result<Self> {
		Self {
			browser: DrivenPage::new_with_opts(Client::unique()?, opts).await?,
			url: self.url.clone(),
			exit: self.exit,
			thread: None,
		}
		.xok()
	}

	/// Wait for the served `App` to record its first [`Listening`]: a pre-bound
	/// listener answers at once, a tree booting its own server on its `Ready` a
	/// little later (its whole entry build first).
	///
	/// ## Errors
	/// Errors at once when the `App` on `thread` ended with nothing bound, and
	/// past [`LISTENER_DEADLINE`].
	async fn await_listening(
		listening: &Store<Option<StreamAddr>>,
		thread: &std::thread::JoinHandle<AppExit>,
	) -> Result<Listening> {
		poll_ext::poll_async_with(
			async || {
				// before the listener is read, so one bound as the `App` ended
				// is still answered
				let ended = thread.is_finished();
				match listening.get() {
					Some(addr) => ControlFlow::Break(Listening(addr)).xok(),
					None if ended => {
						bevybail!("the served `App` ended before it bound")
					}
					None => ControlFlow::Continue(()).xok(),
				}
			},
			LISTENER_DEADLINE,
			poll_ext::DEFAULT_INTERVAL,
		)
		.await
		.map_err(|err| bevyhow!("the served `App` did not bind: {err}"))
	}

	/// [`Self::serve`] then [`Self::goto`] `path`: the one-line entry for tests
	/// that need no pre-navigation setup.
	pub async fn visit<M>(
		plugins: impl 'static + Send + Plugins<M>,
		host: impl Bundle,
		path: &str,
	) -> Result<Self> {
		let harness = Self::serve(plugins, host).await?;
		harness.goto(path).await?;
		Ok(harness)
	}

	/// Navigate the page to `path` on the served `App`.
	pub async fn goto(&self, path: &str) -> Result<()> {
		let url = self.route_url(path);
		self.browser.navigate(&url).await
	}

	/// The served `App`'s base url, eg `http://127.0.0.1:41234`.
	pub fn url(&self) -> &str { &self.url }

	/// Point the harness at `url`, another server of the same pages, which
	/// [`goto`](Self::goto) then visits.
	pub fn set_url(&mut self, url: impl Into<String>) { self.url = url.into(); }

	/// The absolute url of `path` on the served `App`.
	pub fn route_url(&self, path: &str) -> String {
		format!("{}/{}", self.url, path.trim_start_matches('/'))
	}

	/// Stop the served `App` and join its thread, the browser left open: the
	/// origin goes away as it does for a visitor who loses the network, so a
	/// case can see what the page does offline.
	///
	/// ## Errors
	/// Errors when the served `App` panicked or exited with an error.
	pub fn stop_server(&mut self) -> Result {
		let Some(thread) = self.thread.take() else {
			return Ok(());
		};
		self.exit.set(true);
		let app_exit = thread
			.join()
			.map_err(|_| bevyhow!("the served `App` thread panicked"))?;
		self.exit.remove();
		match app_exit {
			AppExit::Success => Ok(()),
			AppExit::Error(code) => {
				bevybail!("the served `App` exited with code {code}")
			}
		}
	}

	/// Close the browser (driver process included), stop the served `App` and
	/// join its thread. A dropped harness instead leaks the `App`'s thread
	/// until process exit (the browser still dies with its `kill_on_drop`
	/// child).
	pub async fn kill(mut self) -> Result<()> {
		let served = self.stop_server();
		self.browser.kill().await?;
		served
	}
}

impl core::ops::Deref for PageHarness {
	type Target = DrivenPage;
	fn deref(&self) -> &Self::Target { &self.browser }
}

impl core::ops::DerefMut for PageHarness {
	fn deref_mut(&mut self) -> &mut Self::Target { &mut self.browser }
}

#[cfg(test)]
mod test {
	use super::*;

	/// End to end through the harness: serve a handler bundle, drive the page
	/// it returns with a trusted click, and assert the patched DOM — then tear
	/// the whole rig down, proving the served port closes.
	#[beet_core::test(timeout_ms = 30_000)]
	#[ignore = "smoketest"]
	async fn serves_and_drives() {
		let page = PageHarness::visit(
			(),
			exchange_ext::handler(|_| {
				Response::ok_body(
					r#"<html><body>
					<p id="count">0</p>
					<button id="inc" onclick="count.textContent = Number(count.textContent) + 1">+</button>
					</body></html>"#,
					MediaType::Html,
				)
			}),
			"/",
		)
		.await
		.unwrap();

		let url = page.url().to_string();
		page.find("#count").await.xpect_text("0").await;
		page.find("#inc").await.click().await.unwrap();
		page.find("#count").await.xpect_text("1").await;

		page.kill().await.unwrap();
		// the served `App` is down: a fresh request is refused
		Request::get(&url).send().await.xpect_err();
	}

	/// An `App` that ends with nothing bound fails its caller at once, rather
	/// than once the wait for its listener runs out.
	#[beet_core::test]
	async fn an_app_ending_unbound_fails_its_caller() {
		PageHarness::serve_app(|app| {
			app.add_systems(
				bevy::app::Startup,
				|mut writer: MessageWriter<AppExit>| {
					writer.write(AppExit::Success);
				},
			);
		})
		.await
		.map(drop)
		.unwrap_err()
		.to_string()
		.xpect_contains("ended before it bound");
	}

	/// Session options reach the harness browser: chrome's fake media flags
	/// grant a live camera track on the loopback origin with no prompt.
	#[beet_core::test(timeout_ms = 30_000)]
	#[ignore = "smoketest"]
	async fn serves_with_session_opts() {
		let page = PageHarness::serve_with_opts(
			(),
			exchange_ext::handler(|_| {
				Response::ok_body("<html><body></body></html>", MediaType::Html)
			}),
			NewSessionOptions::default().with_extra_args(vec![
				"--use-fake-device-for-media-stream".into(),
				"--use-fake-ui-for-media-stream".into(),
			]),
		)
		.await
		.unwrap();
		page.goto("/").await.unwrap();

		page.evaluate(
			"navigator.mediaDevices.getUserMedia({ video: true })
				.then(stream => stream.getVideoTracks()[0].readyState)",
		)
		.await
		.unwrap()
		.xpect_eq(value!("live"));

		page.kill().await.unwrap();
	}
}
