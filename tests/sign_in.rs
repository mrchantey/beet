//! The sign in fixture (`tests/sign_in/`), in Chromium and in Firefox against
//! a PDS of beet's own: a person signs in from a page, is still signed in after a
//! reload, writes a record to their own repo and signs out, the site a host that
//! runs nothing throughout, and two tabs of theirs refresh a lapsed session once
//! between them. Their provider is one no page has heard of, found from their
//! handle alone, and one that lacks what a page needs is named with it.
//!
//! ```sh
//! just test-sign-in-browser   # building the fixture's runtime first
//! ```
beet::test_main!();

use beet::exports::bevy::input::keyboard::Key;
use beet::prelude::webdriver::*;
use beet::prelude::*;

/// The fixture's directory, the entry's source directory.
const ENTRY_DIR: &str = "tests/sign_in";
/// The entry document within it.
const ENTRY: &str = "main.bsx";
/// What the site's store holds: the entry, its documents and the runtime its
/// page boots.
const SEEDED: &[&str] = &[
	ENTRY,
	"beats.bsx",
	"templates/Shell.bsx",
	"runtime/beet-ui/browser/main.wasm",
	"runtime/beet-ui/browser/main.js",
];
/// The user's provider, which lends the names beneath its own.
const PROVIDER: &str = "pds.example";
/// The user's handle, lent by their provider.
const HANDLE: &str = "beetlover.pds.example";
/// The collection the page writes, another account's.
const BEAT: &str = "org.beet.beetmania.beat";

/// The site open in a tab, and the PDS its user's account is on.
struct SignInHost {
	host: BrowserHost,
	pds: TestPds,
}

impl core::ops::Deref for SignInHost {
	type Target = BrowserHost;
	fn deref(&self) -> &Self::Target { &self.host }
}

impl core::ops::DerefMut for SignInHost {
	fn deref_mut(&mut self) -> &mut Self::Target { &mut self.host }
}

impl SignInHost {
	/// The site served by a host that runs nothing to a tab of the browser `driver`
	/// drives, its user's provider `pds`.
	async fn open(driver: Driver, pds: TestPds) -> Self {
		let did = pds.did.clone();
		pds.set_handle(&did, HANDLE).await;
		let beat = Nsid::parse(BEAT).unwrap();
		pds.repo(&did)
			.await
			.put(&Rkeyed::new(
				Rkey::parse(BEAT).unwrap(),
				Self::lexicon(&beat),
			))
			.await
			.unwrap();

		let store = ExampleStore::seeded(ENTRY_DIR, SEEDED).await;
		let mut host = BrowserHost::serve_in(driver, store, ENTRY, "").await;
		host.add_preload_script(&Self::stand_in(&pds, &beat))
			.await
			.unwrap();
		// a first visit asks for every file the site is
		host.goto("/").await;
		host.wait_for("Sign in").await;
		host.quiesce().await;
		host.serve_recorded(&[
			OAuthPublic::METADATA_PATH,
			OAuthPublic::CALLBACK_PATH,
		])
		.await;
		host.goto("/").await;
		host.wait_for("Sign in").await;
		Self { host, pds }
	}

	/// The lexicon of a beat, a title.
	fn lexicon(collection: &Nsid) -> LexiconDoc {
		let mut set = LexiconSet::default();
		set.insert_collection(
			collection,
			"tid",
			&ValueSchema::Struct(StructSchema {
				fields: vec![NamedFieldSchema::new(
					"title",
					ValueSchema::String(default()),
				)],
				..default()
			}),
		)
		.unwrap();
		set.get(collection.as_str()).unwrap().clone()
	}

