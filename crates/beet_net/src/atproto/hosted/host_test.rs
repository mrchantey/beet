//! What a [`PdsHost`] does when its machine stops, is lost or is left, and
//! who it lets see what.
use super::pds_host::*;
use crate::prelude::*;
use beet_core::prelude::*;
use bytes::Bytes;

const PNG: &[u8] = b"\x89PNG\r\n\x1a\nprivate";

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

/// What a host is but its tables: the same on whichever machine runs it.
struct Hosting {
	plc: TestPlc,
	files: BlobStore,
	secret: HostSecret,
	signer: PlcSigner,
}

impl Hosting {
	async fn new() -> Self {
		Self {
			plc: TestPlc::spawn().await,
			files: BlobStore::temp(),
			secret: HostSecret::generate().unwrap(),
			signer: PlcSigner::new(Es256Key::generate().unwrap()),
		}
	}

	/// A machine running it over `rows`.
	fn machine(&self, rows: TableStore) -> PdsHost {
		let mut options = PdsHostOptions::new(
			"http://127.0.0.1:1",
			rows,
			self.files.clone(),
			self.secret.clone(),
			self.signer.clone(),
		);
		options.handle_domains = vec![TestPds::DOMAIN.into()];
		options.resolver = self.plc.resolver();
		PdsHost::new(options).unwrap()
	}
}

/// Write one record as a call to `host` does, and settle.
async fn write(host: &PdsHost, did: &Did, key: &str) -> Result {
	host.expects(did).await?;
	Pds::new(host.account(did).await?)
		.put_record(&notes(), note(key, value!({ "text": key })))
		.await?;
	host.settle_owed().await
}

/// A reader of the network's copy of a host, checking each event follows the
/// one before it as a relay does.
#[derive(Default)]
struct Follower {
	seq: u64,
	heads: HashMap<Did, (Cid, Tid)>,
	statuses: HashMap<Did, AccountStatus>,
	events: Vec<HostedEvent>,
}

impl Follower {
	/// Read everything `log` tells after what was read before.
	async fn read(&mut self, log: &EventLog) {
		loop {
			let events = log.after(self.seq).await.unwrap();
			if events.is_empty() {
				return;
			}
			for event in events {
				event.seq.xpect_eq(self.seq + 1);
				self.seq = event.seq;
				self.hear(&event.event);
				self.events.push(event);
			}
		}
	}

	fn hear(&mut self, event: &RepoEvent) {
		let did = event.did().unwrap();
		let body = event.body.clone().decode();
		let rev = || Tid::parse(body["rev"].as_str().unwrap()).unwrap();
		let commit = |cid: &Cid| {
			let (_, blocks) =
				RepoCar::read_blocks(body["blocks"].as_bytes().unwrap())
					.unwrap();
			RepoCommit::parse(&blocks[cid]).unwrap()
		};
		match event.kind.as_str() {
			RepoEvent::COMMIT => {
				let (data, last) = self.heads[&did].clone();
				body["since"]
					.as_str()
					.unwrap()
					.xpect_eq(last.to_string().as_str());
				body["prevData"]["$link"]
					.as_str()
					.unwrap()
					.xpect_eq(data.as_str());
				let cid = Cid::parse(body["commit"]["$link"].as_str().unwrap())
					.unwrap();
				self.heads.insert(did, (commit(&cid).data, rev()));
			}
			RepoEvent::SYNC => {
				let (cid, _) =
					RepoCar::read_blocks(body["blocks"].as_bytes().unwrap())
						.unwrap();
				self.heads.insert(did, (commit(&cid).data, rev()));
			}
			RepoEvent::ACCOUNT => {
				self.statuses.insert(
					did,
					AccountStatus::of(
						body["active"].as_bool().unwrap(),
						body["status"].as_str().ok(),
					)
					.unwrap(),
				);
			}
			_ => {}
		}
	}

	/// Whether what was heard of `did` is what `host` holds.
	async fn agrees(&self, host: &PdsHost, did: &Did) {
		let account = host.account(did).await.unwrap();
		let status = account.account().await.unwrap().unwrap().status;
		self.statuses[did].xpect_eq(status);
		let commit = account.commit().await.unwrap().unwrap();
		self.heads[did].clone().xpect_eq((commit.data, commit.rev));
	}
}

/// A host stopped at each write it makes, from the first of an account's
/// beginning to its closing: the next to run on its tables finishes what it
/// left, and the network hears of every write once and in order.
#[beet_core::test(timeout_ms = 120_000)]
async fn stopped_at_each_write() {
	let hosting = Hosting::new().await;
	let mut steps = 0;
	loop {
		let shared = InMemoryTableStore::new();
		let faulty = FaultyTableStore::new(shared.clone()).stop_after(steps);
		let host = hosting.machine(TableStore::new(faulty.clone()));
		let handle = format!("ada{steps}.{}", TestPds::DOMAIN);
		let mut written = Vec::new();
		let ran = async {
			let did = host.create_account(&handle, Vec::new()).await?;
			host.settle_owed().await?;
			for key in ["a", "b"] {
				write(&host, &did, key).await?;
				written.push(key);
			}
			host.set_handle(&did, &format!("lin{steps}.{}", TestPds::DOMAIN))
				.await?;
			host.settle_owed().await?;
			host.close(&did, AccountStatus::Deactivated).await?;
			host.activate(&did).await?;
			host.settle_owed().await
		}
		.await;
		// what a relay heard before the machine stopped
		let mut relay = Follower::default();
		let next = hosting.machine(TableStore::new(shared));
		relay.read(next.log()).await;
		let later = Timestamp::now() + Duration::from_mins(2);
		next.tend_by(later).await.unwrap();
		relay.read(next.log()).await;
		for listing in next
			.rows()
			.table::<HostedListing>()
			.get_all()
			.await
			.unwrap()
		{
			let did = &listing.did;
			relay.agrees(&next, did).await;
			next.check_did(did).await.unwrap();
			let records = Pds::new(next.account(did).await.unwrap())
				.list_records(&notes())
				.await
				.unwrap();
			written
				.iter()
				.all(|key| {
					records
						.iter()
						.any(|record| record.uri.rkey().as_str() == *key)
				})
				.xpect_true();
			// and it goes on, a closed account telling no one what is written
			next.activate(did).await.unwrap();
			write(&next, did, "later").await.unwrap();
			relay.read(next.log()).await;
			relay.agrees(&next, did).await;
		}
		if ran.is_ok() {
			break;
		}
		steps += 1;
	}
	// every step was tried
	(steps > 20).xpect_true();
}

