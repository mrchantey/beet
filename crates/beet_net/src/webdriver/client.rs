//! WebDriver client for browser automation.
//!
//! This module provides the [`Client`] type for connecting to WebDriver
//! instances and creating browser sessions.

use super::*;
use crate::prelude::*;
use beet_core::prelude::*;
use std::time::Duration;

/// WebDriver client configuration for browser automation.
#[derive(Debug, Clone, Get, SetWith)]
pub struct Client {
	/// The driver host, default `http://127.0.0.1`.
	host: SmolStr,
	/// The driver process to speak to.
	driver: Driver,
	/// Port the driver process listens on. Concurrent drivers (eg parallel
	/// tests) each need their own.
	driver_port: u16,
	/// Log verbosity for the driver process.
	log_level: LogLevel,
	/// Whether a session may open Firefox's own pages and an extension's, which
	/// Chromium's always may. Default `false`.
	system_access: bool,
}

/// Log level configuration for the WebDriver process.
#[derive(Debug, Default, Clone)]
pub enum LogLevel {
	/// Info level logging.
	#[default]
	Info,
	/// Debug level logging.
	Debug,
	/// Warning level logging.
	Warn,
	/// Error level logging.
	Error,
	/// Disable logging.
	Off,
}

impl Default for Client {
	fn default() -> Self {
		Self {
			driver_port: DEFAULT_WEBDRIVER_PORT,
			host: SmolStr::new_static("http://127.0.0.1"),
			driver: default(),
			log_level: LogLevel::Warn,
			system_access: false,
		}
	}
}

/// The driver process, and so the browser, to use.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Reflect)]
pub enum Driver {
	/// Chrome/Chromium via chromedriver.
	#[default]
	Chromedriver,
	/// Firefox via geckodriver.
	Geckodriver,
}

/// Options for creating a new WebDriver session.
#[derive(Debug, Clone, Get, SetWith)]
pub struct NewSessionOptions {
	/// Whether to run the browser in headless mode, default `true`. Turn off
	/// to watch a test drive the browser locally.
	headless: bool,
	/// Whether to disable GPU acceleration, default `true`.
	disable_gpu: bool,
	/// Whether Chromium plays sound on the machine's output device, default
	/// `false`, so a test never reaches a speaker: its sound plays on a
	/// timer of its own, as on a machine with no device, whatever the
	/// machine's devices are doing.
	audio_output: bool,
	/// Extra flags appended to the browser launch args verbatim, eg
	/// `--enable-unsafe-webgpu` (pair with `disable_gpu: false`) for a
	/// WebGPU-granting headless chrome.
	extra_args: Vec<String>,
	/// The unpacked browser extensions installed as the session opens, each
	/// the folder holding its `manifest.json`.
	extensions: Vec<AbsPath>,
	/// A profile directory to run the browser on, so cookies, storage and
	/// logins outlive the session: chrome's `--user-data-dir`, firefox's
	/// `-profile`. Created owner-only if missing, since a profile holds
	/// session cookies. `None`, the default, is a temporary profile the
	/// session owns and removes once its last handle drops, never the
	/// driver's own, which a driver killed before it quits leaves behind.
	#[set_with(unwrap_option)]
	user_data_dir: Option<AbsPath>,
}

impl Default for NewSessionOptions {
	fn default() -> Self {
		Self {
			headless: true,
			disable_gpu: true,
			audio_output: false,
			extra_args: Vec::new(),
			extensions: Vec::new(),
			user_data_dir: None,
		}
	}
}

impl Client {
	/// A client on an OS-assigned free driver port, so concurrently running
	/// tests, harnesses and test binaries never fight over one driver process.
	/// See [`HttpServer::free_port`] for the race, here only as long as a
	/// driver takes to start.
	pub fn unique() -> Result<Self> {
		Self::default()
			.with_driver_port(HttpServer::free_port()?)
			.xok()
	}