	/// A script standing in for the network past this machine: the resolver
	/// of names' TXT records, holding only the lexicon's, the PLC directory
	/// and the user's provider. No other host
	/// answers, so a sign in needs none.
	fn stand_in(pds: &TestPds, collection: &Nsid) -> String {
		format!(
			"() => {{
				const real = globalThis.fetch;
				const answer = (name) => name === '{lexicon}'
					? [{{ name, type: 16, TTL: 60, data: '\"did={did}\"' }}] : [];
				globalThis.fetch = (input, init) => {{
					const url = new URL(input.url ?? input, location.href);
					if (url.href.startsWith('{doh}')) {{
						const body = {{ Status: 0, Answer: answer(url.searchParams.get('name')) }};
						return Promise.resolve(new Response(JSON.stringify(body), {{
							headers: {{ 'content-type': 'application/dns-json' }},
						}}));
					}}
					for (const [service, local] of [['https://{PROVIDER}', '{pds}'], ['{plc}', '{directory}']]) {{
						if (url.href.startsWith(service)) {{
							return real(local + url.href.slice(service.length), init);
						}}
					}}
					if (url.hostname !== '127.0.0.1') return Promise.reject(new TypeError('Failed to fetch'));
					return real(input, init);
				}};
			}}",
			lexicon = collection.lexicon_record(),
			did = pds.did,
			doh = DohResolver::CLOUDFLARE,
			plc = DidResolver::PLC_DIRECTORY,
			pds = pds.url,
			directory = pds.plc.url,
		)
	}

	/// Type the user's handle and submit it.
	async fn submit(&mut self) {
		self.click_control("you.example.com").await;
		self.type_text(HANDLE).await;
		self.press(Key::Enter).await;
	}

	/// Submit the user's handle, leave for their server and answer it, back
	/// on the page.
	async fn sign_in(&mut self, answer: &str) {
		self.submit().await;
		let consent = format!("Sign in as {}", self.pds.did);
		self.wait_for(&consent).await;
		self.click_link(answer).await;
		self.wait_for("Beats").await;
	}

	/// Close the browser, the site itself having failed nothing it was asked
	/// for. A provider refuses a request on its way to answering it, ie to
	/// hand out a nonce, Firefox asks any site for a favicon, and `faults`
	/// are what the console says of a case's own.
	async fn close(mut self, faults: &[&str]) {
		let expected = [
			self.pds.url.clone(),
			self.pds.issuer(),
			"/favicon.ico".into(),
		];
		self.host
			.failed_responses()
			.into_iter()
			.filter(|response| {
				!expected.iter().any(|url| response.contains(url.as_str()))
			})
			.collect::<Vec<_>>()
			.xpect_empty();
		for fault in faults.iter().chain(&["Failed to load resource"]) {
			self.host.allow_faults(fault);
		}
		self.host.close().await;
	}

	/// The titles of the beats in the user's repo.
	async fn beats(&self) -> Vec<String> {
		TableStore::new(PdsTableStore::new(
			self.pds.repo(&self.pds.did).await.public().unwrap(),
		))
		.scan(BEAT, default())
		.await
		.unwrap()
		.rows
		.into_iter()
		.map(|row| {
			let (_, _, row) = row.into_parts();
			row.into_json_form()["title"].as_str().unwrap().to_string()
		})
		.collect()
	}
}

/// The account's did.
fn did() -> Did { Did::parse(EmulatorPds::TEST_DID).unwrap() }

/// The person's whole visit, their PDS and its authorization
/// server at different addresses.
async fn a_person_signs_in_writes_and_signs_out(driver: Driver) {
	let mut host =
		SignInHost::open(driver, TestPds::spawn_apart(did()).await).await;
	host.sign_in("Approve").await;
	host.wait_for(&format!("Signed in as {HANDLE}")).await;
	host.pds.seen().scopes.xpect_eq(vec![SmolStr::new(format!(
		"atproto repo:{BEAT}?action=create"
	))]);
	host.reload().await;
	host.wait_for(&format!("Signed in as {HANDLE}")).await;

	host.click_text("Add kick").await;
	host.wait_for("beat kick").await;
	host.beats().await.xpect_eq(vec!["kick".to_string()]);

	host.click_text("Sign out").await;
	host.wait_for_absence("Signed in as").await;
	host.shows("beat kick").await.xpect_false();
	host.reload().await;
	host.wait_for("Sign in").await;
	host.shows("Signed in as").await.xpect_false();
	host.pds.seen().revocations.xpect_eq(1);
	host.close(&[]).await;
}