/// A host's machine is lost and another has only its bucket: it holds every
/// account and everything the network was told, carries on numbering from
/// there, and the first machine woken can add nothing.
#[cfg(feature = "sqlite")]
#[beet_core::test(timeout_ms = 60_000)]
async fn outlives_its_machine() {
	let hosting = Hosting::new().await;
	let bucket = BlobStore::temp();
	let machine = |name: &str| {
		hosting.machine(
			TableRollup::new(
				TableStore::new(SqliteStore::memory(name)),
				bucket.clone(),
			)
			.unwrap()
			.store(),
		)
	};
	let first = machine("host-first");
	let mut dids = Vec::new();
	for name in ["ada", "bob"] {
		let did = first
			.create_account(&format!("{name}.{}", TestPds::DOMAIN), Vec::new())
			.await
			.unwrap();
		first.settle_owed().await.unwrap();
		write(&first, &did, "one").await.unwrap();
		dids.push(did);
	}
	let mut relay = Follower::default();
	relay.read(first.log()).await;

	let second = machine("host-second");
	let mut told = Follower::default();
	told.read(second.log()).await;
	told.events.xpect_eq(relay.events.clone());
	for did in &dids {
		write(&second, did, "two").await.unwrap();
		relay.read(second.log()).await;
		relay.agrees(&second, did).await;
		// its keys opened, so its did still names it
		second.check_did(did).await.unwrap();
	}
	// the first machine wakes: what it writes is told to no one
	let before = second.log().latest().await.unwrap();
	write(&first, &dids[0], "stale").await.unwrap_err();
	Follower::default().read(second.log()).await;
	second.log().latest().await.unwrap().xpect_eq(before);
	relay.agrees(&second, &dids[0]).await;
}

/// The address of the host a test signs in to, and its operator's codes.
struct Person<'a> {
	host: &'a TestPds,
	did: Did,
}

impl Person<'_> {
	async fn sign_in(&self) -> XrpcPds {
		let code = self
			.host
			.host
			.create_code(&self.did, CodePurpose::SignIn)
			.await
			.unwrap();
		PdsSession::sign_in(&self.host.url, self.did.as_str(), &code)
			.await
			.unwrap()
			.with_resolver(self.host.resolver())
	}

	/// The code its operator gives them to change their did.
	async fn code(&self) -> String {
		self.host
			.host
			.create_code(&self.did, CodePurpose::Identity)
			.await
			.unwrap()
	}
}

/// Two hosts of one directory, each with an account of its own.
async fn two_hosts() -> (TestPds, TestPds) {
	let plc = TestPlc::spawn().await;
	let passwords = || {
		PasswordVerifier::new(PasswordKeys::generate().unwrap()).with_cost(
			PasswordCost {
				memory: 64,
				passes: 1,
			},
		)
	};
	let first = TestPds::spawn_with(
		Did::parse("did:plc:mockmockmockmockmockmock").unwrap(),
		plc.clone(),
		|options| options.keep_passwords(passwords()),
	)
	.await;
	let second = TestPds::spawn_with(
		Did::parse("did:plc:othrothrothrothrothrothr").unwrap(),
		plc,
		|options| {
			options.keep_passwords(passwords());
			options.handle_domains = vec!["other.example".into()];
		},
	)
	.await;
	(first, second)
}

