//! Shells worked from a tab, over `tests/shell`. One of the machine's own is
//! opened from a workspace: a prompt, a full-screen program and a resize, its
//! network lost and come back, and the same shell taken up in a second browser,
//! whose tab types nothing until it is handed the lease. One an account opened
//! elsewhere is taken up in a browser it signs in from, and by nobody else.
//!
//! ```sh
//! just test-shell-browser
//! ```
beet::test_main!();

use beet::prelude::*;
use bevy::input::keyboard::Key;

/// The fixture's directory, the root of the store it boots from.
const ENTRY_DIR: FwdPath = fwd_path!("tests/shell");
/// The entry, its pages, the package it depends on and the runtime
/// `just build-wasm-shell` builds.
const SEEDED: &[&str] = &[
	"tests/shell/main.bsx",
	"tests/shell/account.bsx",
	"tests/shell/terminal.bsx",
	"tests/shell/terminalOf.bsx",
	"tests/shell/runtime/shells/browser/main.wasm",
	"tests/shell/runtime/shells/browser/main.js",
	"packages/workspace/main.bsx",
	"packages/workspace/Workspace.bsx",
	"packages/workspace/routes/keys.bsx",
	"packages/workspace/templates/Shell.bsx",
];

/// This machine's own address, where whoever asks is its own person.
const LOCAL: &str = "127.0.0.1";
/// The address `just test-shell-remote` gives its network, where nobody is.
const REMOTE: &str = "10.77.0.1";

/// The fixture served at `host`, whose callers' dids `resolver` resolves.
async fn serve(host: &str, resolver: DidResolver) -> BrowserHost {
	let store = ExampleStore::seeded("", SEEDED)
		.await
		.with_subfolder(ENTRY_DIR);
	BrowserHost::serve_with_plugins(
		store,
		"main.bsx",
		&format!("--host={host}"),
		move |app: &mut App| {
			app.insert_resource(resolver.clone());
		},
	)
	.await
}

/// A tab showing the shell, over a network of its own.
struct Tab {
	host: BrowserHost,
	network: CuttableNetwork,
}

impl Tab {
	/// The tab of a browser of its own, a network between it and the server of
	/// `served`.
	async fn new(served: &BrowserHost) -> Self {
		let mut host = served.another_browser().await;
		let server = host.url().trim_start_matches("http://");
		let network = CuttableNetwork::new(server.parse().unwrap()).unwrap();
		host.set_url(format!("http://127.0.0.1:{}", network.port()));
		Self { host, network }
	}

	/// The page of the one shell the machine's person has open.
	async fn page(&self) -> String {
		let sessions = Request::get(self.host.route_url("/shell/list"))
			.send()
			.await
			.unwrap()
			.into_result()
			.await
			.unwrap()
			.json::<Vec<PtySessionInfo>>()
			.await
			.unwrap();
		sessions.len().xpect_eq(1);
		format!("/terminal/{}", sessions[0].key)
	}

	/// Types `line` and an `Enter`.
	async fn enter(&mut self, line: &str) {
		self.host.type_text(line).await;
		self.host.press(Key::Enter).await;
	}

	/// Whether the element showing the shell matches `selector`.
	async fn is_view(&self, selector: &str) -> bool {
		self.host
			.evaluate(&format!(
				"document.querySelector('[data-state-view]').matches({selector:?})"
			))
			.await
			.unwrap()
			.as_bool()
			.unwrap()
	}

	async fn wait_for_view(&mut self, selector: &str) {
		let waited = BrowserHost::poll_work(async || {
			match self.is_view(selector).await {
				true => ControlFlow::Break(()),
				false => ControlFlow::Continue(()),
			}
			.xok()
		})
		.await;
		if let Err(err) = waited {
			let view = self
				.host
				.evaluate(
					"document.querySelector('[data-state-view]').cloneNode().outerHTML",
				)
				.await
				.unwrap();
			panic!("the view never matched {selector} as {view}: {err}");
		}
	}

	/// How many cells the view shows in the opposite of their colors, the
	/// cursor's among them.
	async fn swapped_cells(&self) -> usize {
		self.host
			.evaluate(
				"(() => { const spans = [...document.querySelector('[data-state-view]').shadowRoot.querySelectorAll('.row span')]; \
				const color = (span) => getComputedStyle(span).backgroundColor; \
				const ground = spans.length ? getComputedStyle(spans[0]).backgroundColor : ''; \
				return spans.filter((span) => color(span) !== ground).reduce((sum, span) => sum + span.textContent.length, 0); })()",
			)
			.await
			.unwrap()
			.as_f64()
			.unwrap() as usize
	}