	/// Creates a client configured for Chromium.
	pub fn chromium() -> Self {
		Self {
			driver: Driver::Chromedriver,
			..default()
		}
	}
	/// Creates a client configured for Firefox.
	pub fn firefox() -> Self {
		Self {
			driver: Driver::Geckodriver,
			..default()
		}
	}

	/// Returns the base URL for the WebDriver server.
	pub fn base_url(&self) -> String {
		format!("{}:{}", self.host, self.driver_port)
	}
	/// Returns a full URL for the given path on the WebDriver server.
	pub fn url(&self, path: &str) -> String {
		format!("{}:{}/{}", self.host, self.driver_port, path)
	}
	/// Creates a new browser session with default options.
	pub async fn new_session(&self) -> Result<Session> {
		Self::new_session_with_opts(self, default()).await
	}

	/// Create a new session, using an exponential backoff to await
	/// driver process creation if needed.
	pub async fn new_session_with_opts(
		&self,
		opts: NewSessionOptions,
	) -> Result<Session> {
		let browser_name = match self.driver {
			Driver::Chromedriver => "chrome",
			Driver::Geckodriver => "firefox",
		};

		let mut always_match = value!({
			"browserName": browser_name,
			"webSocketUrl": true
		});

		// a profile of the session's own unless the caller keeps one
		let owned_profile = match &opts.user_data_dir {
			Some(dir) => {
				fs_ext::create_dir_private(dir)?;
				None
			}
			None => Some(BrowserProfile::new()?),
		};
		let profile = opts
			.user_data_dir
			.as_ref()
			.or(owned_profile.as_ref().map(BrowserProfile::path));
		match self.driver {
			Driver::Chromedriver => {
				let mut args = vec![
					// remote-debugging-port results in 'cannot connect to renderer'
					"--remote-debugging-pipe".into(),
					// "--disable-dev-shm-usage".into(),
					// "--no-sandbox".into(),
					// "--disable-software-rasterizer".into(),
				];
				if opts.headless {
					args.push("--headless=new".to_string());
					// a scrollbar takes layout width in the viewport but not
					// in a document-origin capture, which relays the page out
					// wider: a full-page shot lost its right edge and an
					// element shot clipped wherever the reflow moved it
					args.push("--hide-scrollbars".to_string());
				}
				if opts.disable_gpu {
					args.push("--disable-gpu".to_string());
				}
				if !opts.audio_output {
					args.push("--disable-audio-output".to_string());
				}
				if let Some(dir) = profile {
					args.push(format!("--user-data-dir={dir}"));
				}
				if !opts.extensions.is_empty() {
					// what `webExtension.install` is refused without
					args.push(
						"--enable-unsafe-extension-debugging".to_string(),
					);
				}
				args.extend(opts.extra_args.iter().cloned());
				always_match.insert(
					"goog:chromeOptions",
					value!({ "args": Value::new_list(args) }),
				)?;
			}
			Driver::Geckodriver => {
				let mut args = vec![];
				if opts.headless {
					// geckodriver expects "-headless"
					args.push("-headless".to_string());
				}
				if let Some(dir) = profile {
					args.push("-profile".to_string());
					args.push(dir.to_string());
				}
				args.extend(opts.extra_args.iter().cloned());
				always_match.insert(
					"moz:firefoxOptions",
					value!({ "args": Value::new_list(args) }),
				)?;
			}
		};
		let body = value!({ "capabilities": { "alwaysMatch": always_match } });

		let res = Backoff::default()
			.with_max_attempts(15)
			.with_max(Duration::from_secs(1))
			.retry_async(async |_| {
				Request::post(self.url("session"))
					.with_json_body(&body)?
					.send()
					.await?
					.into_result()
					.await?
					.json::<Value>()
					.await
			})
			.await?;

		// let value = res.field("value")?;/
		let session_id = res["value"]["sessionId"].as_str()?;
		let socket_url =
			res["value"]["capabilities"]["webSocketUrl"].as_str()?;

		let driver_url = self.base_url();
		let session = Session::connect(
			&driver_url,
			session_id,
			socket_url,
			owned_profile,
		)
		.await?;
		for extension in &opts.extensions {
			session.install_extension(extension).await?;
		}
		session.xok()
	}
}