/// An account with a public repo, two spaces and files goes to another host
/// and comes back, its did and the id of everything in it unchanged.
#[beet_core::test(timeout_ms = 60_000)]
async fn moves_there_and_back() {
	let (first, second) = two_hosts().await;
	let own = PlcSigner::new(Es256Key::generate().unwrap()).did_key();
	let did = first
		.host
		.create_account("ada.pds.example", vec![own.clone()])
		.await
		.unwrap();
	let at_first = Person {
		host: &first,
		did: did.clone(),
	};
	let session = at_first.sign_in().await;
	let pds = Pds::new(session.clone());
	let public = pds
		.upload_blob(Bytes::from_static(b"public"), MediaType::Text)
		.await
		.unwrap();
	pds.put_record(&notes(), picture("img", &public))
		.await
		.unwrap();
	for name in ["todos", "diary"] {
		let space = pds.package_space(name).unwrap();
		space.create_space().await.unwrap();
		let file = space
			.upload_blob(
				Bytes::from(format!("a file of {name}")),
				MediaType::Text,
			)
			.await
			.unwrap();
		space
			.put_record(&notes(), picture("img", &file))
			.await
			.unwrap();
	}
	session
		.call("app.bsky.actor.putPreferences", true, |url| {
			Request::post(url).with_json_body(&value!({
				"preferences": [{ "$type": "com.example.pref", "n": 1 }]
			}))
		})
		.await
		.unwrap();

	let moving = AccountMove::begin(&session, &second.url, &MoveArrival {
		handle: "ada.other.example".into(),
		..default()
	})
	.await
	.unwrap();
	let carried = moving.carry().await.unwrap();
	carried.records.xpect_eq(1);
	carried.spaces.len().xpect_eq(2);
	carried.files.len().xpect_eq(3);
	// written while it moves: the did is not changed before it is brought
	pds.put_record(&notes(), note("late", value!({ "n": 1 })))
		.await
		.unwrap();
	let code = at_first.code().await;
	moving.switch(&code).await.unwrap_err();
	// and the old host is open again
	pds.put_record(&notes(), note("later", value!({ "n": 1 })))
		.await
		.unwrap();
	first
		.host
		.document(&did, true)
		.await
		.unwrap()
		.pds_endpoint()
		.unwrap()
		.xpect_eq(first.url.clone());
	let carried = moving.carry().await.unwrap();
	// a directory that answers nothing leaves it closed, and said to be
	first.plc.set_down(true);
	moving.switch(&code).await.unwrap_err();
	first.plc.set_down(false);
	moving.switch(&code).await.unwrap();
	// done again, as by one interrupted, it needs no code
	moving.switch("spent").await.unwrap();
	// nothing more is taken where it was, to be left behind
	pds.put_record(&notes(), note("lost", value!({ "n": 1 })))
		.await
		.unwrap_err();

	// anyone finds it at its new host and nowhere else
	let document = second.host.document(&did, true).await.unwrap();
	document
		.pds_endpoint()
		.unwrap()
		.xpect_eq(second.url.clone());
	document.handle().unwrap().xpect_eq("ada.other.example");
	// and a key of their own still speaks for them, first
	let keys = |host: &TestPds| {
		vec![own.clone(), host.host.options().signer.did_key()]
	};
	first.plc.latest(&did).rotation_keys.xpect_eq(keys(&second));
	let anyone =
		|url: &str| Pds::new(XrpcPds::new(did.clone()).with_endpoint(url));
	anyone(&second.url)
		.get_blob(&public.cid)
		.await
		.unwrap()
		.unwrap()
		.xpect_eq(Bytes::from_static(b"public"));
	XrpcError::is(
		&anyone(&first.url).get_blob(&public.cid).await.unwrap_err(),
		"RepoDeactivated",
	)
	.xpect_true();
	let mut relay = Follower::default();
	second.deliver().await.unwrap();
	relay.read(second.host.log()).await;
	relay.agrees(&second.host, &did).await;

	// a space ended there is not found again on its return
	let there = moving.arriving().clone();
	let pds = Pds::new(there.clone());
	pds.put_record(&notes(), note("there", value!({ "n": 2 })))
		.await
		.unwrap();
	pds.package_space("diary")
		.unwrap()
		.delete_space()
		.await
		.unwrap();
	// the host it left still holds it closed, and takes it back by its
	// password there, telling anyone without that only that it has it
	let password = "seven quiet lanterns";
	first.host.set_password(&did, password, None).await.unwrap();
	let arrival = |password: &str| MoveArrival {
		handle: "ada.pds.example".into(),
		password: Some(password.into()),
		..default()
	};
	let refused =
		AccountMove::begin(&there, &first.url, &arrival("not the one")).await;
	XrpcError::is(&refused.err().unwrap(), "AlreadyExists").xpect_true();
	let back = AccountMove::begin(&there, &first.url, &arrival(password))
		.await
		.unwrap();
	let returned = back.carry().await.unwrap();
	returned.records.xpect_eq(4);
	returned.spaces.len().xpect_eq(1);
	carried.spaces.contains(&returned.spaces[0]).xpect_true();
	let code = Person {
		host: &second,
		did: did.clone(),
	}
	.code()
	.await;
	back.switch(&code).await.unwrap();
	first.host.check_did(&did).await.unwrap();
	first.plc.latest(&did).rotation_keys.xpect_eq(keys(&first));
	back.arriving()
		.call("app.bsky.actor.getPreferences", true, |url| {
			Request::get(url).xok()
		})
		.await
		.unwrap()
		.json::<Value>()
		.await
		.unwrap()["preferences"][0]["n"]
		.clone()
		.xpect_eq(Value::from(1));
	let mut relay = Follower::default();
	first.deliver().await.unwrap();
	relay.read(first.host.log()).await;
	relay.agrees(&first.host, &did).await;
}

