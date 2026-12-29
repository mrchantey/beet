//! The sign in fixture (`tests/sign_in/`), in Chromium and in Firefox against
//! a PDS of beet's own: a person signs in from a page, is still signed in after a
//! reload, writes a record to their own repo and signs out, the site a host that
//! runs nothing throughout, and two tabs of theirs refresh a lapsed session once
//! between them. What they allow on one device is allowed on another, a
//! theme set there worn there, and a second person of one browser sees none of it. Their provider is one no page has heard of, found from their
//! handle alone, and one that lacks what a page needs is named with it. A person
//! joins a club from its page and reports someone, and its moderator answers.
//! A person with no account begins one from the same page, on the pages of a
//! whole PDS, and gets back in to it when they forget their password.
//!
//! ```sh
//! just test-sign-in-browser   # building the fixture's runtime first
//! ```
beet::test_main!();

use beet::exports::bevy::input::keyboard::Key;
use beet::prelude::webdriver::*;
use beet::prelude::*;
use std::sync::Arc;

/// The fixture's directory, the entry's source directory.
const ENTRY_DIR: &str = "tests/sign_in";
/// The entry document within it.
const ENTRY: &str = "main.bsx";
/// What the site's store holds: the entry, its documents and the runtime its
/// page boots.
const SEEDED: &[&str] = &[
	ENTRY,
	"beats.bsx",
	"checkout.bsx",
	"club.bsx",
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

/// The user's profile in their public repo, and the one in their home, each
/// another account's collection.
const PUBLIC_PROFILE: &str = "app.bsky.actor.profile";
const HOME_PROFILE: &str = "org.beet.profile";

/// The site open in a tab, and the PDS its user's account is on.
struct SignInHost {
	host: BrowserHost,
	/// Where the beat's lexicon is published, and the user's account is but
	/// for one begun from the page.
	pds: Arc<TestPds>,
	/// Where the user's provider listens.
	provider: String,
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
	async fn open(driver: Driver, pds: impl Into<Arc<TestPds>>) -> Self {
		let pds = pds.into();
		let provider = pds.url.clone();
		Self::open_at(driver, pds, provider).await
	}

	/// [`open`](Self::open) where the user's provider is another, listening
	/// at `provider`.
	async fn open_at(
		driver: Driver,
		pds: impl Into<Arc<TestPds>>,
		provider: String,
	) -> Self {
		let pds = pds.into();
		let did = pds.did.clone();
		pds.set_handle(&did, HANDLE).await;
		let repo = pds.repo(&did).await;
		let collections = [
			(BEAT, "tid", "title"),
			(PUBLIC_PROFILE, "literal:self", "displayName"),
			(HOME_PROFILE, "literal:self", "city"),
		];
		for (collection, key, field) in collections {
			repo.put(&Rkeyed::new(
				Rkey::parse(collection).unwrap(),
				Self::lexicon(&Nsid::parse(collection).unwrap(), key, field),
			))
			.await
			.unwrap();
		}
		let collections = collections
			.map(|(collection, ..)| Nsid::parse(collection).unwrap());

		let store = ExampleStore::seeded(ENTRY_DIR, SEEDED).await;
		let mut host = BrowserHost::serve_in(driver, store, ENTRY, "").await;
		host.add_preload_script(&Self::stand_in(&pds, &provider, &collections))
			.await
			.unwrap();
		// a first visit asks for every file the site is
		host.goto("/").await;
		host.wait_for("Sign in").await;
		host.quiesce().await;
		for (path, heading) in [("/checkout", "Checkout"), ("/club", "Club")] {
			host.goto(path).await;
			host.wait_for(heading).await;
			host.quiesce().await;
		}
		// the address no visitor has allowed yet
		host.claim_faults("is unauthorized");
		host.serve_recorded(&[
			OAuthPublic::METADATA_PATH,
			OAuthPublic::CALLBACK_PATH,
		])
		.await;
		host.goto("/").await;
		host.wait_for("Sign in").await;
		Self {
			host,
			pds,
			provider,
		}
	}

	/// The lexicon of `collection`, a text `field`.
	fn lexicon(collection: &Nsid, key: &str, field: &str) -> LexiconDoc {
		let mut set = LexiconSet::default();
		set.insert_collection(
			collection,
			key,
			&ValueSchema::Struct(StructSchema {
				fields: vec![
					NamedFieldSchema::new(
						field,
						ValueSchema::String(default()),
					)
					.optional(),
				],
				..default()
			}),
		)
		.unwrap();
		set.get(collection.as_str()).unwrap().clone()
	}

	/// A script standing in for the network past this machine: the resolver
	/// of names' TXT records, holding only the lexicons', the PLC directory
	/// and the user's provider. No other host
	/// answers, so a sign in needs none.
	fn stand_in(pds: &TestPds, provider: &str, collections: &[Nsid]) -> String {
		let lexicons = collections
			.iter()
			.map(|collection| collection.lexicon_record())
			.collect::<Vec<_>>();
		format!(
			"() => {{
				const real = globalThis.fetch;
				const answer = (name) => {lexicons:?}.includes(name)
					? [{{ name, type: 16, TTL: 60, data: '\"did={did}\"' }}] : [];
				globalThis.fetch = (input, init) => {{
					const url = new URL(input.url ?? input, location.href);
					if (url.href.startsWith('{doh}')) {{
						const body = {{ Status: 0, Answer: answer(url.searchParams.get('name')) }};
						return Promise.resolve(new Response(JSON.stringify(body), {{
							headers: {{ 'content-type': 'application/dns-json' }},
						}}));
					}}
					for (const [service, local] of [['https://{PROVIDER}', '{provider}'], ['{plc}', '{directory}']]) {{
						if (url.href.startsWith(service)) {{
							return real(local + url.href.slice(service.length), init);
						}}
					}}
					if (url.hostname !== '127.0.0.1') return Promise.reject(new TypeError('Failed to fetch'));
					return real(input, init);
				}};
			}}",
			did = pds.did,
			doh = DohResolver::CLOUDFLARE,
			plc = DidResolver::PLC_DIRECTORY,
			directory = pds.plc.url,
		)
	}

	/// Type the user's handle and submit it.
	async fn submit(&mut self, handle: &str) {
		self.click_control("you.example.com").await;
		self.type_text(handle).await;
		self.press(Key::Enter).await;
	}

	/// Submit the user's handle, leave for their server and answer it, back
	/// on the page.
	async fn sign_in(&mut self, answer: &str) {
		self.submit(HANDLE).await;
		let consent = format!("Sign in as {}", self.pds.did);
		self.wait_for(&consent).await;
		self.click_link(answer).await;
		self.wait_for("Beats").await;
	}

	/// Sign the account of `handle` in at the checkout.
	async fn check_out_as(&mut self, handle: &str) {
		self.sign_in_at("/checkout", "Checkout", handle).await;
	}

	/// Sign the account of `handle` in on the page at `path`.
	async fn sign_in_at(&mut self, path: &str, heading: &str, handle: &str) {
		self.goto(path).await;
		self.wait_for(heading).await;
		self.submit(handle).await;
		self.wait_for("Sign in as").await;
		self.click_link("Approve").await;
		self.wait_for(&format!("Signed in as {handle}")).await;
	}

	/// `did`'s home as their own server keeps it.
	async fn home(&self, did: &Did) -> TableStore {
		let home = TableStore::new(PdsTableStore::new(
			self.pds
				.repo(did)
				.await
				.space(SpaceRef::home(did.clone()))
				.unwrap(),
		));
		home.store_create().await.unwrap();
		home
	}

	/// Close the browser, the site itself having failed nothing it was asked
	/// for. A provider refuses a request on its way to answering it, ie to
	/// hand out a nonce, Firefox asks any site for a favicon, and `faults`
	/// are what the console says of a case's own.
	async fn close(mut self, faults: &[&str]) {
		let expected = [
			self.pds.url.clone(),
			self.pds.issuer(),
			self.provider.clone(),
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

	/// The partition of the site's tables its pages show, a visitor's none.
	async fn opened(&self) -> Value {
		self.host
			.evaluate(&format!(
				"localStorage.getItem('{}sign-in')",
				PaintReplica::PARTITION
			))
			.await
			.unwrap()
	}

	/// The titles of the beats in the user's repo.
	async fn beats(&self) -> Vec<String> {
		Self::beats_of(self.pds.repo(&self.pds.did).await).await
	}

	/// The titles of the beats in the repo of `account`.
	async fn beats_of(account: Pds) -> Vec<String> {
		TableStore::new(PdsTableStore::new(account.public().unwrap()))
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
		"atproto repo:{BEAT}?action=create {} {} {}",
		AtprotoOAuth::PARTICIPATE,
		AtprotoOAuth::MODERATE,
		AtprotoOAuth::HOME
	))]);
	host.reload().await;
	host.wait_for(&format!("Signed in as {HANDLE}")).await;
	let did = host.pds.did.to_string();
	host.opened().await.xpect_eq(Value::str(did));

	host.click_text("Add kick").await;
	host.wait_for("beat kick").await;
	host.beats().await.xpect_eq(vec!["kick".to_string()]);

	host.click_text("Sign out").await;
	host.wait_for_absence("Signed in as").await;
	host.opened().await.xpect_eq(Value::Null);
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
	host.submit(HANDLE).await;
	let issuer = host.pds.issuer().replace("http://", "");
	host.wait_for(&format!("{issuer} cannot sign you in here"))
		.await;
	host.wait_for("answers no cross-origin request at `/oauth/par`")
		.await;
	host.close(&["/oauth/par"]).await;
}

