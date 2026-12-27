//! A PDS beet serves among servers beet did not write: Bluesky's PDS and
//! relay and the reference directory of dids, each on its fixed local port.
//! `just test-pds-peers` builds and starts them (`tests/fixtures/pds_peers`)
//! and runs these.
use super::callback_test::MockVendor;
use super::runtime_records_test;
use crate::testing::ServedPds;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_net::sockets::Message;
use beet_net::sockets::Socket;
use bevy::tasks::futures_lite::StreamExt;

/// The directory of dids.
const PLC: &str = "http://localhost:2582";
/// Bluesky's PDS.
pub(super) const PEER: &str = "http://localhost:2583";
/// Every account's password there.
const PASSWORD: &str = "correct horse";
/// The code it last mailed to `/<did>`.
const MAIL: &str = "http://localhost:2584";
/// Bluesky's relay.
const RELAY: &str = "http://localhost:2470";

fn notes() -> Nsid { nsid!("com.example.note") }

fn note(key: &str, value: Value) -> Rkeyed<AtprotoValue> {
	Rkeyed::new(Rkey::parse(key).unwrap(), value.try_into().unwrap())
}

fn picture(key: &str, blob: &BlobRef) -> Rkeyed<AtprotoValue> {
	Rkeyed::new(
		Rkey::parse(key).unwrap(),
		AtprotoValue::from_wire(value!({
			"image": (Value::from_serde(blob).unwrap()),
		}))
		.unwrap(),
	)
}

pub(super) fn resolver() -> DidResolver {
	DidResolver {
		plc_directory: PLC.into(),
	}
}

/// A PDS of beet's by the name the peers know this machine by, made known to
/// the relay by its administrator, from whom alone it takes a host on its own
/// machine.
async fn served() -> ServedPds {
	let served = ServedPds::spawn_with(TestPlc::spawn().await, |service, _| {
		let url = service.url.take().unwrap().to_string();
		service.url = Url::parse(&url.replace("127.0.0.1", "localhost"))
			.unwrap()
			.xsome();
		service.plc_directory = Url::parse(PLC).unwrap().xsome();
	})
	.await;
	Request::post(format!("{RELAY}/admin/pds/requestCrawl"))
		.with_header_raw(
			"authorization",
			// `admin:admin`, the password it is started with
			"Basic YWRtaW46YWRtaW4=",
		)
		.with_json_body(&value!({
			"hostname": (served.url.replace("127.0.0.1", "localhost")),
		}))
		.unwrap()
		.send()
		.await
		.unwrap()
		.into_result()
		.await
		.unwrap();
	served
}

/// The person `did` signed in to `served` by a code of its operator's.
async fn sign_in(served: &ServedPds, did: &Did) -> XrpcPds {
	let code = served.verb(&format!("account/code/{did}")).await;
	PdsSession::sign_in(&served.url, did.as_str(), &code)
		.await
		.unwrap()
		.with_resolver(resolver())
}

/// An account begun at Bluesky's PDS.
pub(super) async fn peer_account(name: &str) -> XrpcPds {
	Request::post(format!("{PEER}/xrpc/com.atproto.server.createAccount"))
		.with_json_body(&value!({
			"handle": (format!("{name}.peer.test")),
			"email": (format!("{name}@peer.test")),
			"password": PASSWORD,
		}))
		.unwrap()
		.send()
		.await
		.unwrap()
		.into_result()
		.await
		.unwrap()
		.json::<PdsSession>()
		.await
		.unwrap()
		.open(PEER)
		.with_resolver(resolver())
}

/// The code Bluesky's PDS mails `did` to let them go.
async fn mailed(moving: &AccountMove, did: &Did) -> String {
	moving.request_code().await.unwrap();
	Request::get(format!("{MAIL}/{did}"))
		.send()
		.await
		.unwrap()
		.into_result()
		.await
		.unwrap()
		.text()
		.await
		.unwrap()
}