/// Its host destroyed, an account is made again at another from the person's
/// own key and their own copies alone.
#[beet_core::test(timeout_ms = 60_000)]
async fn rebuilt_from_a_persons_own() {
	let (first, second) = two_hosts().await;
	let own = OwnKey::generate().unwrap();
	let did = first
		.host
		.create_account("ada.pds.example", vec![
			own.did_key().to_string().into(),
		])
		.await
		.unwrap();
	let session = Person {
		host: &first,
		did: did.clone(),
	}
	.sign_in()
	.await;
	let pds = Pds::new(session.clone());
	pds.put_record(&notes(), note("a", value!({ "n": 1 })))
		.await
		.unwrap();
	let space = pds.package_space("todos").unwrap();
	space.create_space().await.unwrap();
	let file = space
		.upload_blob(Bytes::from_static(PNG), MediaType::Png)
		.await
		.unwrap();
	space
		.put_record(&notes(), picture("img", &file))
		.await
		.unwrap();
	let store = BlobStore::temp();
	let copy = AccountCopy::new(store.clone());
	copy.held().await.unwrap().xpect_none();
	copy.take(&session).await.unwrap();
	// taken again it adds what is new
	space
		.put_record(&notes(), note("b", value!({})))
		.await
		.unwrap();
	let held = copy.take(&session).await.unwrap();
	held.records.xpect_eq(1);
	held.private_records().xpect_eq(2);
	held.describe()
		.xpect_contains("public records  1\n")
		.xpect_contains("1 space, 2 records in them")
		.xpect_contains("0 public, 1 private");
	// what only the copy before it named is gone
	let paths = store.list().await.unwrap();
	paths
		.iter()
		.filter(|path| path.starts_with("archives/"))
		.count()
		.xpect_eq(3);
	let commit = space.latest_commit().await.unwrap().unwrap();
	drop((first, session, pds, space));

	let resolver = &second.host.options().resolver;
	let arrival = MoveArrival {
		handle: "ada.other.example".into(),
		..default()
	};
	// a stranger with the copy is not them
	copy.restore(
		resolver,
		&OwnKey::generate().unwrap(),
		&second.url,
		&arrival,
	)
	.await
	.unwrap_err();
	// nor is their did touched for a host that is not there, or that will not
	// have them, or by a copy that lost something
	let before = second.plc.latest(&did);
	copy.restore(resolver, &own, "http://localhost:1", &arrival)
		.await
		.unwrap_err();
	// one stopped as it spoke for them says again what it did, whatever
	// comes of the next
	let mut spoken = before.clone();
	spoken.verification_methods.insert(
		PlcOperation::SIGNING.into(),
		OwnKey::generate().unwrap().did_key().to_string().into(),
	);
	let spoken = spoken
		.after(&before)
		.unwrap()
		.sign(&own.signer())
		.await
		.unwrap();
	let directory = second.host.directory();
	directory.submit(&did, &spoken).await.unwrap();
	let speaking = FwdPath::new("restoring.json").unwrap();
	let stopped = value!({
		"before": (Value::from_serde(&before).unwrap()),
		"spoken": (Value::from_serde(&spoken).unwrap()),
	});
	store
		.insert(&speaking, json_ext::to_vec(&stopped).unwrap())
		.await
		.unwrap();
	copy.restore(resolver, &own, "http://localhost:1", &arrival)
		.await
		.unwrap_err();
	let before = {
		let said = second.plc.latest(&did);
		said.verification_methods
			.xref()
			.xpect_eq(before.verification_methods);
		said
	};
	let path = FwdPath::new(format!("files/{}", file.cid)).unwrap();
	let kept = store.get(&path).await.unwrap();
	store.remove(&path).await.unwrap();
	copy.restore(resolver, &own, &second.url, &arrival)
		.await
		.unwrap_err();
	second.plc.latest(&did).xpect_eq(before.clone());
	store
		.insert(&path, Bytes::from_static(b"other"))
		.await
		.unwrap();
	let password = "seven quiet lanterns";
	let arrival = MoveArrival {
		password: Some(password.into()),
		..arrival
	};
	copy.restore(resolver, &own, &second.url, &arrival)
		.await
		.unwrap_err();
	// stopped once the host had them, the did says again what it did
	AccountMove::is_known(&did, &second.url)
		.await
		.unwrap()
		.xpect_true();
	let after = second.plc.latest(&did);
	after.prev.xref().xpect_not_eq(before.prev.clone());
	after.services.xpect_eq(before.services);
	after
		.verification_methods
		.xpect_eq(before.verification_methods);
	store.insert(&path, kept).await.unwrap();
	let session = copy
		.restore(resolver, &own, &second.url, &arrival)
		.await
		.unwrap()
		.account;
	let named = second.plc.latest(&did);
	named.is_at(&second.url).xpect_true();
	// done again it changes nothing
	copy.restore(resolver, &own, &second.url, &arrival)
		.await
		.unwrap_err()
		.to_string()
		.xpect_contains("already");
	second.plc.latest(&did).xpect_eq(named);
	second
		.host
		.own_keys(&did)
		.await
		.unwrap()
		.xpect_eq(vec![SmolStr::from(own.did_key().to_string())]);
	let pds = Pds::new(session);
	pds.list_records(&notes()).await.unwrap().len().xpect_eq(1);
	let space = pds.package_space("todos").unwrap();
	space
		.latest_commit()
		.await
		.unwrap()
		.unwrap()
		.xpect_eq(commit);
	space
		.get_blob(&file.cid)
		.await
		.unwrap()
		.unwrap()
		.xpect_eq(Bytes::from_static(PNG));
	space
		.put_record(&notes(), note("after", value!({})))
		.await
		.unwrap();
}

/// A file its host has lost stops neither a copy of an account nor its move,
/// and each says which it was.
#[beet_core::test(timeout_ms = 60_000)]
async fn goes_on_without_a_lost_file() {
	let (first, second) = two_hosts().await;
	let did = first
		.host
		.create_account("ada.pds.example", Vec::new())
		.await
		.unwrap();
	let person = Person {
		host: &first,
		did: did.clone(),
	};
	let session = person.sign_in().await;
	let pds = Pds::new(session.clone());
	let space = pds.package_space("todos").unwrap();
	space.create_space().await.unwrap();
	let mut lost = Vec::new();
	for repo in [&pds, &space] {
		for name in ["kept", "lost"] {
			let words = format!("{name} of {}", repo.describe());
			let file = repo
				.upload_blob(Bytes::from(words.clone()), MediaType::Text)
				.await
				.unwrap();
			repo.put_record(&notes(), picture(name, &file))
				.await
				.unwrap();
			if name == "lost" {
				lost.push((repo, file, words));
			}
		}
	}
	let files = &first.host.options().files;
	for path in files.list().await.unwrap() {
		let bytes = files.get(&path).await.unwrap();
		if lost.iter().any(|(.., words)| bytes == words.as_bytes()) {
			files.remove(&path).await.unwrap();
		}
	}
	// asked for over the network it is not there, so a copy sends it again
	for (repo, file, _) in &lost {
		repo.has_blob(file).await.unwrap().xpect_false();
		repo.get_blob(&file.cid).await.unwrap().xpect_none();
	}
	let mut missing = lost
		.iter()
		.map(|(_, file, _)| file.cid.clone())
		.collect::<Vec<_>>();
	missing.sort();
	let sorted = |mut cids: Vec<Cid>| {
		cids.sort();
		cids
	};

	let held = AccountCopy::new(BlobStore::temp())
		.take(&session)
		.await
		.unwrap();
	held.files.len().xpect_eq(2);
	held.describe()
		.xpect_contains("lost            2 files")
		.xpect_contains(missing[0].as_str())
		.xpect_contains(missing[1].as_str());
	sorted(held.missing).xpect_eq(missing.clone());

	let moving = AccountMove::begin(&session, &second.url, &MoveArrival {
		handle: "ada.other.example".into(),
		..default()
	})
	.await
	.unwrap();
	sorted(moving.carry().await.unwrap().missing).xpect_eq(missing);
	// one sent again is carried by the next try
	let (repo, file, words) = lost.remove(0);
	repo.upload_blob(Bytes::from(words), MediaType::Text)
		.await
		.unwrap();
	repo.has_blob(&file).await.unwrap().xpect_true();
	moving
		.carry()
		.await
		.unwrap()
		.missing
		.xpect_eq(vec![lost[0].1.cid.clone()]);
	moving.switch(&person.code().await).await.unwrap();
	second.plc.latest(&did).is_at(&second.url).xpect_true();
}

