//! The starters (`examples/starters/`) in Chromium and in Firefox: a person
//! picks one from a page and has a list of their own running, at an address of
//! its own, belonging to the account they signed in with. They let somebody in,
//! who sees it and changes it with them, while nobody else is shown a word of
//! it, and it is there still, where it was, once its host starts again. They
//! stop it from the page they picked it from.
//!
//! ```sh
//! just test-starters-browser   # building the runtimes they boot first
//! ```
beet::test_main!();

use beet::prelude::webdriver::*;
use beet::prelude::*;
use std::sync::Arc;

/// The starters' directory, the entry's source directory.
const ENTRY_DIR: &str = "examples/starters";
/// The entry document offering them.
const ENTRY: &str = "main.bsx";
/// What the host's directory holds: the page to pick from and the one starter
/// picked, each with the runtime it boots.
const HELD: &[&str] = &[
	ENTRY,
	"Start.bsx",
	"Shell.bsx",
	"runtime/beet-ui/browser/main.wasm",
	"runtime/beet-ui/browser/main.js",
	"shared-list/main.bsx",
	"shared-list/SharedList.bsx",
	"shared-list/Shell.bsx",
	"shared-list/runtime/beet-ui/browser/main.wasm",
	"shared-list/runtime/beet-ui/browser/main.js",
];

/// What each task of the list is shown under.
const TASK: &str = "What needs doing";

/// The host offering the starters, open in a tab.
struct Starters {
	host: BrowserHost,
	/// Whose accounts its people sign in to.
	pds: Arc<TestPds>,
}

impl core::ops::Deref for Starters {
	type Target = BrowserHost;
	fn deref(&self) -> &Self::Target { &self.host }
}

impl core::ops::DerefMut for Starters {
	fn deref_mut(&mut self) -> &mut Self::Target { &mut self.host }
}

impl Starters {
	/// Serve the starters held in `dir` to a tab of the browser `driver`
	/// drives, whose people's accounts are `pds`'s.
	async fn open(driver: Driver, dir: &TempDir, pds: &Arc<TestPds>) -> Self {
		let resolver = pds.resolver();
		let mut host = BrowserHost::serve_in_with_plugins(
			driver,
			FsStore::new(dir.path().clone()),
			ENTRY,
			"",
			move |app: &mut App| {
				let copies = resolver.clone();
				app.insert_resource(resolver.clone()).insert_resource(
					LaunchApp::new(move || {
						let mut app = App::new();
						app.add_plugins(SecondAppPlugins)
							.insert_resource(copies.clone());
						app.world_mut().spawn(BrowserHost::registration());
						app
					}),
				);
			},
		)
		.await;
		host.stand_in(&SignInNetwork::new(pds)).await;
		Self {
			host,
			pds: pds.clone(),
		}
	}

	/// Follow the page's link to the list the person signed in as `handle`
	/// has, and sign in there, an origin of its own where nobody is yet.
	async fn open_theirs(&mut self, handle: &str) {
		self.wait_for("Open your shared-list").await;
		self.click_link("Open your shared-list").await;
		self.wait_for("Only the people in it see this list").await;
		self.sign_in_as(handle).await;
	}

	/// The origin of the open page.
	async fn origin(&self) -> Value {
		self.evaluate("location.origin").await.unwrap()
	}

	async fn close(self) {
		self.host
			.close_signed_in(&[self.pds.url.clone(), self.pds.issuer()])
			.await;
	}

	/// The starters as they are on disk, in a directory a run writes to.
	fn held() -> TempDir {
		let dir = TempDir::new().unwrap();
		let source = fs_ext::workspace_root().join(ENTRY_DIR);
		for path in HELD {
			fs_ext::write(
				dir.path().join(path),
				fs_ext::read(source.join(path)).unwrap(),
			)
			.unwrap();
		}
		// its records there too, no other run's
		let entry = fs_ext::read_to_string(source.join(ENTRY)).unwrap();
		entry.as_str().xpect_contains(ENTRY_DIR);
		let entry = entry.replace(ENTRY_DIR, &dir.path().to_string());
		fs_ext::write(dir.path().join(ENTRY), entry).unwrap();
		dir
	}

	/// An account of `pds` going by `name` beneath its domain.
	async fn person(pds: &TestPds, did: &str, name: &str) -> String {
		let did = Did::parse(did).unwrap();
		let handle = format!("{name}.{}", SignInNetwork::PROVIDER);
		pds.add_account(&did).await;
		pds.set_handle(&did, &handle).await;
		handle
	}

	/// Sign out of the open page and in to it as `handle`.
	async fn become_person(&mut self, handle: &str) {
		self.click_text("Sign out").await;
		self.wait_for("Sign in").await;
		self.sign_in_as(handle).await;
	}
}

/// A person picks a list, has theirs running, and lets one other in to it.
async fn a_person_starts_a_list_of_their_own(driver: Driver) {
	let publisher = Did::parse(EmulatorPds::TEST_DID).unwrap();
	let pds = Arc::new(TestPds::spawn(publisher).await);
	let ada =
		Starters::person(&pds, "did:plc:bbbbbbbbbbbbbbbbbbbbbbbb", "ada").await;
	let bea =
		Starters::person(&pds, "did:plc:cccccccccccccccccccccccc", "bea").await;
	let eve =
		Starters::person(&pds, "did:plc:dddddddddddddddddddddddd", "eve").await;
	let dir = Starters::held();
	let mut host = Starters::open(driver, &dir, &pds).await;

	host.goto("/").await;
	host.wait_for("Sign in").await;
	host.sign_in_as(&ada).await;
	host.click_text("Start a shared list").await;
	host.open_theirs(&ada).await;
	host.click_text("Add a task").await;
	host.wait_for_count(TASK, 1).await;
	let origin = host.origin().await;

	// one let in sees it and changes it
	host.click_control("Their handle").await;
	host.type_text(&bea).await;
	host.click_text("Invite").await;
	host.wait_for("Take out").await;
	host.become_person(&bea).await;
	host.wait_for_count(TASK, 1).await;
	host.click_text("Add a task").await;
	host.wait_for_count(TASK, 2).await;

	// and one who isn't sees none of it
	host.become_person(&eve).await;
	host.wait_for("Only who is let in sees who is").await;
	host.count_text(TASK).await.xpect_eq(0);
	host.close().await;

	// its host started again, it is where it was with what was in it
	let mut host = Starters::open(driver, &dir, &pds).await;
	host.goto("/").await;
	host.wait_for("Sign in").await;
	host.sign_in_as(&ada).await;
	host.open_theirs(&ada).await;
	host.wait_for_count(TASK, 2).await;
	host.origin().await.xpect_eq(origin.clone());

	// stopped, it is at that address no more
	host.goto("/").await;
	host.wait_for("Open your shared-list").await;
	host.click_text("Stop it").await;
	host.wait_for_count("Open your shared-list", 0).await;
	let origin = origin.as_str().unwrap().to_string();
	while Request::get(&origin).send().await.is_ok() {
		time_ext::sleep(Duration::from_millis(50)).await;
	}
	host.close().await;
}

#[beet_core::test(timeout_ms = 300_000)]
#[ignore = "drives a browser booting the built runtime"]
async fn a_person_starts_a_list_in_chromium() {
	a_person_starts_a_list_of_their_own(Driver::Chromedriver).await;
}

#[beet_core::test(timeout_ms = 300_000)]
#[ignore = "drives a browser booting the built runtime"]
async fn a_person_starts_a_list_in_firefox() {
	a_person_starts_a_list_of_their_own(Driver::Geckodriver).await;
}