/// A person with no account begins one from the page and is signed in to it:
/// they read what the provider asks before they leave, are sent a code, and
/// let the page in. Having forgotten their password they return by another
/// code, which ends the sign in the page held, and they hold a key of their
/// own, made in their browser, that the provider is told the public half of.
async fn a_person_begins_an_account_and_gets_back_in(driver: Driver) {
	const EMAIL: &str = "bea@example.com";
	let publisher = TestPds::spawn(did()).await;
	let provider =
		ServedPds::spawn_with(publisher.plc.clone(), |_, _| {}).await;
	let mut host =
		SignInHost::open_at(driver, publisher, provider.url.clone()).await;
	let name = provider.url.replace("http://", "");

	host.click_text("Create an account").await;
	host.wait_for("would keep your account").await;
	host.wait_for(
		"Anyone may begin one. The name it gives you ends in .pds.example.",
	)
	.await;
	host.click_text("Go there to begin").await;
	host.wait_for(&format!("Your account is kept by {name}"))
		.await;
	host.click_link("Create an account").await;
	fill(&mut host, "Email address", EMAIL).await;
	host.click_text("Send me a code").await;
	host.wait_for("A message is on its way").await;
	let code = provider.code_for(EMAIL).await;
	fill(&mut host, "The code you were sent", &code).await;
	fill(&mut host, "Handle", "bea").await;
	fill(&mut host, "New password", "seven quiet lanterns").await;
	host.click_text("Create my account").await;
	host.wait_for("You are bea.pds.example").await;
	host.click_text("Allow").await;
	host.wait_for("Signed in as bea.pds.example").await;

	host.click_text("Add kick").await;
	host.wait_for("beat kick").await;
	let did = HandleResolver::service(&provider.url)
		.resolve("bea.pds.example")
		.await
		.unwrap();
	let account = Pds::new(
		XrpcPds::new(did.clone())
			.with_endpoint(&provider.url)
			.with_resolver(provider.plc.resolver()),
	);
	SignInHost::beats_of(account)
		.await
		.xpect_eq(vec!["kick".to_string()]);

	let site = host.route_url("/").to_string();
	visit(&mut host, &format!("{}/account/reset", provider.url)).await;
	fill(&mut host, "Email address", EMAIL).await;
	let sent = provider.mail.sent().len();
	host.click_text("Send me a code").await;
	host.wait_for("a code is on its way").await;
	BrowserHost::poll_work(async || {
		Ok(match provider.mail.sent().len() > sent {
			true => ControlFlow::Break(()),
			false => ControlFlow::Continue(()),
		})
	})
	.await
	.unwrap();
	let code = provider.code_for(EMAIL).await;
	fill(&mut host, "The code you were sent", &code).await;
	fill(&mut host, "New password", "eight loud lanterns").await;
	host.click_text("Use this password").await;
	host.wait_for("Your account at").await;

	let sent = provider.mail.sent().len();
	host.click_text("Add or remove a key").await;
	host.wait_for("Make a key on this device").await;
	provider.mail.sent().len().xpect_eq(sent + 1);
	host.click_text("Make a key on this device").await;
	host.wait_for("Keep it somewhere").await;
	let shown = host
		.evaluate(
			"document.querySelector('[data-own-key-kept] textarea').value",
		)
		.await
		.unwrap();
	let key = OwnKey::parse(shown.as_str().unwrap()).unwrap();
	let code = provider.code_for(EMAIL).await;
	fill(&mut host, "The code you were sent", &code).await;
	host.click_text("I have kept it, use it").await;
	host.wait_for("Add or remove a key").await;
	provider.plc.latest(&did).rotation_keys[0]
		.as_str()
		.xpect_eq(key.did_key().to_string());

	// the page's own sign in was ended by the new password, which it learns
	// as it syncs its user's home
	visit(&mut host, &site).await;
	host.wait_for("your sign in has ended").await;
	host.wait_for_absence("Signed in as").await;
	host.close(&["the sign in has ended", "holds no session that works"])
		.await;
}