/// A store out of reach is its host's failure, and no file is said to be
/// lost for it.
#[beet_core::test]
async fn a_store_out_of_reach_loses_no_file() {
	let plc = TestPlc::spawn().await;
	let dir = TempDir::new_ws().unwrap();
	let files = dir.path().join("files");
	let host = TestPds::spawn_with(
		Did::parse("did:plc:mockmockmockmockmockmock").unwrap(),
		plc,
		|options| options.files = BlobStore::new(FsStore::new(files.clone())),
	)
	.await;
	let did = host
		.host
		.create_account("ada.pds.example", Vec::new())
		.await
		.unwrap();
	let session = Person { host: &host, did }.sign_in().await;
	let pds = Pds::new(session.clone());
	let file = pds
		.upload_blob(Bytes::from_static(PNG), MediaType::Png)
		.await
		.unwrap();
	pds.put_record(&notes(), picture("img", &file))
		.await
		.unwrap();
	pds.has_blob(&file).await.unwrap().xpect_true();

	// a disk not mounted leaves the folder it would be at
	fs_ext::remove(&files).unwrap();
	fs_ext::create_dir_all(&files).unwrap();
	for err in [
		pds.has_blob(&file).await.unwrap_err(),
		AccountCopy::new(BlobStore::temp())
			.take(&session)
			.await
			.unwrap_err(),
	] {
		XrpcError::is(&err, "InternalServerError").xpect_true();
	}
}

/// Carried on at a host left since the copy was taken, an account keeps what
/// it has there, which the copy does not hold.
#[beet_core::test(timeout_ms = 60_000)]
async fn restores_to_a_later_host() {
	let (first, second) = two_hosts().await;
	let own = OwnKey::generate().unwrap();
	let did = first
		.host
		.create_account("ada.pds.example", vec![
			own.did_key().to_string().into(),
		])
		.await
		.unwrap();
	let password = "seven quiet lanterns";
	first.host.set_password(&did, password, None).await.unwrap();
	let person = Person {
		host: &first,
		did: did.clone(),
	};
	let session = person.sign_in().await;
	let pds = Pds::new(session.clone());
	pds.put_record(&notes(), note("a", value!({})))
		.await
		.unwrap();
	let copy = AccountCopy::new(BlobStore::temp());
	copy.take(&session).await.unwrap();
	// written since: a record, then a space alone
	let space = pds.package_space("todos").unwrap();
	space.create_space().await.unwrap();
	space
		.put_record(&notes(), note("b", value!({})))
		.await
		.unwrap();
	let arrival = |handle: &str| MoveArrival {
		handle: handle.into(),
		password: Some(password.into()),
		..default()
	};
	let moving = AccountMove::begin(
		&session,
		&second.url,
		&arrival("ada.other.example"),
	)
	.await
	.unwrap();
	moving.carry().await.unwrap();
	moving.switch(&person.code().await).await.unwrap();
	let moved = second.plc.latest(&did);
	let restored = copy
		.restore(
			&first.host.options().resolver,
			&own,
			&first.url,
			&arrival("ada.pds.example"),
		)
		.await
		.unwrap();
	restored.is_later.xpect_true();
	let named = first.plc.latest(&did);
	named.is_at(&first.url).xpect_true();
	named.xpect_not_eq(moved);
	let written = async |account: XrpcPds| {
		Pds::new(account)
			.package_space("todos")
			.unwrap()
			.list_records(&notes())
			.await
			.unwrap()
			.len()
	};
	written(restored.account).await.xpect_eq(1);
	// the other, out of reach until now, still has it open
	let restored = copy
		.restore(
			&first.host.options().resolver,
			&own,
			&second.url,
			&arrival("ada.other.example"),
		)
		.await
		.unwrap();
	restored.is_later.xpect_true();
	first.plc.latest(&did).is_at(&second.url).xpect_true();
	written(restored.account).await.xpect_eq(1);
}