/// A WebDriver client with an owned driver process.
///
/// This struct manages the lifecycle of the WebDriver process, killing it when
/// dropped with all it started: the driver itself, where the one on the `PATH`
/// is a wrapper, ie npm's, and its browser. On unix they end with this process
/// too, however it ends.
#[derive(Get)]
pub struct ClientProcess {
	/// The underlying webdriver client
	client: Client,
	/// The chromedriver or geckodriver process
	/// driving the webdriver interaction
	process: ChildHandle,
}

impl std::ops::Deref for ClientProcess {
	type Target = Client;
	fn deref(&self) -> &Self::Target { &self.client }
}

impl ClientProcess {
	/// Creates a new client process with default options.
	pub fn new() -> Result<Self> { Self::new_with_opts(default()) }

	/// Creates a new client process with the given options.
	pub fn new_with_opts(opts: Client) -> Result<Self> {
		let process = match opts.driver {
			Driver::Chromedriver => Self::spawn_chromedriver(&opts),
			Driver::Geckodriver => Self::spawn_geckodriver(&opts),
		}?;
		Self {
			client: opts,
			process,
		}
		.xok()
	}

	/// Verify that the driver and a browser binary for `driver` are
	/// discoverable on `PATH`. The browser ships under different names per
	/// distro (github runners have `google-chrome`, arch has `chromium`), so
	/// any candidate satisfies the check. Returns an error containing
	/// platform-specific install instructions on a miss.
	pub async fn check_installed(driver: Driver) -> Result<()> {
		let (binary, browsers): (_, &[_]) = match driver {
			Driver::Chromedriver => ("chromedriver", &[
				"chromium",
				"chromium-browser",
				"google-chrome",
				"google-chrome-stable",
				"chrome",
			]),
			Driver::Geckodriver => ("geckodriver", &["firefox", "firefox-esr"]),
		};
		let mut missing = Vec::new();
		if !Self::binary_available(binary).await {
			missing.push(binary.to_string());
		}
		let mut browser_found = false;
		for browser in browsers {
			if Self::binary_available(browser).await {
				browser_found = true;
				break;
			}
		}
		if !browser_found {
			missing.push(browsers.join("|"));
		}
		if missing.is_empty() {
			return Ok(());
		}
		bevybail!(
			"webdriver dependencies missing: {missing}\n{instructions}",
			missing = missing.join(", "),
			instructions = Self::install_instructions(driver)
		);
	}

	/// Check whether `binary` can be invoked with `--version`.
	async fn binary_available(binary: &str) -> bool {
		ChildProcess::new(binary)
			.with_arg("--version")
			.run_async()
			.await
			.is_ok()
	}

	/// Per-platform install hints for the given driver.
	fn install_instructions(driver: Driver) -> String {
		let (linux_arch, linux_debian, macos, windows_url) = match driver {
			Driver::Chromedriver => (
				"sudo pacman -S chromium",
				"sudo apt install chromium-browser chromium-chromedriver",
				"brew install --cask chromium && brew install chromedriver",
				"https://googlechromelabs.github.io/chrome-for-testing/",
			),
			Driver::Geckodriver => (
				"sudo pacman -S firefox geckodriver",
				"sudo apt install firefox-esr && cargo install geckodriver",
				"brew install --cask firefox && brew install geckodriver",
				"https://github.com/mozilla/geckodriver/releases",
			),
		};
		format!(
			"install with:\n  linux (arch):   {linux_arch}\n  \
			 linux (debian): {linux_debian}\n  \
			 macos:          {macos}\n  \
			 windows:        see {windows_url}"
		)
	}

	/// Start `process`, `driver` by some name, one that is not installed named
	/// with how to install it.
	fn spawn(driver: Driver, process: ChildProcess) -> Result<ChildHandle> {
		process
			.with_not_found(format!(
				"{driver:?} is not on the PATH\n{}",
				Self::install_instructions(driver)
			))
			.with_group(true)
			.spawn_logged()
	}