/// Agree as `account` at the page `consent` of Bluesky's PDS, as that page does
/// in a browser, answering where it sends them back to.
pub(super) async fn approve(consent: &str, account: &Pds) -> Url {
	let mut cookies = HashMap::<String, String>::default();
	let mut send = async |request: Request, site: &str, mode: &str| {
		let cookie = cookies
			.iter()
			.map(|(name, value)| format!("{name}={value}"))
			.collect::<Vec<_>>()
			.join("; ");
		let token = cookies.get("csrf-token").cloned().unwrap_or_default();
		let response = request
			.with_header_raw("cookie", &cookie)
			.with_header_raw("x-csrf-token", &token)
			.with_header_raw("sec-fetch-site", site)
			.with_header_raw("sec-fetch-mode", mode)
			.with_header_raw("sec-fetch-dest", match mode {
				"navigate" => "document",
				_ => "empty",
			})
			.with_header_raw("referer", consent)
			.with_redirects(Redirects::None)
			.send()
			.await
			.unwrap();
		for cookie in response
			.headers()
			.get_raw("set-cookie")
			.into_iter()
			.flatten()
		{
			let pair = cookie.split(';').next().unwrap_or_default();
			let (name, value) = pair.split_once('=').unwrap();
			cookies.insert(name.into(), value.into());
		}
		response
	};
	send(Request::get(consent), "none", "navigate")
		.await
		.status()
		.xpect_eq(StatusCode::OK);
	let mut call = async |verb: &str, body: Value| {
		let api = format!("{PEER}/@atproto/oauth-provider/~api/{verb}");
		let request = Request::post(api).with_json_body(&body).unwrap();
		send(request, "same-origin", "same-origin")
			.await
			.into_result()
			.await
			.unwrap()
			.json::<Value>()
			.await
			.unwrap()
	};
	call(
		"sign-in",
		value!({
			"locale": "en",
			"identifier": (account.did().as_str()),
			"password": PASSWORD,
			"remember": true,
		}),
	)
	.await;
	let landing =
		call("consent", value!({ "did": (account.did().as_str()) })).await;
	let landing = landing["url"].as_str().unwrap().to_string();
	let landed = send(Request::get(landing), "same-origin", "navigate").await;
	Url::parse(landed.headers().first_raw("location").unwrap()).unwrap()
}

/// The latest commit `url` has of `did`, once it has one.
async fn latest(url: &str, did: &Did) -> Option<(SmolStr, SmolStr)> {
	let answer =
		Request::get(format!("{url}/xrpc/com.atproto.sync.getLatestCommit"))
			.with_param("did", did.as_str())
			.send()
			.await
			.unwrap()
			.into_result()
			.await
			.ok()?
			.json::<Value>()
			.await
			.unwrap();
	let read = |name: &str| SmolStr::from(answer[name].as_str().unwrap());
	Some((read("cid"), read("rev")))
}

/// Wait until the relay has of `did` what its host does.
async fn relay_agrees(served: &ServedPds, did: &Did) {
	let held = latest(&served.url, did).await;
	held.is_some().xpect_true();
	for _ in 0..300 {
		if latest(RELAY, did).await == held {
			return;
		}
		time_ext::sleep_millis(100).await;
	}
	panic!(
		"the relay has {:?} of {did} and its host {held:?}",
		latest(RELAY, did).await
	);
}

/// A new account's record reaches a reader of Bluesky's relay, which checks
/// each commit's signature and that it follows the last; and with the host
/// stopped at each write it makes, the relay still ends with what the host
/// holds.
#[beet_core::test(timeout_ms = 300_000)]
#[ignore = "needs the servers `just test-pds-peers` starts"]
async fn a_relay_reads_it() {
	let served = served().await;
	let did = Did::parse(&served.verb("account/create/ada.pds.example").await)
		.unwrap();
	let pds = Pds::new(sign_in(&served, &did).await);
	let mut reader = Socket::connect(format!(
		"{}/xrpc/com.atproto.sync.subscribeRepos?cursor=0",
		RELAY.replace("http://", "ws://")
	))
	.await
	.unwrap();
	pds.put_record(&notes(), note("hello", value!({ "text": "a new voice" })))
		.await
		.unwrap();
	loop {
		if let Message::Binary(bytes) = reader.next().await.unwrap().unwrap() {
			let text = String::from_utf8_lossy(&bytes);
			if text.contains(did.as_str()) && text.contains("a new voice") {
				break;
			}
		}
	}
	relay_agrees(&served, &did).await;

	// its tables stop after ever more writes, and the next host over them
	// carries on
	let restart = async |writes: Option<usize>| {
		served
			.world
			.with(move |world: &mut World| {
				let (declared, service) = world
					.query::<(Entity, &PdsService)>()
					.single(world)
					.map(|(entity, service)| (entity, service.clone()))
					.unwrap();
				let mut tables = world.entity_mut(service.tables.unwrap());
				let store = tables.get::<SqliteStore>().unwrap().clone();
				tables.insert(match writes {
					Some(writes) => TableStore::new(
						FaultyTableStore::new(store).stop_after(writes),
					),
					None => TableStore::new(store),
				});
				world.entity_mut(declared).insert(service);
			})
			.await
	};
	for writes in 0.. {
		restart(Some(writes)).await;
		let landed = pds
			.put_record(
				&notes(),
				note(&format!("step-{writes}"), value!({ "step": writes })),
			)
			.await
			.is_ok();
		restart(None).await;
		pds.put_record(&notes(), note("after", value!({ "step": writes })))
			.await
			.unwrap();
		relay_agrees(&served, &did).await;
		if landed {
			// each write of a host's was one it stopped before
			(writes >= 2).xpect_true();
			break;
		}
	}
	// and it is told of an account that goes
	served
		.verb(&format!("account/standing/{did}?to=takendown&reason=test"))
		.await;
	served.verb("tend").await;
	for _ in 0..100 {
		let status = Request::get(format!(
			"{RELAY}/xrpc/com.atproto.sync.getRepoStatus"
		))
		.with_param("did", did.as_str())
		.send()
		.await
		.unwrap()
		.json::<Value>()
		.await
		.unwrap();
		if status["status"].as_str().ok() == Some("takendown") {
			return;
		}
		time_ext::sleep_millis(100).await;
	}
	panic!("the relay never heard {did} was taken down");
}