/// With a key of their own first in the list, a person takes back what their
/// host's key did to their did, for three days.
#[beet_core::test(timeout_ms = 60_000)]
async fn undoes_what_a_host_did() {
	let plc = TestPlc::spawn().await;
	let pds = TestPds::spawn_with(
		Did::parse(EmulatorPds::TEST_DID).unwrap(),
		plc.clone(),
		|_| {},
	)
	.await;
	let host = &pds.host;
	let did = host
		.create_account("ada.pds.example", Vec::new())
		.await
		.unwrap();
	let directory = host.directory();
	let own = OwnKey::generate().unwrap();
	let taken = async || {
		host.change_did(&did, |operation| {
			operation.also_known_as = vec!["at://eve.example".into()];
			operation.rotation_keys =
				vec![host.options().signer.did_key().to_string().into()];
		})
		.await
		.unwrap()
	};
	// before the did names it, it undoes nothing
	taken().await;
	own.undo(&directory, &did, None).await.unwrap_err();
	host.change_did(&did, |operation| {
		operation.also_known_as = vec!["at://ada.pds.example".into()];
	})
	.await
	.unwrap();
	// added as at any host, by the calls every one of them answers
	let sign_in = host.create_code(&did, CodePurpose::SignIn).await.unwrap();
	let person = PdsSession::sign_in(&pds.url, did.as_str(), &sign_in)
		.await
		.unwrap()
		.with_resolver(pds.resolver());
	let code = host.create_code(&did, CodePurpose::Identity).await.unwrap();
	own.add_to(&person, &code).await.unwrap();
	let named = plc.latest(&did);
	named.rotation_keys[0]
		.as_str()
		.xpect_eq(own.did_key().to_string());
	host.change_did(&did, |operation| {
		operation.also_known_as = vec!["at://ada.example".into()];
	})
	.await
	.unwrap();
	taken().await;
	// each of the host's changes since, the last first, then all at once
	own.undo(&directory, &did, None).await.unwrap();
	plc.latest(&did)
		.also_known_as
		.xpect_eq(vec![SmolStr::from("at://ada.example")]);
	taken().await;
	let key_named = named.cid().unwrap();
	own.undo(&directory, &did, Some(&key_named)).await.unwrap();
	plc.latest(&did).rotation_keys.xpect_eq(named.rotation_keys);
	// even the end of it
	plc.end(&did, &host.options().signer).await;
	directory.latest(&did).await.unwrap_err();
	own.undo(&directory, &did, None).await.unwrap();
	plc.latest(&did);
	taken().await;
	plc.age(&did, OwnKey::UNDO);
	own.undo(&directory, &did, None)
		.await
		.unwrap_err()
		.to_string()
		.xpect_contains("three days");
}

/// A file of a space is refused to a stranger, and to another account, by
/// every call that answers a file, a repo or what is in one.
#[beet_core::test(timeout_ms = 60_000)]
async fn a_private_file_is_refused_everywhere() {
	let (host, _) = two_hosts().await;
	let stranger = Did::parse("did:plc:strngrstrngrstrngrstrngr").unwrap();
	host.add_account(&stranger).await;
	let own = Person {
		host: &host,
		did: host.did.clone(),
	}
	.sign_in()
	.await;
	let other = Person {
		host: &host,
		did: stranger,
	}
	.sign_in()
	.await;
	let pds = Pds::new(own.clone());
	pds.put_record(&notes(), note("a", value!({})))
		.await
		.unwrap();
	let space = pds.package_space("todos").unwrap();
	space.create_space().await.unwrap();
	let file = space
		.upload_blob(Bytes::from_static(PNG), MediaType::Png)
		.await
		.unwrap();
	let written = space
		.put_record(&notes(), picture("img", &file))
		.await
		.unwrap();
	let (did, cid) = (host.did.to_string(), file.cid.to_string());
	let address = space.scope().space_ref().unwrap().to_string();
	let record = written.cid.to_string();
	let calls = [
		("com.atproto.sync.getBlob", vec![
			("did", &did),
			("cid", &cid),
		]),
		("com.atproto.sync.listBlobs", vec![("did", &did)]),
		("com.atproto.sync.getRepo", vec![("did", &did)]),
		("com.atproto.sync.getBlocks", vec![
			("did", &did),
			("cids", &cid),
		]),
		("com.atproto.sync.getBlocks", vec![
			("did", &did),
			("cids", &record),
		]),
		("com.atproto.repo.describeRepo", vec![("repo", &did)]),
		("com.atproto.space.getBlob", vec![
			("space", &address),
			("repo", &did),
			("cid", &cid),
		]),
		("com.atproto.space.listBlobs", vec![
			("space", &address),
			("repo", &did),
		]),
		("com.atproto.space.getRepo", vec![
			("space", &address),
			("repo", &did),
		]),
		("com.atproto.space.listRecords", vec![
			("space", &address),
			("repo", &did),
		]),
		("com.atproto.space.listRepoOps", vec![
			("space", &address),
			("repo", &did),
		]),
		("com.atproto.space.listWriters", vec![("space", &address)]),
		("com.atproto.space.getSpace", vec![("space", &address)]),
	];
	let tells = |bytes: &[u8]| {
		let text = String::from_utf8_lossy(bytes);
		text.contains("private")
			|| text.contains(&cid)
			|| text.contains(&record)
			|| text.contains("todos")
	};
	for (method, params) in &calls {
		for (caller, authorized) in [(&own, false), (&other, true)] {
			let answer = caller
				.call(method, authorized, |url| {
					params
						.iter()
						.fold(Request::get(url), |request, (key, value)| {
							request.with_param(*key, value.as_str())
						})
						.xok()
				})
				.await;
			match answer {
				Ok(answer) => {
					// a space's calls answer no one here at all
					method.starts_with("com.atproto.space.").xpect_false();
					tells(&answer.bytes().await.unwrap()).xpect_false();
				}
				Err(err) => {
					err.is::<XrpcError>().xpect_true();
				}
			}
		}
	}
	// nor is any of it told the network
	host.deliver().await.unwrap();
	host.host
		.log()
		.after(0)
		.await
		.unwrap()
		.iter()
		.any(|event| tells(&event.frame().unwrap()))
		.xpect_false();
	// the owner reads it, and anyone does once a public record names it
	space.get_blob(&file.cid).await.unwrap().xpect_some();
	pds.get_blob(&file.cid).await.unwrap().xpect_none();
	pds.put_record(&notes(), picture("shown", &file))
		.await
		.unwrap();
	pds.get_blob(&file.cid).await.unwrap().xpect_some();
}