/// A person who turns the site down is told so on the page they left.
async fn a_person_turns_it_down(driver: Driver) {
	let mut host = SignInHost::open(driver, TestPds::spawn(did()).await).await;
	host.sign_in("Deny").await;
	host.wait_for("access_denied").await;
	host.shows("Signed in as").await.xpect_false();
	host.close(&[]).await;
}

/// A provider that answers no page of another origin is named with what it
/// lacks, on the page the person is on.
async fn a_provider_lacking_something_is_named(driver: Driver) {
	let mut host =
		SignInHost::open(driver, TestPds::spawn_apart(did()).await).await;
	host.pds.refuse_cross_origin("/oauth/par");
	host.submit().await;
	let issuer = host.pds.issuer().replace("http://", "");
	host.wait_for(&format!("{issuer} cannot sign you in here"))
		.await;
	host.wait_for("answers no cross-origin request at `/oauth/par`")
		.await;
	host.close(&["/oauth/par"]).await;
}

/// Two tabs of one lapsed session each write, one refresh between them, and
/// a sign out in one signs the other out.
async fn two_tabs_refresh_once(driver: Driver) {
	let mut host = SignInHost::open(driver, TestPds::spawn(did()).await).await;
	host.sign_in("Approve").await;
	host.wait_for(&format!("Signed in as {HANDLE}")).await;
	let other = host
		.browser()
		.open(host.route_url("/").as_str(), true)
		.await
		.unwrap();
	let other =
		Page::new(BidiPage::new(host.session().clone(), other.as_str()));
	shows(&other, "Signed in as").await;

	host.pds.expire_tokens();
	let add = "[...document.querySelectorAll('button')].find((el) => el.textContent.includes('Add kick')).click()";
	// each write runs on after its click answers, the two at once
	host.evaluate(add).await.unwrap();
	other.evaluate(add).await.unwrap();
	host.wait_for("beat kick").await;
	shows(&other, "beat kick").await;
	poll_ext::poll_async(async || {
		Ok(match host.beats().await.len() {
			2 => ControlFlow::Break(()),
			_ => ControlFlow::Continue(()),
		})
	})
	.await
	.unwrap();
	host.pds.seen().refreshes.xpect_eq(1);

	host.click_text("Sign out").await;
	host.wait_for_absence("Signed in as").await;
	poll_ext::poll_async(async || {
		Ok(match text(&other).await.contains("Signed in as") {
			true => ControlFlow::Continue(()),
			false => ControlFlow::Break(()),
		})
	})
	.await
	.unwrap();
	host.close(&[]).await;
}

/// The rendered text of `tab`.
async fn text(tab: &Page) -> String {
	tab.evaluate("document.body ? document.body.innerText : ''")
		.await
		.unwrap()
		.as_str()
		.unwrap()
		.to_string()
}

/// Wait until `tab` shows `needle`.
async fn shows(tab: &Page, needle: &str) {
	BrowserHost::poll_work(async || {
		Ok(match text(tab).await.contains(needle) {
			true => ControlFlow::Break(()),
			false => ControlFlow::Continue(()),
		})
	})
	.await
	.unwrap();
}

macro_rules! browser_cases {
	($browser:ident, $driver:expr) => {
		mod $browser {
			use super::*;

			#[beet_core::test(timeout_ms = 300_000)]
			#[ignore = "drives a browser booting the built runtime"]
			async fn a_person_signs_in_writes_and_signs_out() {
				super::a_person_signs_in_writes_and_signs_out($driver).await;
			}

			#[beet_core::test(timeout_ms = 300_000)]
			#[ignore = "drives a browser booting the built runtime"]
			async fn a_person_turns_it_down() {
				super::a_person_turns_it_down($driver).await;
			}

			#[beet_core::test(timeout_ms = 300_000)]
			#[ignore = "drives a browser booting the built runtime"]
			async fn a_provider_lacking_something_is_named() {
				super::a_provider_lacking_something_is_named($driver).await;
			}

			#[beet_core::test(timeout_ms = 300_000)]
			#[ignore = "drives a browser booting the built runtime"]
			async fn two_tabs_refresh_once() {
				super::two_tabs_refresh_once($driver).await;
			}
		}
	};
}

browser_cases!(chromium, Driver::Chromedriver);
browser_cases!(firefox, Driver::Geckodriver);