	/// start the chromedriver and return the child process
	fn spawn_chromedriver(opts: &Client) -> Result<ChildHandle> {
		ChildProcess::new("chromedriver")
			.with_args([
				format!("--port={}", opts.driver_port),
				format!("--log-level={}", match opts.log_level {
					LogLevel::Info => "INFO",
					LogLevel::Debug => "DEBUG",
					LogLevel::Warn => "WARNING",
					LogLevel::Error => "SEVERE",
					LogLevel::Off => "OFF",
				}),
			])
			.xmap(|process| Self::spawn(Driver::Chromedriver, process))
	}
	/// start geckodriver and return the child process
	fn spawn_geckodriver(opts: &Client) -> Result<ChildHandle> {
		let args = [
			format!("--port={}", opts.driver_port),
			// Firefox binds a port of its own for bidi, which the session it
			// opens names: one picked here would be free for any server to
			// take until the browser is up
			"--websocket-port=0".into(),
			format!("--log={}", match opts.log_level {
				LogLevel::Info => "info",
				LogLevel::Debug => "debug",
				LogLevel::Warn => "warn",
				LogLevel::Error => "error",
				LogLevel::Off => "fatal",
			}),
		];
		ChildProcess::new("geckodriver")
			.with_args(args.into_iter().chain(
				opts.system_access.then(|| "--allow-system-access".into()),
			))
			.xmap(|process| Self::spawn(Driver::Geckodriver, process))
	}

	/// Kills the WebDriver process and all it started.
	pub fn kill(mut self) -> Result<()> {
		self.process.kill()?;
		Ok(())
	}
}

#[cfg(test)]
mod test {
	use super::*;
	use crate::webdriver::test_fixtures;

	#[beet_core::test]
	fn a_missing_driver_names_its_install() {
		ClientProcess::spawn(
			Driver::Geckodriver,
			ChildProcess::new("no-such-geckodriver"),
		)
		.unwrap_err()
		.to_string()
		.xpect_contains("Geckodriver is not on the PATH")
		.xpect_contains("pacman -S firefox geckodriver");
	}

	/// A driver started by a wrapper, as npm's is, its pid written to `told`.
	#[cfg(target_os = "linux")]
	fn wrapped_driver(told: impl core::fmt::Display) -> ClientProcess {
		ClientProcess {
			client: default(),
			process: ClientProcess::spawn(
				Driver::Chromedriver,
				ChildProcess::new("sh").with_args([
					"-c",
					&format!("sleep 1033 & echo $! > {told}; wait"),
				]),
			)
			.unwrap(),
		}
	}

	/// The pid of the driver, once it is written to `told`.
	#[cfg(target_os = "linux")]
	async fn driver_started(told: &AbsPath) -> u32 {
		poll_ext::poll_async(async || {
			match fs_ext::read_to_string(told)
				.unwrap_or_default()
				.trim()
				.parse::<u32>()
			{
				Ok(driver) => ControlFlow::Break(driver),
				Err(_) => ControlFlow::Continue(()),
			}
			.xok()
		})
		.await
		.unwrap()
	}

	#[cfg(target_os = "linux")]
	async fn until_ended(pid: u32) {
		poll_ext::poll_async(async || {
			match process_ext::is_running(pid) {
				true => ControlFlow::Continue(()),
				false => ControlFlow::Break(()),
			}
			.xok()
		})
		.await
		.unwrap();
	}

	#[cfg(target_os = "linux")]
	#[beet_core::test]
	async fn leaves_no_driver_of_a_wrapper() {
		let dir = TempDir::new().unwrap();
		let told = dir.path().join("pid");
		let process = wrapped_driver(&told);
		let wrapper = process.process().id();
		let driver = driver_started(&told).await;
		process_ext::is_running(wrapper).xpect_true();
		process_ext::is_running(driver).xpect_true();
		drop(process);
		for ended in [wrapper, driver] {
			until_ended(ended).await;
		}
	}