	/// Clicks the middle of the view as a person does, the button down for
	/// several frames.
	async fn click_slowly(&self) {
		let view = self.host.find("[data-state-view]").await;
		for (steps, held) in [
			(
				vec![
					InputAction::MovePointer(view.node().clone()),
					InputAction::PressPointer,
				],
				200,
			),
			(vec![InputAction::ReleasePointer], 0),
		] {
			self.host.provider().input(steps).await.unwrap();
			time_ext::sleep_millis(held).await;
		}
	}

	/// Drags across the middle of the view.
	async fn drag(&self) {
		let view = self.host.find("[data-state-view]").await;
		let heading = self.host.find("h1").await;
		let steps = vec![
			InputAction::MovePointer(view.node().clone()),
			InputAction::PressPointer,
			InputAction::MovePointer(heading.node().clone()),
			InputAction::ReleasePointer,
		];
		self.host.provider().input(steps).await.unwrap();
	}
}

/// The rows and columns a shell says its terminal has, its screen cleared
/// first, told `when` so an answer is told from an earlier one.
async fn terminal_size(tab: &mut Tab, when: &str) -> (u32, u32) {
	tab.enter(&format!(
		"clear; stty size | tr ' ' x | sed 's/$/ cells {when}/'"
	))
	.await;
	let label = format!(" cells {when}");
	// what was typed says it too, but no number before it
	BrowserHost::poll_work(async || {
		let text = tab.host.text().await;
		let size = text.lines().find_map(|line| {
			let (rows, columns) = line
				.trim_end()
				.strip_suffix(label.as_str())?
				.split_once('x')?;
			(rows.parse().ok()?, columns.parse().ok()?).xsome()
		});
		match size {
			Some(size) => ControlFlow::Break(size),
			None => ControlFlow::Continue(()),
		}
		.xok()
	})
	.await
	.unwrap_or_else(|err| panic!("the shell never said its size: {err}"))
}

#[beet::test(timeout_ms = 240_000)]
#[ignore = "smoketest: needs `just build-wasm-shell` + chromedriver"]
async fn a_shell_is_worked_and_taken_up_elsewhere() {
	let served = serve(LOCAL, default()).await;
	let mut first = Tab::new(&served).await;
	first.host.goto("/desk").await;
	first.host.painted("/desk").await;
	first.host.open_from_menu(1).await;
	first.host.wait_for("bash-").await;
	let page = first.page().await;
	first.host.set_viewport(1100, 900).await.unwrap();
	first.host.goto(&page).await;
	first.host.wait_for("bash-").await;

	// a prompt, its terminal as large as the view
	first.host.click("[data-state-view]").await.unwrap();
	first.wait_for_view("[data-state-holds-lease]").await;
	first.enter("echo $((6 * 7)) apples").await;
	first.host.wait_for("42 apples").await;
	let (rows, columns) = terminal_size(&mut first, "at first").await;
	(rows > 10 && columns > 40).xpect_true();
	first.host.set_viewport(800, 700).await.unwrap();
	first.host.quiesce().await;
	let (fewer_rows, fewer_columns) =
		terminal_size(&mut first, "resized").await;
	(fewer_rows < rows && fewer_columns < columns).xpect_true();

	// a full-screen program, its keys among them ones a page or a browser takes
	first.enter("clear; seq 1000 | less").await;
	first.host.wait_for("\n1\n2\n3").await;
	first.host.press(Key::Character("G".into())).await;
	first.host.wait_for("1000").await;
	first.host.press(Key::PageUp).await;
	first.host.wait_for_absence("1000").await;
	first.host.press(Key::Character("q".into())).await;
	first.host.wait_for("bash-").await;

	// a job goes on while the network is out, and is caught up with
	first
		.enter("clear; for i in $(seq 1 30); do echo tick $i; sleep 0.1; done; echo the job is over")
		.await;
	first.host.wait_for("tick 3").await;
	first.network.cut();
	first.wait_for_view("[data-state-cut-off]").await;
	time_ext::sleep_millis(3500).await;
	first.host.shows("\nthe job is over").await.xpect_false();
	first.network.mend();
	first.host.wait_for("\nthe job is over").await;
	first.wait_for_view(":not([data-state-cut-off])").await;
	first.enter("clear; fruit=pears; echo kept $fruit").await;
	first.host.wait_for("\nkept pears").await;

	// the same shell in another browser, which reads and selects on its own
	let mut second = Tab::new(&served).await;
	second.host.goto(&page).await;
	second.host.wait_for("\nkept pears").await;
	let shown = second.swapped_cells().await;
	second.drag().await;
	second.host.quiesce().await;
	(second.swapped_cells().await > shown).xpect_true();
	first.swapped_cells().await.xpect_eq(shown);
	second.host.type_text("nobody").await;
	second.host.quiesce().await;
	first.is_view("[data-state-holds-lease]").await.xpect_true();
	first.host.shows("nobody").await.xpect_false();
	// handed the lease, it types where the first left off, by a click on what
	// it selected, which is painted anew under the button
	second.click_slowly().await;
	second.wait_for_view("[data-state-holds-lease]").await;
	first.wait_for_view(":not([data-state-holds-lease])").await;
	second.enter("clear; echo $fruit from the second").await;
	first.host.wait_for("\npears from the second").await;

	// closing a tab ends nothing
	first.host.close().await;
	second.enter("clear; echo still $fruit").await;
	second.host.wait_for("\nstill pears").await;
	second.host.close().await;
	served.close().await;
}