/// The suite every PDS of beet's passes is one Bluesky's passes too, so it
/// asks nothing but the protocol.
#[beet_core::test(timeout_ms = 120_000)]
#[ignore = "needs the servers `just test-pds-peers` starts"]
async fn blueskys_conforms() {
	pds_test::run(&Pds::new(peer_account("suite").await)).await;
}

/// An account with a public repo, two spaces and files moves from Bluesky's
/// PDS to beet's and back: its did and the id of everything it holds
/// unchanged, and each host writes it once it is there.
#[beet_core::test(timeout_ms = 120_000)]
#[ignore = "needs the servers `just test-pds-peers` starts"]
async fn moves_to_blueskys_and_back() {
	let served = served().await;
	let peer = peer_account("mover").await;
	let did = PdsProvider::did(&peer).clone();
	let pds = Pds::new(peer.clone());
	let write = async |pds: &Pds, text: &'static str| {
		let file = pds
			.upload_blob(text.as_bytes().to_vec(), MediaType::Text)
			.await
			.unwrap();
		pds.put_record(&notes(), picture("file", &file))
			.await
			.unwrap();
		pds.put_record(&notes(), note("text", value!({ "text": text })))
			.await
			.unwrap();
	};
	write(&pds, "for anyone").await;
	for (name, text) in [("todos", "for me"), ("diary", "for no one")] {
		let space = pds.package_space(name).unwrap();
		space.create_space().await.unwrap();
		write(&space, text).await;
	}

	// to beet's
	let moving = AccountMove::begin(&peer, &served.url, &MoveArrival {
		handle: "mover.pds.example".into(),
		..default()
	})
	.await
	.unwrap();
	let first = moving.carry().await.unwrap();
	first.records.xpect_eq(2);
	first.spaces.len().xpect_eq(2);
	first.files.len().xpect_eq(3);
	let code = mailed(&moving, &did).await;
	moving.switch(&code).await.unwrap();
	let there = moving.arriving().clone();
	resolver()
		.resolve(&did)
		.await
		.unwrap()
		.pds_endpoint()
		.unwrap()
		.contains("localhost:2583")
		.xpect_false();
	// the relay heard it open here and takes what is signed here
	served.verb("tend").await;
	Pds::new(there.clone())
		.put_record(&notes(), note("there", value!({ "n": 1 })))
		.await
		.unwrap();
	relay_agrees(&served, &did).await;

	// and home
	let home = AccountMove::over(there, peer.clone());
	let second = home.carry().await.unwrap();
	second.records.xpect_eq(3);
	second.spaces.xpect_eq(first.spaces);
	second.files.xpect_eq(first.files);
	let code = served
		.verb(&format!("account/code/{did}?for=identity"))
		.await;
	home.switch(&code).await.unwrap();
	pds.put_record(&notes(), note("home", value!({ "n": 2 })))
		.await
		.unwrap();
	pds.package_space("todos")
		.unwrap()
		.put_record(&notes(), note("home", value!({ "n": 2 })))
		.await
		.unwrap();
}