/// Type `text` in the field the open page labels `label`.
async fn fill(host: &mut SignInHost, label: &str, text: &str) {
	host.wait_for(label).await;
	host.click_control_of(label, 0).await;
	host.type_text(text).await;
}

/// Open `url`, of any site, in the tab, once what the page left has in flight
/// has landed: Firefox fails a read its page leaves behind.
async fn visit(host: &mut SignInHost, url: &str) {
	host.quiesce().await;
	host.evaluate(&format!("location.href = {url:?}"))
		.await
		.ok();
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
	// the tab behind the other runs one turn a second in Firefox
	BrowserHost::poll_work(async || {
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
	BrowserHost::poll_work(async || {
		Ok(match text(&other).await.contains("Signed in as") {
			true => ControlFlow::Continue(()),
			false => ControlFlow::Break(()),
		})
	})
	.await
	.unwrap();
	host.close(&[]).await;
}

/// A person's profiles are read from their account, the one in their home once
/// they allow it, which another device of theirs never asks again, wearing the
/// theme they set besides. Revoked on one, it is asked for on the other, and a
/// second person of one browser finds nothing of the first's.
async fn a_home_follows_its_person(driver: Driver) {
	let pds = Arc::new(TestPds::spawn(did()).await);
	let mut laptop = SignInHost::open(driver, pds.clone()).await;
	let ada = pds.did.clone();
	let home = laptop.home(&ada).await;
	let write = async |store: TableStore, collection: &str, value: Value| {
		Records::user(TableStore::new(InMemoryTableStore::new()))
			.with_home(store)
			.put_home(&Nsid::parse(collection).unwrap(), value)
			.await
			.unwrap();
	};
	let public = TableStore::new(PdsTableStore::new(
		pds.repo(&ada).await.public().unwrap(),
	));
	write(public, PUBLIC_PROFILE, value!({ "displayName": "Ada" })).await;
	write(home.clone(), HOME_PROFILE, value!({ "city": "Melbourne" })).await;
	write(
		home.clone(),
		"org.beet.ui.theme",
		value!({ "scheme": "Dark" }),
	)
	.await;

	// whose settings the next page shows before a runtime starts
	let settings_of = async |host: &SignInHost| {
		host.evaluate(&format!(
			"localStorage.getItem({:?})",
			format!("{}{}", PaintReplica::PARTITION, HomeTableStore::DEVICE_DB)
		))
		.await
		.unwrap()
		.as_str()
		.ok()
		.map(str::to_string)
	};
	settings_of(&laptop).await.xpect_none();
	laptop.check_out_as(HANDLE).await;
	laptop.wait_for("Hello Ada").await;
	laptop.wait_for("Not now").await;
	settings_of(&laptop)
		.await
		.unwrap()
		.xpect_eq(ada.to_string());
	laptop.shows("Melbourne").await.xpect_false();
	laptop.click_text("Allow").await;
	laptop.wait_for("Shipping to Melbourne").await;
	let authorizations = Authorizations::new(home.clone());
	let allowed = BrowserHost::poll_work(async || {
		Ok(match authorizations.list().await?.pop() {
			Some(allowed) => ControlFlow::Break(allowed),
			None => ControlFlow::Continue(()),
		})
	})
	.await
	.unwrap();

	let mut phone = SignInHost::open(driver, pds.clone()).await;
	phone.check_out_as(HANDLE).await;
	phone.wait_for("Hello Ada").await;
	phone.wait_for("Shipping to Melbourne").await;
	phone.shows("Not now").await.xpect_false();
	// each record of a home is shown as it lands, the theme's after the
	// profile's
	BrowserHost::poll_work(async || {
		let is_worn = phone
			.evaluate(&format!(
				"document.querySelector('.{}') !== null",
				ColorScheme::DARK_CLASS.as_selector()
			))
			.await?;
		Ok(match is_worn.as_bool()? {
			true => ControlFlow::Break(()),
			false => ControlFlow::Continue(()),
		})
	})
	.await
	.unwrap();

	// revoked from another device, the next page asks again
	authorizations
		.revoke(&allowed.package, None)
		.await
		.unwrap()
		.xpect_true();
	laptop.reload().await;
	laptop.wait_for("Not now").await;
	laptop.shows("Melbourne").await.xpect_false();

	// the same browser, signed out and then another's
	laptop.click_text("Sign out").await;
	laptop.wait_for_absence("Signed in as").await;
	laptop.shows("Melbourne").await.xpect_false();
	laptop.wait_for("Hello stranger").await;
	settings_of(&laptop).await.xpect_none();
	let grace = Did::parse("did:plc:7bxw2ljdoqcny4rio7oiqsru").unwrap();
	let handle = format!("grace.{PROVIDER}");
	pds.add_account(&grace).await;
	pds.set_handle(&grace, &handle).await;
	laptop.check_out_as(&handle).await;
	laptop.wait_for("Not now").await;
	settings_of(&laptop)
		.await
		.unwrap()
		.xpect_eq(grace.to_string());
	laptop.click_text("Allow").await;
	laptop.wait_for_absence("Not now").await;
	laptop.shows("Shipping to your address").await.xpect_true();
	authorizations.list().await.unwrap().xpect_empty();
	// what is not yet allowed is said on the console too
	laptop.close(&["is unauthorized"]).await;
	phone.close(&["is unauthorized"]).await;
}

/// A person joins the club that invited them, reports its founder, and is told
/// it was sent. Signed in as the club, a moderator finds the report and leaves
/// it be. The runtime holds the club's controls since a page names them.
async fn a_club_is_joined_and_moderated(driver: Driver) {
	let pds = Arc::new(TestPds::spawn(did()).await);
	let club = Did::parse("did:plc:gardengardengardengarden").unwrap();
	let ada = Did::parse("did:plc:bbbbbbbbbbbbbbbbbbbbbbbb").unwrap();
	let club_handle = format!("garden.{PROVIDER}");
	pds.add_account(&ada).await;
	pds.set_handle(&ada, &format!("ada.{PROVIDER}")).await;
	pds.add_group(&club, &ada).await.unwrap();
	pds.set_handle(&club, &club_handle).await;
	PersonGroups::new(pds.pds(&pds.login().await).0)
		.with_resolver(pds.resolver())
		.inbox()
		.await
		.unwrap();
	GroupRoster::new(pds.pds(&pds.login_as(&club).await).0)
		.invite(&did(), InviteRecord::new())
		.await
		.unwrap();

	let mut host = SignInHost::open(driver, pds.clone()).await;
	host.sign_in_at("/club", "Sign in to join", HANDLE).await;
	// a group's name is its members' to read
	host.wait_for(&format!("{club_handle} invites you")).await;
	host.click_text("Join").await;
	host.wait_for("You are in Garden club: member").await;
	host.click_text("Report").await;
	host.wait_for("Report to Garden club").await;
	host.click_control("What is wrong").await;
	host.type_text("spam again").await;
	host.click_text("Report to Garden club").await;
	host.wait_for("The moderators of Garden club will look at it")
		.await;
	host.click_text("Sign out").await;
	host.wait_for("Sign in to join").await;

	host.sign_in_at("/club", "Sign in to join", &club_handle)
		.await;
	host.wait_for("reported once").await;
	host.wait_for("spam again").await;
	host.click_text("Leave it as it is").await;
	host.wait_for("Nothing waits for the moderators of Garden club")
		.await;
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
			async fn a_person_begins_an_account_and_gets_back_in() {
				super::a_person_begins_an_account_and_gets_back_in($driver)
					.await;
			}

			#[beet_core::test(timeout_ms = 300_000)]
			#[ignore = "drives a browser booting the built runtime"]
			async fn two_tabs_refresh_once() {
				super::two_tabs_refresh_once($driver).await;
			}

			#[beet_core::test(timeout_ms = 300_000)]
			#[ignore = "drives a browser booting the built runtime"]
			async fn a_home_follows_its_person() {
				super::a_home_follows_its_person($driver).await;
			}

			#[beet_core::test(timeout_ms = 300_000)]
			#[ignore = "drives a browser booting the built runtime"]
			async fn a_club_is_joined_and_moderated() {
				super::a_club_is_joined_and_moderated($driver).await;
			}
		}
	};
}

browser_cases!(chromium, Driver::Chromedriver);
browser_cases!(firefox, Driver::Geckodriver);