	/// Marks the child run of [`a_driver_ends_with_its_run`], followed by how
	/// that run ends and where the driver's pid is written.
	#[cfg(target_os = "linux")]
	const RUN_FLAG: &str = "--driver-told=";

	/// A driver ends with the run that started it though nothing there is
	/// dropped: one that failed and exited, and one killed outright.
	#[cfg(target_os = "linux")]
	#[beet_core::test]
	async fn a_driver_ends_with_its_run() {
		if let Some((end, told)) = env_ext::args()
			.iter()
			.find_map(|arg| arg.strip_prefix(RUN_FLAG)?.split_once(':'))
		{
			let told = AbsPath::new(told).unwrap();
			let _held = wrapped_driver(&told);
			driver_started(&told).await;
			match end {
				"fails" => process_ext::exit_child(1),
				_ => core::future::pending().await,
			}
			return;
		}
		for end in ["fails", "killed"] {
			let dir = TempDir::new().unwrap();
			let told = dir.path().join("pid");
			let mut run = process_ext::this_test([
				"a_driver_ends_with_its_run",
				"--quiet",
				&format!("{RUN_FLAG}{end}:{told}"),
			])
			.unwrap()
			.spawn()
			.unwrap();
			let driver = driver_started(&told).await;
			if end == "killed" {
				process_ext::is_running(driver).xpect_true();
				run.kill().unwrap();
			}
			run.wait().unwrap();
			until_ended(driver).await;
		}
	}

	#[beet_core::test(timeout_ms = 30_000)]
	#[ignore = "smoketest"]
	async fn firefox() {
		// dev machines often lack geckodriver; ci pins its presence with an
		// explicit verify step, so a graceful skip here masks nothing there
		if ClientProcess::check_installed(Driver::Geckodriver)
			.await
			.is_err()
		{
			warn!("geckodriver/firefox not on PATH, skipping");
			return;
		}
		let client = ClientProcess::new_with_opts(
			test_fixtures::client().with_driver(Driver::Geckodriver),
		)
		.unwrap();
		let session = client.new_session().await.unwrap();
		session.kill().await.unwrap();
		client.kill().unwrap();
	}
	/// A profile directory carries storage across sessions and is created
	/// owner-only.
	#[beet_core::test(timeout_ms = 60_000)]
	#[ignore = "smoketest"]
	async fn a_profile_outlives_the_session() {
		// a fresh parent, so the session creates the profile dir itself
		let temp = TempDir::new_ws().unwrap();
		let dir = temp.join("profile");
		let url = test_fixtures::page_url(
			"profile",
			"<html><body>profile</body></html>",
		);
		let opts = NewSessionOptions::default().with_user_data_dir(dir.clone());
		let browser =
			DrivenPage::new_with_opts(test_fixtures::client(), opts.clone())
				.await
				.unwrap();
		browser.navigate(&url).await.unwrap();
		browser
			.evaluate("localStorage.setItem('beet', 'kept')")
			.await
			.unwrap();
		browser.kill().await.unwrap();
		let browser = DrivenPage::new_with_opts(test_fixtures::client(), opts)
			.await
			.unwrap();
		browser.navigate(&url).await.unwrap();
		browser
			.evaluate("localStorage.getItem('beet')")
			.await
			.unwrap()
			.xpect_eq(value!("kept"));
		browser.kill().await.unwrap();
		#[cfg(unix)]
		{
			use std::os::unix::fs::PermissionsExt;
			(std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777)
				.xpect_eq(0o700);
		}
	}

	#[beet_core::test(timeout_ms = 30_000)]
	#[ignore = "smoketest"]
	async fn chromium() {
		let client =
			ClientProcess::new_with_opts(test_fixtures::client()).unwrap();
		let session = client.new_session().await.unwrap();
		session.kill().await.unwrap();
		client.kill().unwrap();
	}
}