/// A runtime keeps the records of accounts whose PDS is Bluesky's as it does
/// those of beet's, each reaching it through their own.
#[beet_core::test(timeout_ms = 120_000)]
#[ignore = "needs the servers `just test-pds-peers` starts"]
async fn their_accounts_keep_records_with_a_runtime() {
	let (dir, store) = (TempDir::new_ws().unwrap(), BlobStore::temp());
	let runtime = crate::testing::ServedRuntime::spawn(
		runtime_records_test::document("notes"),
		&store,
		&dir,
		resolver(),
	)
	.await;
	runtime_records_test::suite(
		&runtime.url,
		&runtime.service,
		&Pds::new(peer_account("keeper").await),
		&Pds::new(peer_account("other-keeper").await),
	)
	.await;
}

/// Accounts of Bluesky's PDS let a runtime work for them while their devices
/// are off, agreeing on its own page.
#[beet_core::test(timeout_ms = 120_000)]
#[ignore = "needs the servers `just test-pds-peers` starts"]
async fn their_accounts_let_a_runtime_work() {
	let vendor = MockVendor::spawn(0);
	let dir = TempDir::new_ws().unwrap();
	let runtime = crate::testing::ServedRuntime::spawn(
		runtime_records_test::background_document(&vendor.url),
		&BlobStore::temp(),
		&dir,
		resolver(),
	)
	.await;
	runtime.listen().await;
	runtime_records_test::background_suite(
		&runtime.url,
		&runtime.service,
		PEER,
		&vendor,
		[
			&Pds::new(peer_account("sleeper").await),
			&Pds::new(peer_account("other-sleeper").await),
		],
	)
	.await;
}

/// An account of Bluesky's PDS that moves to one of beet's finds its records
/// with the runtime that kept them, and lets that one work for it from there.
#[beet_core::test(timeout_ms = 120_000)]
#[ignore = "needs the servers `just test-pds-peers` starts"]
async fn their_accounts_leave_with_their_runtime() {
	let served = served().await;
	let peer = peer_account("leaver").await;
	let did = PdsProvider::did(&peer).clone();
	let vendor = MockVendor::spawn(0);
	let dir = TempDir::new_ws().unwrap();
	let runtime = crate::testing::ServedRuntime::spawn(
		runtime_records_test::background_document(&vendor.url),
		&BlobStore::temp(),
		&dir,
		resolver(),
	)
	.await;
	let moving = AccountMove::begin(&peer, &served.url, &MoveArrival {
		handle: "leaver.pds.example".into(),
		..default()
	})
	.await
	.unwrap();
	let url = served.url.replace("127.0.0.1", "localhost");
	runtime_records_test::leaving_suite(
		&runtime.service,
		(PEER, &Pds::new(peer)),
		(&url, &Pds::new(moving.arriving().clone())),
		async || {
			moving.carry().await.unwrap();
			let code = mailed(&moving, &did).await;
			moving.switch(&code).await.unwrap();
		},
	)
	.await;
}

/// Accounts of Bluesky's PDS ask a runtime on terms to keep their records.
#[beet_core::test(timeout_ms = 120_000)]
#[ignore = "needs the servers `just test-pds-peers` starts"]
async fn their_accounts_ask_to_be_kept() {
	let dir = TempDir::new_ws().unwrap();
	let runtime = runtime_records_test::hosting(&dir, resolver()).await;
	runtime_records_test::hosting_suite(
		&runtime.service,
		&runtime.entry,
		&Pds::new(peer_account("asker").await),
		&Pds::new(peer_account("other-asker").await),
	)
	.await;
}

/// An account of Bluesky's PDS moves its records between runtimes, which it
/// says in a space of its own there and copies them to.
#[beet_core::test(timeout_ms = 120_000)]
#[ignore = "needs the servers `just test-pds-peers` starts"]
async fn their_accounts_move_records_between_runtimes() {
	let mut runtimes = Vec::new();
	for _ in 0..2 {
		let dir = TempDir::new_ws().unwrap();
		let runtime = crate::testing::ServedRuntime::spawn(
			runtime_records_test::document("notes"),
			&BlobStore::temp(),
			&dir,
			resolver(),
		)
		.await;
		runtimes.push((dir, runtime));
	}
	runtime_records_test::moving_suite(
		PEER,
		&Pds::new(peer_account("record-mover").await),
		&runtimes[0].1.service,
		&runtimes[1].1.service,
	)
	.await;
}