/// An account begun, signed in to and renewed over the wire, by invitation,
/// and each way in refused that should be.
#[beet_core::test(timeout_ms = 60_000)]
async fn signs_up() {
	let plc = TestPlc::spawn().await;
	let host = TestPds::spawn_with(
		Did::parse("did:plc:mockmockmockmockmockmock").unwrap(),
		plc.clone(),
		|options| options.invite_only = true,
	)
	.await;
	let post = async |method: &str, token: Option<&str>, body: Value| {
		let mut request = Request::post(format!("{}/xrpc/{method}", host.url))
			.with_json_body(&body)
			.unwrap();
		if let Some(token) = token {
			request = request.with_auth_bearer(token);
		}
		let response = request.send().await.unwrap();
		match response.status().is_ok() {
			true => response.json::<Value>().await,
			false => {
				Err(BevyError::from(XrpcError::read(method, response).await))
			}
		}
	};
	let create = "com.atproto.server.createAccount";
	let invite = host.host.create_invite(1).await.unwrap();
	let refused = async |body: Value, name: &str| {
		let err = post(create, None, body).await.unwrap_err();
		XrpcError::is(&err, name).xpect_true();
	};
	let ask = |handle: &str, code: &str| value!({ "handle": handle, "inviteCode": code });
	refused(ask("ada.pds.example", "none"), "InvalidInviteCode").await;
	// a name refused spends no invitation
	refused(ask("admin.pds.example", &invite), "InvalidHandle").await;
	let own = PlcSigner::new(Es256Key::generate().unwrap());
	let mut asked = ask("ada.pds.example", &invite);
	asked
		.insert("recoveryKey", own.did_key().to_string())
		.unwrap();
	let session = post(create, None, asked).await.unwrap();
	let did = Did::parse(session["did"].as_str().unwrap()).unwrap();
	// their own key comes first, so it outranks the host's
	plc.latest(&did)
		.rotation_keys
		.first()
		.cloned()
		.xpect_eq(Some(own.did_key()));
	refused(ask("bob.pds.example", &invite), "InvalidInviteCode").await;
	for (handle, name) in [
		("ada.pds.example", "HandleNotAvailable"),
		("admin.pds.example", "InvalidHandle"),
		("a.b.pds.example", "InvalidHandle"),
		("ada.elsewhere.example", "UnsupportedDomain"),
	] {
		let invite = host.host.create_invite(1).await.unwrap();
		refused(ask(handle, &invite), name).await;
	}

	// a refresh token is used once, and never as an access token
	let refresh = session["refreshJwt"].as_str().unwrap();
	let renew = "com.atproto.server.refreshSession";
	let renewed = post(renew, Some(refresh), value!({})).await.unwrap();
	XrpcError::is(
		&post(renew, Some(refresh), value!({})).await.unwrap_err(),
		"ExpiredToken",
	)
	.xpect_true();
	let access = renewed["accessJwt"].as_str().unwrap();
	post(renew, Some(access), value!({})).await.unwrap_err();
	let write = async |token: &str| {
		post(
			"com.atproto.repo.createRecord",
			Some(token),
			value!({
				"repo": (did.as_str()),
				"collection": "com.example.note",
				"record": { "$type": "com.example.note" },
			}),
		)
		.await
	};
	write(renewed["refreshJwt"].as_str().unwrap())
		.await
		.unwrap_err();
	write(access).await.unwrap();
	// a record written with no type is kept, and answered, as its collection's
	let kept = nsid!("com.example.note");
	for (method, body) in [
		(
			"com.atproto.repo.createRecord",
			value!({ "record": { "text": "hi" }, "rkey": "one" }),
		),
		(
			"com.atproto.repo.putRecord",
			value!({ "record": { "text": "hi" }, "rkey": "two" }),
		),
	] {
		let rkey = Rkey::parse(body["rkey"].as_str().unwrap()).unwrap();
		let mut body = body;
		body.insert("repo", did.as_str()).unwrap();
		body.insert("collection", kept.as_str()).unwrap();
		let answer = post(method, Some(access), body).await.unwrap();
		let record = Pds::new(host.host.account(&did).await.unwrap())
			.get_record(&kept, &rkey)
			.await
			.unwrap()
			.unwrap();
		record
			.value
			.cid()
			.as_str()
			.xpect_eq(answer["cid"].as_str().unwrap());
		record
			.value
			.decode()
			.xpect_eq(value!({ "$type": "com.example.note", "text": "hi" }));
	}
	// a code signs in once
	let code = host
		.host
		.create_code(&did, CodePurpose::SignIn)
		.await
		.unwrap();
	PdsSession::sign_in(&host.url, "ada.pds.example", &code)
		.await
		.unwrap();
	PdsSession::sign_in(&host.url, "ada.pds.example", &code)
		.await
		.unwrap_err();
	// and one for something else does not
	let code = host
		.host
		.create_code(&did, CodePurpose::Delete)
		.await
		.unwrap();
	PdsSession::sign_in(&host.url, "ada.pds.example", &code)
		.await
		.unwrap_err();
}