#[beet::test(timeout_ms = 240_000)]
#[ignore = "smoketest: needs `just build-wasm-shell` + chromedriver"]
async fn an_account_takes_its_shell_up_where_it_signs_in() {
	takes_an_accounts_shell_up(LOCAL).await;
}

/// The same where the shell is served to other machines, a page's coming by
/// loopback making nobody the machine's own person.
#[beet::test(timeout_ms = 240_000)]
#[ignore = "smoketest: needs the address `just test-shell-remote` gives it"]
async fn a_remote_account_takes_its_shell_up() {
	takes_an_accounts_shell_up(REMOTE).await;
}

/// An account's shell, opened by it on another of its devices, is shown by a
/// browser it signs in from and worked there, and by no browser nobody signed in
/// from, nor by its own once it signs out: all served at `address`.
async fn takes_an_accounts_shell_up(address: &str) {
	const HANDLE: &str = "beetlover.pds.example";
	let did = Did::parse(EmulatorPds::TEST_DID).unwrap();
	let pds = TestPds::spawn(did.clone()).await;
	pds.set_handle(&did, HANDLE).await;
	let served = serve(address, pds.resolver()).await;
	let is_remote = address != LOCAL;

	// opened by another of its devices, proved as a tab is
	let homepage = Url::parse("https://beetmania.beet.org").unwrap();
	let service = RecordsClient::service(homepage.authority().unwrap());
	let token = pds.service_auth(&did, &service, &ShellAttach::METHOD).await;
	let url = format!(
		"{}/account-shell/attach",
		served.url().replacen("http", "ws", 1)
	);
	let link = PtySessionLink::new(PtySessionDial::web_socket(
		Url::parse(url).unwrap(),
		move |_| {
			let token = token.clone().xsome();
			async move { SocketProof { token }.xok() }
		},
	))
	.with_owner(Caller::Package);
	let key = App::new()
		.add_plugins((AsyncPlugin, ServerPlugin))
		.world_mut()
		.run_async_local_then(async move |world| {
			link.start(&world, default()).await
		})
		.await
		.unwrap();
	let page = format!("/terminal/{key}");

	let mut tab = Tab::new(&served).await;
	tab.host.stand_in(&SignInNetwork::new(&pds)).await;
	tab.host.goto(&page).await;
	tab.host.wait_for("No such shell").await;
	if is_remote {
		// nor is it the machine's own person, though its page is by loopback
		BrowserHost::poll_work(async || {
			Ok(match tab.host.log().contains("may not use this") {
				true => ControlFlow::Break(()),
				false => ControlFlow::Continue(()),
			})
		})
		.await
		.unwrap();
	}
	tab.host.goto("/").await;
	tab.host.sign_in_as(HANDLE).await;
	tab.host.goto(&page).await;
	tab.host.wait_for("bash-").await;
	tab.host.click("[data-state-view]").await.unwrap();
	tab.wait_for_view("[data-state-holds-lease]").await;
	tab.enter("clear; echo $((6 * 7)) beets").await;
	tab.host.wait_for("\n42 beets").await;
	// what proved it is nowhere a page or its server writes
	tab.host.log().xnot().xpect_contains("eyJ");

	// signed out, the page it is on forgets it at once, and so does the next
	tab.host.click_text("Sign out").await;
	tab.host.wait_for_absence("42 beets").await;
	tab.host.wait_for("No such shell").await;
	tab.host.goto(&page).await;
	tab.host.painted(&page).await;
	tab.host.wait_for("No such shell").await;
	// a provider refuses a request on its way to answering it, to hand out a
	// nonce
	tab.host
		.failed_responses()
		.into_iter()
		.filter(|response| !response.contains(&pds.url))
		.collect::<Vec<_>>()
		.xpect_empty();
	tab.host.allow_faults("Failed to load resource");
	if is_remote {
		tab.host.allow_faults("may not use this");
	}
	tab.host.close().await;
	served.close().await;
}