/// Two devices changing one record of an account's space at once at
/// Bluesky's PDS, which lets one's write replace the other's unread, both keep
/// every change.
#[beet_core::test(timeout_ms = 120_000)]
#[ignore = "needs the servers `just test-pds-peers` starts"]
async fn devices_racing_in_a_space_keep_every_change() {
	const ROUNDS: i64 = 12;
	let field = |name: &str, schema: ValueSchema| {
		NamedFieldSchema::new(name, schema).with_on_missing(OnMissing::Zero)
	};
	let mut decl = CollectionDecl::table(
		notes(),
		RecordKeyKind::Any,
		ValueSchema::Struct(StructSchema {
			fields: vec![
				field("visits", ValueSchema::I64(default())),
				field("laptop", ValueSchema::I64(default())),
				field("phone", ValueSchema::I64(default())),
			],
			..default()
		}),
	);
	decl.owner = Owner::User;
	decl.grants.fields.insert("visits".into(), FieldGrants {
		set: None,
		increment: Some(vec![Grantee::Nobody]),
		decrement: Some(vec![Grantee::Nobody]),
	});
	let space = Pds::new(peer_account("racer").await)
		.package_space("todos")
		.unwrap();
	space.create_space().await.unwrap();
	let upstream = FaultyTableStore::new(PdsTableStore::new(space.clone()));
	let key = Rkey::parse("home").unwrap();
	let read = async |store: &TableStore| match store
		.get(notes().as_str(), key.as_str())
		.await
		.unwrap()
	{
		Some(row) => {
			StoredRecord::from_row(key.clone(), row.into_row().into_json_form())
				.unwrap()
				.value
		}
		None => value!({ "visits": 0, "laptop": 0, "phone": 0 }),
	};
	let change = async |device: &TableStore, name: Option<&str>| {
		let mut value = read(device).await;
		let count = value["visits"].as_i64().unwrap();
		value.insert("visits", count + 1).unwrap();
		if let Some(name) = name {
			let count = value[name].as_i64().unwrap();
			value.insert(name, count + 1).unwrap();
		}
		let row = StoredRecord {
			key: key.clone(),
			value,
			author: None,
			labels: Vec::new(),
		}
		.into_row(&notes())
		.unwrap();
		device
			.put(notes().as_str(), row, Precondition::Any)
			.await
			.unwrap();
	};
	let sync = |device: &TableStore| {
		let sync =
			LayerSync::new(device.clone(), TableStore::new(upstream.clone()))
				.with_collection(decl.clone());
		async move { sync.sync(&[notes().as_str().into()]).await.unwrap() }
	};
	let device = || TableStore::new(InMemoryTableStore::new());
	let (laptop, phone) = (device(), device());
	let settle = async || {
		let mut quiet = 0;
		while quiet < 2 {
			quiet = 0;
			for device in [&laptop, &phone] {
				quiet += i32::from(sync(device).await.is_empty());
			}
		}
	};
	for round in 0..ROUNDS {
		// and a third of the time to the very same content
		let is_named = round % 3 != 2;
		change(&laptop, is_named.then_some("laptop")).await;
		change(&phone, is_named.then_some("phone")).await;
		match round % 2 {
			// however their requests fall
			0 => {
				async_ext::join_all([sync(&laptop), sync(&phone)]).await;
			}
			// one's write replacing the other's, every time
			_ => {
				let laptop = sync(&laptop);
				upstream.race(async move {
					laptop.await;
				});
				sync(&phone).await;
			}
		}
		// a race answered only after its record changed again may set a field
		// back, which nothing but `swapRecord` prevents, though never a count
		settle().await;
	}
	let every = value!({
		"visits": (2 * ROUNDS),
		"laptop": (ROUNDS * 2 / 3),
		"phone": (ROUNDS * 2 / 3)
	});
	for store in [&laptop, &phone, &TableStore::new(upstream.clone())] {
		read(store).await.xpect_eq(every.clone());
	}
	// a mark is removed once, a second device answering it refused whole, and
	// a record another removed is not written back unread
	let gone = Rkey::parse("gone").unwrap();
	let replaced = Nsid::parse("org.beet.core.replaced").unwrap();
	for write in [
		RecordWrite::Delete {
			collection: replaced.clone(),
			rkey: gone.clone(),
		},
		RecordWrite::Update {
			collection: replaced.clone(),
			record: Rkeyed::new(
				gone,
				AtprotoValue::try_from(value!({ "place": "gone" }))
					.unwrap()
					.into_record(&replaced)
					.unwrap(),
			),
		},
	] {
		space.apply_writes(vec![write]).await.unwrap_err();
	}
	// it was raced: a version was replaced unread, and marked
	space
		.list_repo_ops(None)
		.await
		.unwrap()
		.ops
		.iter()
		.any(|op| op.collection.as_str() == "org.beet.core.replaced")
		.xpect_true();
}