/// What a host does to an account: told to the network, recorded, and lifted.
#[beet_core::test(timeout_ms = 60_000)]
async fn takes_down_restores_and_deletes() {
	let (host, _) = two_hosts().await;
	let did = host
		.host
		.create_account("ada.pds.example", Vec::new())
		.await
		.unwrap();
	let person = Person {
		host: &host,
		did: did.clone(),
	};
	let session = person.sign_in().await;
	let pds = Pds::new(session.clone());
	pds.put_record(&notes(), note("a", value!({})))
		.await
		.unwrap();
	let file = pds
		.upload_blob(Bytes::from_static(b"text"), MediaType::Text)
		.await
		.unwrap();
	pds.put_record(&notes(), picture("img", &file))
		.await
		.unwrap();
	let anyone = XrpcPds::new(did.clone()).with_endpoint(&host.url);
	let refusal = async || {
		Pds::new(anyone.clone())
			.list_records(&notes())
			.await
			.unwrap_err()
			.downcast_ref::<XrpcError>()
			.unwrap()
			.error
			.clone()
	};
	let mut relay = Follower::default();
	for (status, name) in [
		(AccountStatus::Suspended, "RepoSuspended"),
		(AccountStatus::Takendown, "RepoTakendown"),
	] {
		host.host
			.set_standing(&did, status, Some("a court order"))
			.await
			.unwrap();
		refusal().await.xpect_eq(name);
		pds.put_record(&notes(), note("b", value!({})))
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("AccountTakedown");
		// they may still take what is theirs
		AccountMove::over(session.clone(), session.clone())
			.check()
			.await
			.unwrap()
			.records
			.xpect_eq(2);
		host.deliver().await.unwrap();
		relay.read(host.host.log()).await;
		relay.statuses[&did].xpect_eq(status);
	}
	host.host
		.set_standing(&did, AccountStatus::Active, None)
		.await
		.unwrap();
	pds.put_record(&notes(), note("b", value!({})))
		.await
		.unwrap();
	host.deliver().await.unwrap();
	relay.read(host.host.log()).await;
	relay.agrees(&host.host, &did).await;

	host.host
		.set_standing(&did, AccountStatus::Deleted, Some("asked to"))
		.await
		.unwrap();
	refusal().await.xpect_eq("RepoNotFound");
	host.deliver().await.unwrap();
	relay.read(host.host.log()).await;
	relay.statuses[&did].xpect_eq(AccountStatus::Deleted);
	let rows = host.host.partition(&did).unwrap();
	rows.table::<HostedRecord>()
		.get_all()
		.await
		.unwrap()
		.xpect_empty();
	rows.table::<HostedKeys>()
		.get_all()
		.await
		.unwrap()
		.xpect_empty();
	host.host
		.rows()
		.table::<HostedAct>()
		.get_all()
		.await
		.unwrap()
		.into_iter()
		.map(|act| act.act)
		.collect::<Vec<_>>()
		.xpect_eq(vec!["suspend", "takedown", "restore", "delete"]);
	// their name is given to no one else
	host.host
		.create_account("ada.pds.example", Vec::new())
		.await
		.unwrap_err();
}

/// A reader is told where what it asks from is gone, and where it was never.
#[beet_core::test]
async fn tells_a_reader_of_its_cursor() {
	let hosting = Hosting::new().await;
	let host = hosting.machine(TableStore::new(InMemoryTableStore::new()));
	let did = host
		.create_account("ada.pds.example", Vec::new())
		.await
		.unwrap();
	host.settle_owed().await.unwrap();
	write(&host, &did, "a").await.unwrap();
	let first = async |cursor: u64| {
		let messages = host
			.log()
			.subscribe(Some(cursor))
			.next()
			.await
			.unwrap()
			.unwrap();
		String::from_utf8_lossy(&messages[0]).to_string()
	};
	first(99).await.xpect_contains("FutureCursor");
	first(0).await.xpect_contains("#identity");
	first(3).await.xpect_contains("#commit");
	// three days on
	let later = Timestamp::now() + EventLog::KEPT + Duration::from_secs(1);
	host.log().trim(later).await.unwrap().xpect_eq(4);
	host.log().latest().await.unwrap().xpect_eq(4);
	first(2).await.xpect_contains("OutdatedCursor");
	write(&host, &did, "b").await.unwrap();
	first(2).await.xpect_contains("OutdatedCursor");
	first(4).await.xpect_contains("#commit");
	first(0).await.xpect_contains("#commit");
}

/// What a call to another service carries, and which none is made for.
#[beet_core::test(timeout_ms = 60_000)]
async fn forwards_in_an_accounts_name() {
	let (host, _) = two_hosts().await;
	let url = HttpServer::spawn_test(exchange_ext::handler_async(
		|request: Request| async move {
			let token = request
				.headers
				.first_raw("authorization")
				.unwrap_or_default()
				.trim_start_matches("Bearer ")
				.to_string();
			Response::with_json(&value!({
				"token": token,
				"cookie": (request.headers.first_raw("cookie").is_some()),
			}))
			.unwrap()
			.with_header("set-cookie", "stolen=1")
		},
	))
	.await;
	host.add_service("did:web:view.example#view", &url);
	let session = Person {
		host: &host,
		did: host.did.clone(),
	}
	.sign_in()
	.await;
	let ask = async |method: &str| {
		session
			.call(method, true, |url| {
				Request::get(url)
					.with_header_raw(
						XrpcPds::PROXY_HEADER,
						"did:web:view.example#view",
					)
					.with_header_raw("cookie", "a=1")
					.xok()
			})
			.await
	};
	let response = ask("com.example.getFeed").await.unwrap();
	response.headers().first_raw("set-cookie").xpect_none();
	let answer = response.json::<Value>().await.unwrap();
	answer["cookie"].clone().xpect_eq(Value::Bool(false));
	let token = answer["token"].as_str().unwrap();
	let claims = String::from_utf8(
		Es256Key::decode(token.split('.').nth(1).unwrap()).unwrap(),
	)
	.unwrap();
	claims.as_str().xpect_contains("did:web:view.example#view");
	claims.as_str().xpect_contains("com.example.getFeed");
	claims.as_str().xpect_contains(host.did.as_str());
	// what only its own host is asked is asked of no one else
	for method in [
		"com.atproto.server.getSession",
		"com.atproto.identity.signPlcOperation",
		"com.atproto.admin.deleteAccount",
	] {
		ask(method).await.unwrap_err();
	}
}
