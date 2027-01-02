//! Records a package's runtime keeps for its users: one suite over every
//! runtime keeping them, a native one here and a Worker's Durable Objects in
//! `pds_worker`, called by accounts of beet's PDS and, in `pds_peers`, of
//! Bluesky's.
use super::callback_test::CallbackTestGate;
use super::callback_test::MockVendor;
use super::pds_peers;
use crate::prelude::*;
use crate::testing::ServedPds;
use crate::testing::ServedRuntime;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_scene::prelude::*;
use bevy::tasks::futures_lite;

/// The document of the package the suite runs: notes and drafts kept with its
/// runtime, each account's finished by an action.
pub(super) fn document(name: &str) -> String {
	format!(
		r#"<Router>
	<Package name="{name}" version="0.1.0"/>
	{}
	<RuntimeKey/>
	<DurableObjectStore binding="TABLES" {{(PackageTableStore, RuntimeTableStore)}}/>
</Router>"#,
		include_str!("../../tests/fixtures/runtime_records.bsx")
	)
}

const NOTE: Nsid = nsid!("org.beet.beetmania.note");
const DRAFT: Nsid = nsid!("org.beet.beetmania.draft");
const FINISH: Nsid = nsid!("org.beet.beetmania.finish");
const KEY: &str = "3lf2a7kq3xc2a";

/// The collections the suite's package declares.
fn collections() -> Collections {
	let decl = |name: Nsid, fields: Vec<NamedFieldSchema>| CollectionDecl {
		owner: Owner::User,
		kept: RecordsKept::Runtime,
		..CollectionDecl::table(
			name,
			RecordKeyKind::Tid,
			ValueSchema::Struct(StructSchema {
				fields,
				..default()
			}),
		)
	};
	let text = |name: &str| {
		NamedFieldSchema::new(name, ValueSchema::String(default()))
	};
	Collections(vec![
		decl(NOTE, vec![
			text("title"),
			NamedFieldSchema::new("done", ValueSchema::Bool(default())),
		]),
		decl(DRAFT, vec![text("text")]),
	])
}

impl ServedRuntime {
	/// Every wake `account` waits on due now.
	async fn wake_now(&self, account: &Did) {
		let wakes = self.partition(account).await.table::<Wake>();
		for wake in wakes.scan_all(default()).await.unwrap() {
			wakes
				.put(Wake {
					due: Timestamp::now(),
					..wake
				})
				.await
				.unwrap();
		}
	}

	/// What `account` agreed to as it would stand an hour from now.
	async fn an_hour_on(&self, account: &Did) {
		self.later(account, Duration::from_hours(1)).await;
	}

	/// What `account` agreed to as it would stand `wait` from now.
	async fn later(&self, account: &Did, wait: Duration) {
		let grants = self.partition(account).await.table::<BackgroundGrant>();
		for grant in grants.scan_all(default()).await.unwrap() {
			let before = |time: Timestamp| time - wait;
			grants
				.put(BackgroundGrant {
					confirmed: before(grant.confirmed),
					asked: before(grant.asked),
					..grant
				})
				.await
				.unwrap();
		}
	}
}

/// One device of an account's, over nothing yet.
struct Device {
	records: Records,
}

impl Device {
	/// One of the account `pds`, its runtime the service `service`.
	fn new(pds: &Pds, service: &str) -> Self { Self::of("notes", pds, service) }

	/// One of the account `pds`, over the suite's package called `name`, its
	/// runtime the service `service`.
	fn of(name: &str, pds: &Pds, service: &str) -> Self {
		pds.proxies(service).xpect_true();
		let package =
			PackageAddress::parse(&format!("@did:web:localhost/{name}"))
				.unwrap();
		Self {
			records: Records::user(TableStore::new(InMemoryTableStore::new()))
				.with_collections(&collections())
				.with_runtime(
					RecordsClient::through(pds.clone(), service)
						.of_package(&package)
						.unwrap(),
				),
		}
	}

	/// One of the account `pds`, which may move its records off the package's
	/// own runtime, the service `own`.
	fn moving(pds: &Pds, own: &str) -> Self {
		Self::new(pds, own).through(pds, own)
	}

	/// This device signed in to `pds`, whatever it holds held still.
	fn through(self, pds: &Pds, own: &str) -> Self {
		let package =
			PackageAddress::parse("@did:web:localhost/notes").unwrap();
		Self {
			records: self.records.with_runtime(AccountRuntime::new(
				pds.clone(),
				&package,
				own,
			)),
		}
	}

	fn runtime(&self) -> RuntimeSync { self.records.runtime_sync().unwrap() }

	async fn put(&self, collection: Nsid, value: Value) {
		self.records
			.put(&Self::id(collection), value)
			.await
			.unwrap();
	}

	async fn held(&self, collection: Nsid) -> Option<Value> {
		self.records.stored(&Self::id(collection)).await.unwrap()
	}

	async fn sync(&self) -> RuntimeSyncReport {
		let report = self.records.sync_runtime().await.unwrap();
		report.refused.xpect_eq(Vec::new());
		report
	}

	fn id(collection: Nsid) -> RecordId {
		RecordId::named(collection, Rkey::parse(KEY).unwrap())
	}
}

/// What every runtime keeping its users' records does, at the records service
/// `service` over `url`, for two people signed in to a PDS each: a device's
/// change reaches the person's other devices and no other account, an action
/// runs over its caller's records alone, and a caller proving no account is
/// refused.
pub(super) async fn suite(url: &str, service: &str, ada: &Pds, ben: &Pds) {
	let note =
		|title: &str, done: bool| value!({ "title": title, "done": done });
	let laptop = Device::new(ada, service);
	let phone = Device::new(ada, service);
	let other = Device::new(ben, service);

	// one person's devices, each collection apart
	laptop.put(NOTE, note("plant", false)).await;
	laptop.put(DRAFT, value!({ "text": "dear garden" })).await;
	laptop.sync().await.pushed.len().xpect_eq(2);
	phone.sync().await.pulled.len().xpect_eq(2);
	phone.held(NOTE).await.xpect_eq(Some(note("plant", false)));
	phone
		.held(DRAFT)
		.await
		.xpect_eq(Some(value!({ "text": "dear garden" })));

	// another person's, under the very same key
	other.sync().await.is_quiet().xpect_true();
	other.put(NOTE, note("harvest", false)).await;
	other.sync().await.pushed.len().xpect_eq(1);
	laptop.sync().await.is_quiet().xpect_true();

	// both devices changing one record apart
	laptop.put(NOTE, note("water", false)).await;
	phone.put(NOTE, note("plant", true)).await;
	laptop.sync().await;
	phone.sync().await;
	laptop.sync().await;
	for device in [&laptop, &phone] {
		device.held(NOTE).await.xpect_eq(Some(note("water", true)));
	}
	phone.put(NOTE, note("weed", false)).await;

	// an action over its caller's records, what this device had yet to send
	// among them, the other devices told of what it did
	phone
		.records
		.call_runtime(&FINISH, &value!({}))
		.await
		.unwrap()
		.text()
		.await
		.unwrap()
		.xpect_eq("1");
	phone.held(NOTE).await.xpect_eq(Some(note("weed", true)));
	laptop.sync().await.pulled.len().xpect_eq(1);
	laptop.held(NOTE).await.xpect_eq(Some(note("weed", true)));
	other.sync().await.is_quiet().xpect_true();
	other
		.held(NOTE)
		.await
		.xpect_eq(Some(note("harvest", false)));

	// no account proved, by either way in, and nothing else reaches one's
	for method in [RecordsClient::SYNC_RECORDS, FINISH] {
		for token in [None, Some("not.a.token")] {
			let mut request = Request::post(format!("{url}/xrpc/{method}"))
				.with_json_body(&value!({ "device": "x", "number": 1u64 }))
				.unwrap();
			if let Some(token) = token {
				request = request.with_header_raw(
					"authorization",
					&format!("Bearer {token}"),
				);
			}
			request
				.send()
				.await
				.unwrap()
				.status()
				.xpect_eq(StatusCode::UNAUTHORIZED);
		}
	}
	// the package's own records service serves no user's record
	Request::get(format!("{url}/xrpc/{}", RecordsClient::GET_RECORD))
		.with_param("collection", NOTE.as_str())
		.with_param("rkey", KEY)
		.send()
		.await
		.unwrap()
		.status()
		.is_success()
		.xpect_false();
}

/// What every runtime does as an account moves its records to it, off it and
/// back from a copy, the package's own at the service `own` and another at
/// `other`, for a person signed in to the PDS at `pds`: every change either
/// kept is there after, no device of theirs told of it, and nothing of it is
/// read by anyone from the PDS.
pub(super) async fn moving_suite(pds: &str, ada: &Pds, own: &str, other: &str) {
	let note = |title: &str| value!({ "title": title, "done": false });
	let laptop = Device::moving(ada, own);
	let phone = Device::moving(ada, own);
	laptop.put(NOTE, note("plant")).await;
	laptop.sync().await.pushed.len().xpect_eq(1);
	phone.sync().await.pulled.len().xpect_eq(1);

	// a planned move, which the other device finds out by itself
	let active = laptop.runtime().move_to(other).await.unwrap();
	(active.service.as_str(), active.term).xpect_eq((other, 2));
	phone.put(NOTE, note("water")).await;
	phone.sync().await.pushed.len().xpect_eq(1);
	phone
		.runtime()
		.kept()
		.await
		.unwrap()
		.active
		.xpect_eq(active);
	laptop.sync().await.pulled.len().xpect_eq(1);
	laptop.held(NOTE).await.xpect_eq(Some(note("water")));

	// a copy, then a change it does not have
	laptop.runtime().copy_due().await.unwrap();
	laptop
		.runtime()
		.kept()
		.await
		.unwrap()
		.copied
		.is_some()
		.xpect_true();
	let draft = value!({ "text": "past the copy" });
	phone.put(DRAFT, draft.clone()).await;
	phone.sync().await.pushed.len().xpect_eq(1);

	// the other is given up on without being asked
	let active = laptop.runtime().move_from_copy(own).await.unwrap();
	(active.service.as_str(), active.term).xpect_eq((own, 3));
	laptop.sync().await;
	laptop.held(NOTE).await.xpect_eq(Some(note("water")));
	laptop.held(DRAFT).await.xpect_none();
	let late = laptop.runtime().late().await.unwrap();
	late.len().xpect_eq(1);
	late[0].collection.xpect_eq(DRAFT);
	// what the device knew it was told is told again
	phone.sync().await;
	phone
		.runtime()
		.kept()
		.await
		.unwrap()
		.active
		.xpect_eq(active);
	laptop.sync().await;
	laptop.held(DRAFT).await.xpect_eq(Some(draft.clone()));
	laptop.runtime().late().await.unwrap().xpect_empty();
	laptop
		.runtime()
		.answer_late(&[], false)
		.await
		.unwrap()
		.xpect_empty();
	laptop.runtime().kept().await.unwrap().left.xpect_empty();

	let tablet = Device::moving(ada, own);
	tablet.sync().await.pulled.len().xpect_eq(2);
	tablet.held(NOTE).await.xpect_eq(Some(note("water")));
	tablet.held(DRAFT).await.xpect_eq(Some(draft));
	nothing_is_public(pds, ada).await;
}

/// Nobody reads a record a runtime keeps for `account`, nor the copy of it,
/// from its PDS at `pds`: not by asking for either nor in the public archive.
async fn nothing_is_public(pds: &str, account: &Pds) {
	let did = account.did().clone();
	let space = UpstreamRecord::new(
		PackageAddress::parse("@did:web:localhost/notes").unwrap(),
	)
	.space_of(did.clone())
	.unwrap();
	let copies = account
		.space(space)
		.unwrap()
		.list::<RuntimeCopyRecord>()
		.await
		.unwrap();
	copies.is_empty().xpect_false();
	let ask = async |method: &str, params: &[(&str, &str)]| {
		let mut request = Request::get(format!("{pds}/xrpc/{method}"));
		for (name, value) in params {
			request = request.with_param(name, *value);
		}
		let response = request.send().await.unwrap();
		let is_ok = response.status().is_ok();
		(is_ok, response.bytes().await.unwrap())
	};
	let holds = |bytes: &[u8], text: &str| {
		bytes
			.windows(text.len())
			.any(|part| part == text.as_bytes())
	};
	let (is_ok, archive) =
		ask("com.atproto.sync.getRepo", &[("did", did.as_str())]).await;
	is_ok.xpect_true();
	for private in ["past the copy", "org.beet.runtimeCopy", "org.beet.runtime"]
	{
		holds(&archive, private).xpect_false();
	}
	let (_, blobs) =
		ask("com.atproto.sync.listBlobs", &[("did", did.as_str())]).await;
	for copy in copies {
		let cid = copy.value.content.cid.to_string();
		holds(&blobs, &cid).xpect_false();
		ask("com.atproto.sync.getBlob", &[
			("did", did.as_str()),
			("cid", &cid),
		])
		.await
		.0
		.xpect_false();
	}
	for collection in [
		RuntimeCopyRecord::COLLECTION,
		ActiveRuntimeRecord::COLLECTION,
		NOTE,
	] {
		let (_, records) = ask("com.atproto.repo.listRecords", &[
			("repo", did.as_str()),
			("collection", collection.as_str()),
		])
		.await;
		holds(&records, "at://").xpect_false();
	}
}

/// Two people signed in to a PDS of beet's.
pub(super) async fn people(served: &ServedPds) -> [Pds; 2] {
	[person(served, "ada").await, person(served, "ben").await]
}

/// A new account named `name` of a PDS of beet's, signed in.
async fn person(served: &ServedPds, name: &str) -> Pds {
	let did = Did::parse(
		&served
			.verb(&format!("account/create/{name}.pds.example"))
			.await,
	)
	.unwrap();
	let code = served.verb(&format!("account/code/{did}")).await;
	PdsSession::sign_in(&served.url, did.as_str(), &code)
		.await
		.unwrap()
		.with_resolver(served.plc.resolver())
		.xmap(Pds::new)
}

/// A native runtime, its records in SQLite files.
#[beet_core::test(timeout_ms = 120_000)]
async fn a_native_runtime_keeps_them() {
	let served = ServedPds::spawn().await;
	let [ada, ben] = people(&served).await;
	let (dir, store) = (TempDir::new_ws().unwrap(), BlobStore::temp());
	let runtime = ServedRuntime::spawn(
		document("notes"),
		&store,
		&dir,
		served.plc.resolver(),
	)
	.await;
	suite(&runtime.url, &runtime.service, &ada, &ben).await;
}

/// [`document`] kept for those alone that ask, on `terms`, with the verbs of
/// whoever runs it.
pub(super) fn hosting_document(terms: &str) -> String {
	on_terms(document("notes"), terms)
}

/// `document` with its runtime keeping records on `terms`, and the verbs of
/// whoever runs it.
fn on_terms(document: String, terms: &str) -> String {
	document
		.replace(
			"RuntimeTableStore)}",
			&format!("RuntimeTableStore, HostTerms{{{terms}}})}}"),
		)
		.replace(
			"</Router>",
			r#"<Route path="accounts" {ListAccounts}/>
	<Route path="accounts/suspend" {SuspendAccount}/>
	<Route path="accounts/resume" {ResumeAccount}/>
	<Route path="accounts/plan" {PlanAccount}/>
	<Route path="accounts/export" {ExportAccount}/>
	<Route path="accounts/end" {EndAccount}/>
</Router>"#,
		)
}

const TRIAL: &str = "Free while this is tried out.";

impl Device {
	/// Why each change of this device's was not made as it synced.
	async fn refused(&self) -> Vec<String> {
		self.records
			.sync_runtime()
			.await
			.unwrap()
			.refused
			.into_iter()
			.map(|(_, _, reason)| reason.to_string())
			.collect()
	}

	async fn host(&self, ask: HostOp) -> Result<HostStanding> {
		self.runtime().host(None, ask).await.map(Option::unwrap)
	}

	async fn begin(&self) -> Result<HostStanding> {
		self.host(HostOp::begin(TRIAL)).await
	}
}

/// Records kept for those alone that ask, whose accounts are at a PDS of
/// beet's.
#[beet_core::test(timeout_ms = 120_000)]
async fn a_runtime_keeps_them_for_those_that_ask() {
	let served = ServedPds::spawn().await;
	let [ada, ben] = people(&served).await;
	let dir = TempDir::new_ws().unwrap();
	let runtime = hosting(&dir, served.plc.resolver()).await;
	hosting_suite(&runtime.service, &runtime.entry, &ada, &ben).await;
}

/// A runtime on the terms [`hosting_suite`] is for, its tables in `dir`.
pub(super) async fn hosting(
	dir: &TempDir,
	resolver: DidResolver,
) -> ServedRuntime {
	ServedRuntime::spawn(
		hosting_document(HOSTING_TERMS),
		&BlobStore::temp(),
		dir,
		resolver,
	)
	.await
}

/// The terms [`hosting_suite`] is for.
pub(super) const HOSTING_TERMS: &str = r#"says: "Free while this is tried out.", most: 1, plans: [{label: "trial", calls: 40}, {label: "more"}]"#;

/// What the runtime `service` does for two people as it keeps records for those
/// alone that ask it to, its operator's verbs those of `operator`: what waits on
/// a device until then goes once they do, a plan spent or an account suspended
/// holds back what is new and nothing of reading, removing, erasing and leaving,
/// and no other account hears of any of it.
pub(super) async fn hosting_suite(
	service: &str,
	operator: &AsyncEntity,
	ada: &Pds,
	ben: &Pds,
) {
	let verb = async |verb: &str, params: &[(&str, &str)]| {
		ServedRuntime::verb_of(operator, verb, params).await
	};
	let note = |title: &str| value!({ "title": title, "done": false });
	let laptop = Device::moving(ada, service);
	let phone = Device::moving(ada, service);

	// kept here until asked for, and nothing written there
	laptop.put(NOTE, note("plant")).await;
	laptop.refused().await[0]
		.as_str()
		.xpect_contains("until you ask it to");
	let partition = ServedRuntime::partition_of(operator, ada.did()).await;
	partition.tables().await.unwrap().xpect_empty();
	laptop
		.host(HostOp::begin("Free for good."))
		.await
		.unwrap_err();
	laptop.begin().await.unwrap().refusal.xpect_none();
	phone.begin().await.unwrap();
	laptop.sync().await.pushed.len().xpect_eq(1);
	phone.sync().await;
	phone.held(NOTE).await.xpect_eq(Some(note("plant")));

	// there is no place for another, whose records stay on their device
	let other = Device::moving(ben, service);
	other.put(NOTE, note("mine")).await;
	other
		.begin()
		.await
		.unwrap_err()
		.to_string()
		.xpect_contains("no more accounts");
	other.refused().await.len().xpect_eq(1);
	other.held(NOTE).await.xpect_eq(Some(note("mine")));

	// suspended, it is told why, and reads and removes as ever, and asking
	// again after ending it begins nothing afresh
	let ada_did = ada.did().to_string();
	verb("accounts/suspend", &[
		("did", &ada_did),
		("reason", "a rehearsal"),
	])
	.await;
	laptop.put(DRAFT, value!({ "text": "dear garden" })).await;
	laptop.refused().await[0]
		.as_str()
		.xpect_contains("a rehearsal");
	phone.sync().await;
	phone.records.remove(&Device::id(NOTE)).await.unwrap();
	phone.sync().await;
	laptop.refused().await;
	laptop.held(NOTE).await.xpect_none();
	laptop
		.runtime()
		.background(BackgroundOp::Begin { back: None })
		.await
		.unwrap_err()
		.to_string()
		.xpect_contains("a rehearsal");
	// and goes on with what waited once it is resumed
	verb("accounts/resume", &[("did", &ada_did)]).await;
	laptop.refused().await.xpect_empty();
	phone.sync().await;
	phone
		.held(DRAFT)
		.await
		.xpect_eq(Some(value!({ "text": "dear garden" })));

	// the month's calls are spent, and another plan has room
	for count in 0..40 {
		laptop
			.put(DRAFT, value!({ "text": (format!("draft {count}")) }))
			.await;
		laptop.records.sync_runtime().await.unwrap();
	}
	laptop.refused().await;
	let standing = laptop.host(HostOp::Describe).await.unwrap();
	standing.refusal.unwrap().xpect_contains("40 calls");
	phone.refused().await.xpect_empty();
	verb("accounts/plan", &[("did", &ada_did), ("plan", "more")]).await;
	laptop.sync().await;
	phone.sync().await;
	phone
		.held(DRAFT)
		.await
		.xpect_eq(Some(value!({ "text": "draft 39" })));
	let listed = verb("accounts", &[]).await;
	listed.as_list().unwrap().len().xpect_eq(1);
	listed[0]["did"]
		.as_str()
		.unwrap()
		.xpect_eq(ada_did.as_str());
	listed[0]["plan"].as_str().unwrap().xpect_eq("more");
	(listed[0]["used"]["calls"].as_i64().unwrap() > 40).xpect_true();
	(listed[0]["bytes"].as_i64().unwrap() > 0).xpect_true();

	// it ends once nothing is kept, the account itself as it was
	let end = || HostOp::End { moved: None };
	for moved in [None, Some(7)] {
		laptop
			.host(HostOp::End { moved })
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("keeps records of yours still");
	}
	laptop.runtime().erase().await.unwrap();
	// erased, it is kept as it was, on its plan and with its count
	let standing = laptop.host(HostOp::Describe).await.unwrap();
	standing.plan.label.xpect_eq("more");
	(standing.used.calls > 40).xpect_true();
	verb("accounts/suspend", &[
		("did", &ada_did),
		("reason", "a rehearsal"),
	])
	.await;
	laptop.host(end()).await.unwrap().account.xpect_none();
	laptop
		.begin()
		.await
		.unwrap_err()
		.to_string()
		.xpect_contains("a rehearsal");
	verb("accounts/resume", &[("did", &ada_did)]).await;
	kept_now(&verb("accounts", &[]).await).xpect_eq(0);
	// a device asleep until now is told they were erased
	phone.sync().await;
	phone.held(DRAFT).await.xpect_none();
	// their account is as it was, what else it holds too
	ada.packages().await.unwrap();
	// its place is another's
	other.begin().await.unwrap();
	other.refused().await.xpect_empty();
}

/// How many of the accounts `listed` are kept.
fn kept_now(listed: &Value) -> usize {
	listed
		.as_list()
		.unwrap()
		.iter()
		.filter(|account| account.get("ended").is_none())
		.count()
}

/// Nobody who never asked leaves a trace, on the disk or in the bucket,
/// whatever their device or whoever holds their account calls.
#[beet_core::test(timeout_ms = 120_000)]
async fn one_that_never_asked_leaves_no_trace() {
	let served = ServedPds::spawn().await;
	let [ada, _] = people(&served).await;
	let (dir, bucket) = (TempDir::new_ws().unwrap(), BlobStore::temp());
	let runtime = ServedRuntime::spawn_kept(
		hosting_document(HOSTING_TERMS),
		&BlobStore::temp(),
		&dir,
		served.plc.resolver(),
		Some(bucket.clone()),
	)
	.await;
	let laptop = Device::moving(&ada, &runtime.service);
	laptop
		.put(NOTE, value!({ "title": "plant", "done": false }))
		.await;
	laptop.refused().await.len().xpect_eq(1);
	laptop.host(HostOp::Describe).await.unwrap();
	laptop
		.host(HostOp::begin("Free for good."))
		.await
		.unwrap_err();
	let client = RecordsClient::through(ada.clone(), runtime.service.as_str())
		.of_package(&PackageAddress::parse("@did:web:localhost/notes").unwrap())
		.unwrap();
	for verb in [
		RuntimeOp::Close(1),
		RuntimeOp::Forgo(7),
		RuntimeOp::Read(0),
		RuntimeOp::Erase,
		RuntimeOp::Host(HostOp::End { moved: Some(7) }),
		RuntimeOp::Background(BackgroundOp::Describe),
	] {
		client.manage_runtime(&verb).await.unwrap();
	}
	client
		.manage_runtime(&RuntimeOp::Open {
			term: 1,
			is_copy: false,
			is_partial: true,
		})
		.await
		.unwrap_err();
	client
		.manage_runtime(&RuntimeOp::Take {
			term: 1,
			lines: default(),
			records: Vec::new(),
		})
		.await
		.unwrap_err();
	// nor whoever runs it, by a did mistyped
	for verb in ["end", "export", "suspend", "plan"] {
		runtime
			.entry
			.exchange(
				Request::post(format!("accounts/{verb}"))
					.with_param("did", ada.did().as_str())
					.with_param("dest", "memory:")
					.with_param("path", "ada.db")
					.with_param("reason", "a rehearsal")
					.with_param("plan", "more"),
			)
			.await
			.status()
			.is_success()
			.xpect_false();
	}
	let name = ada.did().as_str().rsplit(':').next().unwrap();
	let files = ReadDir::files_recursive(dir.path())
		.unwrap()
		.into_iter()
		.map(|file| file.display().to_string());
	let blobs = bucket
		.get_all()
		.await
		.unwrap()
		.into_iter()
		.map(|(path, _)| path.to_string());
	files
		.chain(blobs)
		.filter(|path| path.contains(name))
		.collect::<Vec<_>>()
		.xpect_empty();
}

/// A host answers a vendor, and runs a timer, for whom it lets and for nobody
/// it suspended or that ended, the vendor told apart so nobody else loses it.
#[beet_core::test(timeout_ms = 120_000)]
async fn a_host_works_for_those_it_lets() {
	let served = ServedPds::spawn().await;
	let [ada, _] = people(&served).await;
	let vendor = MockVendor::spawn(0);
	vendor.give(TOKENS[0], "100");
	let dir = TempDir::new_ws().unwrap();
	let runtime = ServedRuntime::spawn(
		on_terms(
			background_document(&vendor.url),
			&format!(
				r#"says: "{TRIAL}", plans: [{{label: "trial", runs: 1, messages: 2}}]"#
			),
		),
		&BlobStore::temp(),
		&dir,
		served.plc.resolver(),
	)
	.await;
	runtime.listen().await;
	let laptop = Device::moving(&ada, &runtime.service);
	laptop.begin().await.unwrap();
	laptop.sync().await;
	laptop.agree(&served.url, &ada, "/").await;
	let connect = || BackgroundOp::Connect {
		vendor: CallbackTestGate::VENDOR.into(),
		token: VendorToken::new(TOKENS[0]),
	};
	// one its number once let in is told nothing by the token it has
	vendor.give_elsewhere("EAAG-an-agency", "100");
	laptop
		.runtime()
		.background(BackgroundOp::Connect {
			vendor: CallbackTestGate::VENDOR.into(),
			token: VendorToken::new("EAAG-an-agency"),
		})
		.await
		.unwrap_err()
		.to_string()
		.xpect_contains("another application");
	laptop.background(connect()).await;
	runtime.hear("m1", "is the garden open").await;
	vendor.sent("100").len().xpect_eq(1);
	laptop.remind(Duration::ZERO).await.unwrap();
	laptop.sync_until("reminded").await;

	// suspended, its vendor is answered as ever and nobody is written to
	let did = ada.did().as_str();
	let reason = ("reason", "a rehearsal");
	runtime
		.verb("accounts/suspend", &[("did", did), reason])
		.await;
	runtime.hear("m2", "and on sunday").await;
	vendor.sent("100").len().xpect_eq(1);
	laptop
		.remind(Duration::ZERO)
		.await
		.unwrap_err()
		.to_string()
		.xpect_contains("a rehearsal");
	runtime.verb("accounts/resume", &[("did", did)]).await;
	runtime.hear("m3", "with a dog").await;
	vendor.sent("100").len().xpect_eq(2);
	// the month's are spent, of each kind apart
	runtime.hear("m4", "or a cat").await;
	vendor.sent("100").len().xpect_eq(2);
	let used = laptop.host(HostOp::Describe).await.unwrap().used;
	(used.runs, used.messages).xpect_eq((1, 2));
	laptop.remind(Duration::ZERO).await.unwrap();
	// its time came and it was put off, for no longer than an hour
	let wakes = runtime.partition(ada.did()).await.table::<Wake>();
	let is_put_off = async || {
		let soon = Timestamp::now() + Duration::from_secs(60);
		let waiting = wakes.scan_all(default()).await.unwrap();
		waiting.iter().any(|wake| {
			wake.action.contains(REMIND.as_str()) && wake.due > soon
		})
	};
	for _ in 0..200 {
		if is_put_off().await {
			break;
		}
		time_ext::sleep_millis(50).await;
	}
	is_put_off().await.xpect_true();
	laptop.sync().await;
	laptop
		.notes()
		.await
		.iter()
		.filter(|(title, _)| title == "reminded")
		.count()
		.xpect_eq(1);

	// one consenting as it ends begins nothing
	let consent = laptop
		.background(BackgroundOp::Begin { back: None })
		.await
		.consent
		.unwrap();
	let tables = runtime.partition(ada.did()).await;
	let grants = tables.table::<BackgroundGrant>();
	let grant = grants.scan_all(default()).await.unwrap().remove(0);
	laptop.runtime().copy_due().await.unwrap();
	runtime
		.verb("accounts/end", &[("did", did), ("erase", "true")])
		.await;
	runtime.hear("m5", "anyone there").await;
	vendor.sent("100").len().xpect_eq(2);
	let request = Url::parse(&consent)
		.unwrap()
		.get_param("request_uri")
		.unwrap()
		.to_string();
	let landing = Request::post(format!("{}/pds/app/approve", served.url))
		.with_param("account", did)
		.with_param("request", &request)
		.send()
		.await
		.unwrap()
		.text()
		.await
		.unwrap();
	Request::get(landing)
		.with_redirects(Redirects::None)
		.send()
		.await
		.unwrap()
		.status()
		.xpect_eq(StatusCode::FORBIDDEN);
	grants.scan_all(default()).await.unwrap().xpect_empty();
	// nor does one that landed all the same bring its records back from the
	// copy its account has
	grants.put(grant).await.unwrap();
	let wakes = tables.table::<Wake>();
	wakes
		.put(Wake::new(BackgroundAccount::COPY, Timestamp::now()))
		.await
		.unwrap();
	for _ in 0..200 {
		if wakes.scan_all(default()).await.unwrap().is_empty() {
			break;
		}
		time_ext::sleep_millis(50).await;
	}
	wakes.scan_all(default()).await.unwrap().xpect_empty();
	tables
		.scan(NOTE.as_str(), default())
		.await
		.unwrap()
		.rows
		.xpect_empty();
}

/// Whoever runs it ends an account keeping records: nothing of them is left
/// there, and the devices keep theirs, brought back as it asks again.
#[beet_core::test(timeout_ms = 120_000)]
async fn an_account_ended_keeps_its_own_copies() {
	let served = ServedPds::spawn().await;
	let [ada, _] = people(&served).await;
	let dir = TempDir::new_ws().unwrap();
	let runtime = ServedRuntime::spawn(
		hosting_document(&format!(
			r#"says: "{TRIAL}", plans: [{{label: "trial"}}]"#
		)),
		&BlobStore::temp(),
		&dir,
		served.plc.resolver(),
	)
	.await;
	let laptop = Device::moving(&ada, &runtime.service);
	laptop.begin().await.unwrap();
	let plant = value!({ "title": "plant", "done": false });
	laptop.put(NOTE, plant.clone()).await;
	laptop.sync().await;
	// theirs in one file, for whoever cannot move them
	let exported = TempDir::new_ws().unwrap();
	runtime
		.verb("accounts/export", &[
			("did", ada.did().as_str()),
			("dest", &format!("fs:{}", exported.path())),
			("path", "ada.db"),
		])
		.await["rows"]
		.as_i64()
		.unwrap()
		.xpect_eq(1);
	files_hold(exported.path(), "plant").xpect_true();
	runtime
		.verb("accounts/end", &[
			("did", ada.did().as_str()),
			("erase", "true"),
		])
		.await;
	files_hold(dir.path(), "plant").xpect_false();
	laptop.sync().await;
	laptop.held(NOTE).await.xpect_eq(Some(plant.clone()));
	laptop.put(DRAFT, value!({ "text": "dear garden" })).await;
	laptop.refused().await.len().xpect_eq(1);

	laptop.begin().await.unwrap();
	laptop.sync().await;
	let phone = Device::moving(&ada, &runtime.service);
	phone.sync().await;
	phone.held(NOTE).await.xpect_eq(Some(plant));
	phone.held(DRAFT).await.is_some().xpect_true();
}

/// Records go to a runtime keeping them on terms once its person agrees to
/// those, and from it again with nothing left there, its place free.
#[beet_core::test(timeout_ms = 120_000)]
async fn records_come_to_a_host_and_leave_it() {
	let served = ServedPds::spawn().await;
	let [ada, _] = people(&served).await;
	let (own_dir, own) = runtime_of(&served).await;
	let dir = TempDir::new_ws().unwrap();
	let host = ServedRuntime::spawn(
		hosting_document(&format!(
			r#"says: "{TRIAL}", plans: [{{label: "trial"}}]"#
		)),
		&BlobStore::temp(),
		&dir,
		served.plc.resolver(),
	)
	.await;
	let plant = value!({ "title": "plant", "done": false });
	let laptop = Device::moving(&ada, &own.service);
	laptop.put(NOTE, plant.clone()).await;
	laptop.sync().await;

	let sync = laptop.runtime();
	let unasked = sync.ask_host(&host.service, None).await.unwrap_err();
	unasked
		.downcast_ref::<HostUnasked>()
		.unwrap()
		.says
		.xpect_eq(TRIAL);
	// a device going there all the same is refused, and they stay
	sync.move_to(&host.service).await.unwrap_err();
	let laptop = Device::moving(&ada, &own.service);
	laptop.sync().await;
	laptop.held(NOTE).await.xpect_eq(Some(plant.clone()));
	files_hold(own_dir.path(), "plant").xpect_true();

	let sync = laptop.runtime();
	sync.ask_host(&host.service, Some(TRIAL)).await.unwrap();
	sync.move_to(&host.service).await.unwrap();
	// nor does the package's own, which keeps them for anybody, keep any
	files_hold(own_dir.path(), "plant").xpect_false();
	let phone = Device::moving(&ada, &own.service);
	phone.sync().await;
	phone.held(NOTE).await.xpect_eq(Some(plant.clone()));
	let kept = async || kept_now(&host.verb("accounts", &[]).await);
	kept().await.xpect_eq(1);

	laptop.runtime().move_to(&own.service).await.unwrap();
	kept().await.xpect_eq(0);
	files_hold(dir.path(), "plant").xpect_false();
	// one asleep since is told where they went, by the host they left too
	laptop
		.put(NOTE, value!({ "title": "water", "done": false }))
		.await;
	laptop.sync().await;
	phone.sync().await;
	let plant = value!({ "title": "water", "done": false });
	phone.held(NOTE).await.xpect_eq(Some(plant.clone()));
	// and back again, nothing of the first time in its way, nor a device still
	// telling of it as they are about to
	let sync = laptop.runtime();
	sync.ask_host(&host.service, Some(TRIAL)).await.unwrap();
	let moved = sync.settle().await.unwrap().term.xsome();
	sync.host(Some(&host.service), HostOp::End { moved })
		.await
		.unwrap()
		.unwrap()
		.account
		.xpect_some();
	sync.move_to(&host.service).await.unwrap();
	phone.sync().await;
	phone.held(NOTE).await.xpect_eq(Some(plant));
	kept().await.xpect_eq(1);
}

/// Records moved between native runtimes, and back from their copy.
#[beet_core::test(timeout_ms = 120_000)]
async fn native_runtimes_hand_them_over() {
	let served = ServedPds::spawn().await;
	let [ada, _] = people(&served).await;
	let [(_own_dir, own), (_other_dir, other)] =
		[runtime_of(&served).await, runtime_of(&served).await];
	moving_suite(&served.url, &ada, &own.service, &other.service).await;
}

/// A runtime of its own for people of `served`, with where its files are.
async fn runtime_of(served: &ServedPds) -> (TempDir, ServedRuntime) {
	let dir = TempDir::new_ws().unwrap();
	let runtime = ServedRuntime::spawn(
		document("notes"),
		&BlobStore::temp(),
		&dir,
		served.plc.resolver(),
	)
	.await;
	(dir, runtime)
}

/// A person whose account moves to another PDS signs in there once, and their
/// records are where they were: with the runtime they moved them to, their
/// copy gone along.
#[beet_core::test(timeout_ms = 120_000)]
async fn a_pds_move_keeps_the_runtime() {
	let served = ServedPds::spawn().await;
	let next = ServedPds::spawn_with(served.plc.clone(), |_, _| {}).await;
	let (_own_dir, own) = runtime_of(&served).await;
	let (_other_dir, other) = runtime_of(&served).await;
	let did = Did::parse(&served.verb("account/create/ada.pds.example").await)
		.unwrap();
	let sign_in = async |served: &ServedPds| {
		let code = served.verb(&format!("account/code/{did}")).await;
		PdsSession::sign_in(&served.url, did.as_str(), &code)
			.await
			.unwrap()
			.with_resolver(served.plc.resolver())
	};
	let from = sign_in(&served).await;
	let laptop = Device::moving(&Pds::new(from.clone()), &own.service);
	let note = |title: &str| value!({ "title": title, "done": false });
	laptop.put(NOTE, note("plant")).await;
	laptop.sync().await;
	let active = laptop.runtime().move_to(&other.service).await.unwrap();
	laptop.sync().await;
	laptop.runtime().copy_due().await.unwrap();

	let moving = AccountMove::begin(&from, &next.url, &MoveArrival {
		handle: "ada-there.pds.example".into(),
		..default()
	})
	.await
	.unwrap();
	moving.carry().await.unwrap();
	let code = served
		.verb(&format!("account/code/{did}?for=identity"))
		.await;
	moving.switch(&code).await.unwrap();

	let there = Pds::new(sign_in(&next).await);
	let laptop = laptop.through(&there, &own.service);
	laptop.runtime().settle().await.unwrap().xpect_eq(active);
	laptop.sync().await.is_quiet().xpect_true();
	laptop.put(NOTE, note("water")).await;
	laptop.sync().await.pushed.len().xpect_eq(1);
	let tablet = Device::moving(&there, &own.service);
	tablet.sync().await;
	tablet.held(NOTE).await.xpect_eq(Some(note("water")));
	nothing_is_public(&next.url, &there).await;
}

/// A runtime started again over its files holds every record, and a device
/// carries on from where it was; another package over the same files holds
/// none of them, for the same account.
#[beet_core::test(timeout_ms = 120_000)]
async fn a_restart_loses_nothing_and_another_package_reads_nothing() {
	let served = ServedPds::spawn().await;
	let [ada, _] = people(&served).await;
	let (dir, store) = (TempDir::new_ws().unwrap(), BlobStore::temp());
	let resolver = served.plc.resolver();
	let first =
		ServedRuntime::spawn(document("notes"), &store, &dir, resolver.clone())
			.await;
	let laptop = Device::new(&ada, &first.service);
	let note = |title: &str| value!({ "title": title, "done": false });
	laptop.put(NOTE, note("plant")).await;
	laptop.sync().await.pushed.len().xpect_eq(1);
	first.stop().await;

	let again =
		ServedRuntime::spawn(document("notes"), &store, &dir, resolver.clone())
			.await;
	let laptop = laptop.through(&ada, &again.service);
	laptop.sync().await.is_quiet().xpect_true();
	laptop.put(NOTE, note("water")).await;
	laptop.sync().await.pushed.len().xpect_eq(1);
	let phone = Device::new(&ada, &again.service);
	phone.sync().await.pulled.len().xpect_eq(1);
	phone.held(NOTE).await.xpect_eq(Some(note("water")));

	let other = ServedRuntime::spawn(
		document("journal"),
		&BlobStore::temp(),
		&dir,
		resolver,
	)
	.await;
	// a host is asked for the package a device has, and no other's
	Device::new(&ada, &other.service)
		.records
		.sync_runtime()
		.await
		.unwrap_err()
		.to_string()
		.xpect_contains("keeps records for the package");
	let other = Device::of("journal", &ada, &other.service);
	other.sync().await.is_quiet().xpect_true();
	other.put(NOTE, note("write")).await;
	other.sync().await.pushed.len().xpect_eq(1);
	phone.sync().await.is_quiet().xpect_true();
}

/// The document of the package whose runtime works while its users' devices are
/// off, answering what the vendor at `vendor` posts.
pub(super) fn background_document(vendor: &str) -> String {
	document("notes").replace(
		"</Router>",
		&format!(
			r#"{}<Route path="{HOOK}" {{(CallbackTestAnswer, CallbackTestGate{{url:"{vendor}"}})}}/>
</Router>"#,
			include_str!("../../tests/fixtures/runtime_background.bsx")
		),
	)
}

/// Where a vendor posts to the package's site.
const HOOK: &str = "hooks/whatsapp";
const REMIND: Nsid = nsid!("org.beet.beetmania.remind");
/// Later than any test ends.
const LATER: Duration = Duration::from_hours(1);
/// The accounts' own tokens of the vendor.
const TOKENS: [&str; 2] = ["EAAG-ada-of-the-garden", "EAAG-ben-of-the-orchard"];

impl Device {
	/// The titles of the notes held here, each with whether it is done.
	async fn notes(&self) -> Vec<(String, bool)> {
		let mut notes = self
			.records
			.list(&NOTE)
			.await
			.unwrap()
			.into_iter()
			.map(|(_, note)| {
				let note = note.unwrap();
				(
					note["title"].as_str().unwrap().to_string(),
					note["done"].as_bool().unwrap(),
				)
			})
			.collect::<Vec<_>>();
		notes.sort();
		notes
	}

	async fn background(&self, ask: BackgroundOp) -> BackgroundStanding {
		self.runtime().background(ask).await.unwrap()
	}

	/// Agree, at the PDS `pds`, to what the runtime at `url` does while the
	/// devices of `account` are off, answering the address they are sent back
	/// to.
	async fn agree(&self, pds: &str, account: &Pds, back: &str) -> String {
		let consent = self
			.background(BackgroundOp::Begin {
				back: Some(back.into()),
			})
			.await
			.consent
			.unwrap();
		consent_to(&consent, pds, account).await.unwrap()
	}

	/// Have the runtime keep a note in `wait`, in place of any it was asked
	/// for and has yet to.
	async fn remind(&self, wait: Duration) -> Result {
		let millis = wait.as_millis() as u64;
		self.records
			.call_runtime(&REMIND, &value!({ "millis": millis }))
			.await?
			.into_result()
			.await?;
		OK
	}

	/// Every change the runtime at `service` answers a runtime taking over
	/// with, as it came.
	async fn read_part(&self, account: &Pds, service: &str) -> String {
		let package =
			PackageAddress::parse("@did:web:localhost/notes").unwrap();
		let reply = RecordsClient::through(account.clone(), service)
			.of_package(&package)
			.unwrap()
			.manage_runtime(&RuntimeOp::Read(0))
			.await
			.unwrap();
		String::from_utf8(MediaType::Json.serialize(&reply).unwrap()).unwrap()
	}

	/// Sync until the note `title` is here.
	async fn sync_until(&self, title: &str) {
		for _ in 0..200 {
			self.sync().await;
			if self.notes().await.iter().any(|(held, _)| held == title) {
				return;
			}
			time_ext::sleep_millis(50).await;
		}
		panic!("`{title}` never came: {:?}", self.notes().await);
	}
}

/// Agree as `account` at the page `consent` of the PDS at `pds`, answering the
/// address they are sent back to, `None` where they are told it is done.
async fn consent_to(consent: &str, pds: &str, account: &Pds) -> Option<String> {
	consent.starts_with(pds).xpect_true();
	let landing = match pds == pds_peers::PEER {
		true => pds_peers::approve(consent, account).await.to_string(),
		false => approve(consent, pds, account).await,
	};
	let landed = Request::get(landing)
		.with_redirects(Redirects::None)
		.send()
		.await
		.unwrap();
	let back = landed
		.headers()
		.first_raw("location")
		.map(ToString::to_string);
	landed.status().xpect_eq(match back {
		Some(_) => StatusCode::TEMPORARY_REDIRECT,
		None => StatusCode::OK,
	});
	back
}

/// Agree as `account` at the page `consent` of beet's PDS at `pds`, answering
/// where it sends them back to.
async fn approve(consent: &str, pds: &str, account: &Pds) -> String {
	let request = Url::parse(consent)
		.unwrap()
		.get_param("request_uri")
		.unwrap()
		.to_string();
	Request::post(format!("{pds}/pds/app/approve"))
		.with_param("account", account.did().as_str())
		.with_param("request", &request)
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

/// An account signed in to the PDS `from` leaves it, by `go`, for the one `to`:
/// the runtime at `service` keeps its records still, and works for it again
/// once let at the new one.
pub(super) async fn leaving_suite(
	service: &str,
	(from_url, from): (&str, &Pds),
	(to_url, to): (&str, &Pds),
	go: impl AsyncFnOnce(),
) {
	let laptop = Device::moving(from, service);
	let note = |title: &str| value!({ "title": title, "done": false });
	laptop.put(NOTE, note("plant")).await;
	laptop.sync().await;
	laptop.agree(from_url, from, "/").await;
	laptop.runtime().copy_due().await.unwrap();

	go().await;
	let laptop = laptop.through(to, service);
	laptop.sync().await;
	// what they agreed to stands until this runtime next asks the one they left
	laptop
		.background(BackgroundOp::Describe)
		.await
		.agreed
		.xpect_some();
	laptop.agree(to_url, to, "/").await;
	laptop
		.background(BackgroundOp::Describe)
		.await
		.agreed
		.unwrap()
		.is_unconfirmed
		.xpect_false();
	laptop.put(NOTE, note("water")).await;
	laptop.sync().await.pushed.len().xpect_eq(1);
	laptop.runtime().copy_due().await.unwrap();
	let tablet = Device::moving(to, service);
	tablet.sync().await;
	tablet.held(NOTE).await.xpect_eq(Some(note("water")));
}

/// What every runtime does for two people while every device of theirs is off,
/// at the records service `service` over `url`, signed in to the PDS at `pds`:
/// nothing until they agree there, then a message of `vendor`'s answered once
/// however often it is sent and seen as a device wakes, a timer run, neither
/// for anyone but whose it is, and nothing again once either takes it back.
pub(super) async fn background_suite(
	url: &str,
	service: &str,
	pds: &str,
	vendor: &MockVendor,
	[ada, ben]: [&Pds; 2],
) {
	let hook = format!("{url}/{HOOK}");
	let tell = async |messages: &[(&str, &str, &str)]| {
		MockVendor::tell(&hook, messages).await
	};
	vendor.give(TOKENS[0], "100");
	vendor.give(TOKENS[1], "200");
	let laptop = Device::moving(ada, service);
	let other = Device::moving(ben, service);
	// whether the runtime has a timer to run, as one taking over is told
	let is_waiting = async |device: &Device| {
		let part = device.read_part(ada, service).await;
		part.contains(REMIND.as_str())
	};
	laptop
		.put(NOTE, value!({ "title": "plant", "done": false }))
		.await;
	laptop.sync().await;
	other.sync().await;

	// nothing before they agree, whoever asks
	let told = laptop.background(BackgroundOp::Describe).await;
	told.reason
		.as_deref()
		.xpect_eq(Some("Answers your guests while your phone is off"));
	told.agreed.xpect_none();
	let connect = |token: &str| BackgroundOp::Connect {
		vendor: CallbackTestGate::VENDOR.into(),
		token: VendorToken::new(token),
	};
	for refused in [
		laptop.remind(Duration::ZERO).await.unwrap_err(),
		laptop
			.runtime()
			.background(connect(TOKENS[0]))
			.await
			.unwrap_err(),
	] {
		refused
			.to_string()
			.xpect_contains("has not let the package work");
	}
	tell(&[("100", "m0", "too soon")])
		.await
		.xpect_eq(StatusCode::OK);

	// they agree at their own PDS, and connect what is theirs
	for (device, account, token) in
		[(&laptop, ada, TOKENS[0]), (&other, ben, TOKENS[1])]
	{
		let back = device.agree(pds, account, "/settings").await;
		back.ends_with("/settings").xpect_true();
		device
			.runtime()
			.background(connect("no token of the vendor's"))
			.await
			.unwrap_err();
		let told = device.background(connect(token)).await;
		told.vendors
			.xpect_eq(vec![SmolStr::from(CallbackTestGate::VENDOR)]);
		let agreed = told.agreed.unwrap();
		Some(agreed.reason).xpect_eq(told.reason);
		agreed.is_unconfirmed.xpect_false();
	}

	// the vendor alone is answered
	Request::get(&hook)
		.with_param("hub.mode", "subscribe")
		.with_param("hub.verify_token", CallbackTestGate::VERIFY)
		.with_param("hub.challenge", "1158201444")
		.send()
		.await
		.unwrap()
		.text()
		.await
		.unwrap()
		.xpect_eq("1158201444");
	let forged = MediaType::Json
		.serialize(&MockVendor::body(&[("100", "m0", "forged")]))
		.unwrap();
	MockVendor::post(&hook, forged, "sha256=00")
		.await
		.xpect_eq(StatusCode::UNAUTHORIZED);
	// nor is a timer's action or the runtime's own anyone's to run
	Request::post(format!("{url}/{}", BackgroundAccount::COPY))
		.send()
		.await
		.unwrap()
		.status()
		.is_success()
		.xpect_false();

	// every device off: each message answered once, however it is sent
	let first = [
		("100", "m1", "is the garden open"),
		("200", "m1", "are there plums"),
		("999", "m1", "nobody's"),
	];
	let (once, again) =
		futures_lite::future::zip(tell(&first), tell(&first)).await;
	(once, again).xpect_eq((StatusCode::OK, StatusCode::OK));
	tell(&first).await.xpect_eq(StatusCode::OK);
	vendor
		.sent("100")
		.xpect_eq(vec!["Got: is the garden open".to_string()]);
	vendor
		.sent("200")
		.xpect_eq(vec!["Got: are there plums".to_string()]);
	// one the vendor refuses is asked for again, and answered then
	vendor.fail_next(StatusCode::TOO_MANY_REQUESTS, false);
	let second = [("100", "m2", "and on sunday")];
	tell(&second)
		.await
		.xpect_eq(StatusCode::SERVICE_UNAVAILABLE);
	tell(&second).await.xpect_eq(StatusCode::OK);
	// nor does one saying it is gone take back what the account agreed to
	vendor.fail_next(StatusCode::GONE, false);
	let gone = [("200", "m2", "and apples")];
	tell(&gone).await.xpect_eq(StatusCode::SERVICE_UNAVAILABLE);
	tell(&gone).await.xpect_eq(StatusCode::OK);
	vendor.sent("200").len().xpect_eq(2);
	// one nobody heard the end of is never sent twice, and said to be so
	vendor.fail_next(StatusCode::BAD_GATEWAY, true);
	let third = [("100", "m3", "with a dog")];
	tell(&third).await.xpect_eq(StatusCode::OK);
	tell(&third).await.xpect_eq(StatusCode::OK);
	vendor.sent("100").len().xpect_eq(3);

	// a device wakes to them, and no other person's does
	laptop.sync().await;
	let mut seen = vec![
		("and on sunday".to_string(), true),
		("is the garden open".to_string(), true),
		("plant".to_string(), false),
		("with a dog".to_string(), false),
	];
	laptop.notes().await.xpect_eq(seen.clone());
	other.sync().await;
	other.notes().await.xpect_eq(vec![
		("and apples".to_string(), true),
		("are there plums".to_string(), true),
	]);

	// a timer waits until it is due, longer than any test takes
	laptop.remind(LATER).await.unwrap();
	is_waiting(&laptop).await.xpect_true();
	laptop.sync().await;
	laptop.notes().await.xpect_eq(seen.clone());
	// and runs then with no device asking for it
	laptop.remind(Duration::from_millis(100)).await.unwrap();
	laptop.sync_until("reminded").await;
	is_waiting(&laptop).await.xpect_false();
	seen.insert(3, ("reminded".to_string(), true));
	laptop.notes().await.xpect_eq(seen.clone());

	// the token is nowhere the account's records go
	for (account, device) in [(ada, &laptop), (ben, &other)] {
		let part = device.read_part(account, service).await;
		for token in TOKENS {
			part.contains(token).xpect_false();
		}
	}

	// taken back by one before its next timer is due, and still agreed to by
	// the other
	laptop.remind(LATER).await.unwrap();
	let told = laptop.background(BackgroundOp::Stop).await;
	told.agreed.xpect_none();
	told.vendors.xpect_empty();
	is_waiting(&laptop).await.xpect_false();
	tell(&[("100", "m4", "too late"), ("200", "m4", "and pears")])
		.await
		.xpect_eq(StatusCode::OK);
	laptop.sync().await;
	laptop.notes().await.xpect_eq(seen);
	other.sync_until("and pears").await;
	vendor.sent("200").len().xpect_eq(3);
	vendor.sent("100").len().xpect_eq(3);
	laptop
		.remind(Duration::ZERO)
		.await
		.unwrap_err()
		.to_string()
		.xpect_contains("has not let the package work");

	// all this runtime keeps for one is gone, their account and the rest not
	other.runtime().erase().await.unwrap().xpect_empty();
	other.notes().await.xpect_empty();
	other
		.background(BackgroundOp::Describe)
		.await
		.agreed
		.xpect_none();
	tell(&[("200", "m5", "anyone there")])
		.await
		.xpect_eq(StatusCode::OK);
	other.sync().await;
	other.notes().await.xpect_empty();
	vendor.sent("200").len().xpect_eq(3);
	laptop.sync().await.is_quiet().xpect_true();
}

/// A native runtime works for its users while their devices are off.
#[beet_core::test(timeout_ms = 120_000)]
async fn a_native_runtime_works_while_devices_are_off() {
	let served = ServedPds::spawn().await;
	let [ada, ben] = people(&served).await;
	let vendor = MockVendor::spawn(0);
	let dir = TempDir::new_ws().unwrap();
	let bucket = BlobStore::temp();
	let runtime = ServedRuntime::spawn_kept(
		background_document(&vendor.url),
		&BlobStore::temp(),
		&dir,
		served.plc.resolver(),
		Some(bucket.clone()),
	)
	.await;
	runtime.listen().await;
	background_suite(&runtime.url, &runtime.service, &served.url, &vendor, [
		&ada, &ben,
	])
	.await;
	// nor in what the runtime wrote, whoever takes its disk
	for token in TOKENS {
		files_hold(dir.path(), token).xpect_false();
	}
	files_hold(dir.path(), "is the garden open").xpect_true();
	// nor in the bucket keeping it, which holds nothing of one erased
	runtime.partition(ada.did()).await.kept().await.unwrap();
	let blobs = bucket.get_all().await.unwrap();
	let is_kept = |text: &str| {
		blobs.iter().any(|(_, blob)| {
			blob.windows(text.len()).any(|held| held == text.as_bytes())
		})
	};
	is_kept("is the garden open").xpect_true();
	is_kept("are there plums").xpect_false();
	for token in TOKENS {
		is_kept(token).xpect_false();
	}
}

/// A page tells its user what is done while their devices are off, asks their
/// server to let it, and tells them of it as they return.
#[beet_core::test(timeout_ms = 120_000)]
async fn a_page_asks_its_user_to_let_it() {
	let served = ServedPds::spawn().await;
	let [ada, _] = people(&served).await;
	let document = format!(
		"{}{}</Router>",
		MOVING.trim_end_matches("</Router>"),
		include_str!("../../tests/fixtures/runtime_background.bsx")
	);
	let dir = TempDir::new_ws().unwrap();
	let runtime = ServedRuntime::spawn(
		document.clone(),
		&BlobStore::temp(),
		&dir,
		served.plc.resolver(),
	)
	.await;
	let ask = async |page: &mut World, is_let: bool| {
		let entity = list(page);
		let (event, outcome) = LetBackground::new(entity, is_let);
		page.entity_mut(entity).trigger(|_| event);
		settle(page).await;
		outcome.wait().await.unwrap()
	};
	let mut phone = open_page(&document, &runtime).await;
	sign_in(&mut phone, &ada).await;
	let told = kept(&mut phone).background.unwrap();
	told.reason
		.xpect_eq("Answers your guests while your phone is off");
	told.since.xpect_none();
	let consent = ask(&mut phone, true).await.unwrap();
	// what comes back from the server is what a page opened after is told
	consent_to(&consent, &served.url, &ada).await.xpect_none();
	let mut phone = open_page(&document, &runtime).await;
	sign_in(&mut phone, &ada).await;
	kept(&mut phone)
		.background
		.unwrap()
		.since
		.is_some()
		.xpect_true();
	ask(&mut phone, false).await.xpect_none();
	kept(&mut phone).background.unwrap().since.xpect_none();
}

/// A person whose devices are off, with a message come for them that no device
/// has seen: their server, runtime, a device of theirs and the vendor.
async fn answered_while_off()
-> (ServedPds, Pds, TempDir, ServedRuntime, Device, MockVendor) {
	let served = ServedPds::spawn().await;
	let [ada, _] = people(&served).await;
	let vendor = MockVendor::spawn(0);
	vendor.give(TOKENS[0], "100");
	let dir = TempDir::new_ws().unwrap();
	let runtime = ServedRuntime::spawn(
		background_document(&vendor.url),
		&BlobStore::temp(),
		&dir,
		served.plc.resolver(),
	)
	.await;
	runtime.listen().await;
	let laptop = Device::moving(&ada, &runtime.service);
	laptop.sync().await;
	laptop.agree(&served.url, &ada, "/").await;
	laptop
		.background(BackgroundOp::Connect {
			vendor: CallbackTestGate::VENDOR.into(),
			token: VendorToken::new(TOKENS[0]),
		})
		.await;
	runtime.hear("m1", "is the garden open").await;
	vendor.sent("100").len().xpect_eq(1);
	(served, ada, dir, runtime, laptop, vendor)
}

impl ServedRuntime {
	/// Told by the vendor of one message, `id`, to the number `100`.
	async fn hear(&self, id: &str, text: &str) {
		MockVendor::tell(&format!("{}/{HOOK}", self.url), &[("100", id, text)])
			.await
			.xpect_eq(StatusCode::OK);
	}
}

/// What came while every device was off is copied to the person's own server
/// by the runtime itself, so one lost before any device wakes loses nothing
/// the copy has.
#[beet_core::test(timeout_ms = 120_000)]
async fn a_runtime_copies_what_no_device_has_seen() {
	let (served, ada, _dir, runtime, laptop, _vendor) =
		answered_while_off().await;
	let space = UpstreamRecord::new(
		PackageAddress::parse("@did:web:localhost/notes").unwrap(),
	)
	.space_of(ada.did().clone())
	.unwrap();
	let copies = async || {
		ada.space(space.clone())
			.unwrap()
			.list::<RuntimeCopyRecord>()
			.await
			.unwrap()
			.len()
	};
	copies().await.xpect_eq(0);
	runtime.wake_now(ada.did()).await;
	for _ in 0..200 {
		if copies().await > 0 {
			break;
		}
		time_ext::sleep_millis(50).await;
	}
	runtime.set_down(true);
	let (_next_dir, next) = runtime_of(&served).await;
	laptop
		.runtime()
		.move_from_copy(&next.service)
		.await
		.unwrap();
	laptop.sync().await;
	laptop
		.notes()
		.await
		.xpect_eq(vec![("is the garden open".to_string(), true)]);
	// the one that is back learns it was left with no device to tell it
	runtime.set_down(false);
	runtime.hear("m2", "and on sunday").await;
	runtime.wake_now(ada.did()).await;
	for _ in 0..200 {
		let grants = runtime.partition(ada.did()).await;
		let grants = grants.table::<BackgroundGrant>();
		if grants.scan_all(default()).await.unwrap().is_empty() {
			break;
		}
		time_ext::sleep_millis(50).await;
	}
	runtime
		.partition(ada.did())
		.await
		.table::<BackgroundGrant>()
		.scan_all(default())
		.await
		.unwrap()
		.xpect_empty();
}

/// A vendor is answered in time for whoever is quick, one whose answer takes
/// longer being told of again and answered once all the same.
#[beet_core::test(timeout_ms = 120_000)]
async fn one_slow_holds_up_nobody() {
	let (served, _ada, _dir, runtime, _laptop, vendor) =
		answered_while_off().await;
	let cyd = person(&served, "cyd").await;
	vendor.give(TOKENS[1], "200");
	let other = Device::moving(&cyd, &runtime.service);
	other.sync().await;
	other.agree(&served.url, &cyd, "/").await;
	other
		.background(BackgroundOp::Connect {
			vendor: CallbackTestGate::VENDOR.into(),
			token: VendorToken::new(TOKENS[1]),
		})
		.await;
	let hook = format!("{}/{HOOK}", runtime.url);
	let both = [("100", "m2", "take your time"), ("200", "m2", "in a hurry")];
	vendor.hold(Some("100"));
	MockVendor::tell(&hook, &both)
		.await
		.xpect_eq(StatusCode::SERVICE_UNAVAILABLE);
	vendor.sent("200").len().xpect_eq(1);
	vendor.hold(None);
	MockVendor::tell(&hook, &both)
		.await
		.xpect_eq(StatusCode::OK);
	vendor.sent("100").len().xpect_eq(2);
	vendor.sent("200").len().xpect_eq(1);
}

/// A device that slept while the records went to another runtime and came back
/// takes back nothing its person agreed to since.
#[beet_core::test(timeout_ms = 120_000)]
async fn one_that_slept_through_a_move_stops_nothing() {
	let (served, ada, _dir, runtime, laptop, vendor) =
		answered_while_off().await;
	let phone = Device::moving(&ada, &runtime.service);
	phone.sync().await;
	let (_elsewhere_dir, elsewhere) = runtime_of(&served).await;
	for (service, term) in [(&elsewhere.service, 2), (&runtime.service, 3)] {
		laptop
			.runtime()
			.move_to(service)
			.await
			.unwrap()
			.term
			.xpect_eq(term);
		laptop.sync().await;
	}
	laptop.agree(&served.url, &ada, "/").await;
	laptop
		.background(BackgroundOp::Connect {
			vendor: CallbackTestGate::VENDOR.into(),
			token: VendorToken::new(TOKENS[0]),
		})
		.await;
	phone.sync().await;
	runtime.hear("m2", "still there").await;
	vendor.sent("100").len().xpect_eq(2);
}

/// Whoever `served`'s `did` let in is let in no more.
async fn taken_off(served: &ServedPds, did: &Did) {
	let entity = served
		.world
		.with(|world: &mut World| {
			world.query_filtered_once::<Entity, With<PdsService>>()[0]
		})
		.await;
	PdsService::host(&served.world.entity(entity))
		.await
		.unwrap()
		.end_sign_ins(did, None)
		.await
		.unwrap();
}

/// A refusal this runtime may have brought on itself, the answer to the refresh
/// before being lost, stops everything and drops nothing until the person lets
/// it in again, or a week has gone.
#[beet_core::test(timeout_ms = 120_000)]
async fn an_answer_lost_is_no_refusal() {
	let (served, ada, _dir, runtime, laptop, vendor) =
		answered_while_off().await;
	let grants = async || {
		runtime
			.partition(ada.did())
			.await
			.table::<BackgroundGrant>()
	};
	let secrets = async || {
		runtime
			.partition(ada.did())
			.await
			.scan_all(PartitionSecretStore::TABLE, default())
			.await
			.unwrap()
	};
	// the session refreshed, and what it was before still held
	let lose = async || {
		let before = secrets().await;
		runtime.an_hour_on(ada.did()).await;
		runtime.hear("m1", "is the garden open").await;
		secrets().await.xpect_not_eq(before.clone());
		let partition = runtime.partition(ada.did()).await;
		for row in before {
			partition
				.put(PartitionSecretStore::TABLE, row, Precondition::Any)
				.await
				.unwrap();
		}
		runtime.an_hour_on(ada.did()).await;
	};
	let hook = format!("{}/{HOOK}", runtime.url);
	let held = [("100", "m2", "and on sunday")];
	lose().await;
	MockVendor::tell(&hook, &held)
		.await
		.xpect_eq(StatusCode::SERVICE_UNAVAILABLE);
	vendor.sent("100").len().xpect_eq(1);
	// let in again, it goes on as it was
	let ada = served.sign_in(ada.did()).await;
	let laptop = laptop.through(&ada, &runtime.service);
	let told = laptop.background(BackgroundOp::Describe).await;
	told.agreed.unwrap().is_unconfirmed.xpect_true();
	told.vendors.len().xpect_eq(1);
	laptop.agree(&served.url, &ada, "/").await;
	runtime.hear("m2", "and on sunday").await;
	vendor.sent("100").len().xpect_eq(2);
	// nobody answering, all of it is dropped
	lose().await;
	runtime.later(ada.did(), Duration::from_hours(7 * 24)).await;
	runtime.hear("m3", "anyone there").await;
	vendor.sent("100").len().xpect_eq(2);
	grants().await.get_all().await.unwrap().xpect_empty();
	secrets().await.xpect_empty();
}

/// Taken off the list their own server keeps, the runtime is stopped by the
/// next it is asked to do past the hour, and holds nothing of theirs to act
/// by.
#[beet_core::test(timeout_ms = 120_000)]
async fn a_person_stops_it_at_their_own_server() {
	let (served, ada, _dir, runtime, laptop, vendor) =
		answered_while_off().await;
	taken_off(&served, ada.did()).await;
	runtime.hear("m2", "within the hour").await;
	vendor.sent("100").len().xpect_eq(2);
	runtime.an_hour_on(ada.did()).await;
	runtime.hear("m3", "past it").await;
	runtime.hear("m4", "and after").await;
	vendor.sent("100").len().xpect_eq(2);
	let own = runtime.partition(ada.did()).await;
	own.table::<BackgroundGrant>()
		.scan_all(default())
		.await
		.unwrap()
		.xpect_empty();
	own.table::<Wake>()
		.scan_all(default())
		.await
		.unwrap()
		.xpect_empty();
	// what came before is theirs still, once they sign in again
	drop(laptop);
	let code = served.verb(&format!("account/code/{}", ada.did())).await;
	let again = Pds::new(
		PdsSession::sign_in(&served.url, ada.did().as_str(), &code)
			.await
			.unwrap()
			.with_resolver(served.plc.resolver()),
	);
	let laptop = Device::moving(&again, &runtime.service);
	laptop.sync().await;
	laptop.notes().await.len().xpect_eq(2);
	let told = laptop.background(BackgroundOp::Describe).await;
	told.agreed.xpect_none();
	told.vendors.xpect_empty();
}

/// An account that went to another server took nothing back: what needs no
/// word of its server goes on, and its person is asked to let the runtime in
/// at the new one.
#[beet_core::test(timeout_ms = 120_000)]
async fn an_account_moved_is_worked_for_still() {
	let served = ServedPds::spawn().await;
	let next = ServedPds::spawn_with(served.plc.clone(), |_, _| {}).await;
	let vendor = MockVendor::spawn(0);
	vendor.give(TOKENS[0], "100");
	let dir = TempDir::new_ws().unwrap();
	let runtime = ServedRuntime::spawn(
		background_document(&vendor.url),
		&BlobStore::temp(),
		&dir,
		served.plc.resolver(),
	)
	.await;
	let did = Did::parse(&served.verb("account/create/ada.pds.example").await)
		.unwrap();
	let sign_in = async |served: &ServedPds| {
		let code = served.verb(&format!("account/code/{did}")).await;
		PdsSession::sign_in(&served.url, did.as_str(), &code)
			.await
			.unwrap()
			.with_resolver(served.plc.resolver())
	};
	let from = sign_in(&served).await;
	let there = Pds::new(from.clone());
	let laptop = Device::moving(&there, &runtime.service);
	laptop.sync().await;
	laptop.agree(&served.url, &there, "/").await;
	laptop
		.background(BackgroundOp::Connect {
			vendor: CallbackTestGate::VENDOR.into(),
			token: VendorToken::new(TOKENS[0]),
		})
		.await;

	let moving = AccountMove::begin(&from, &next.url, &MoveArrival {
		handle: "ada-there.pds.example".into(),
		..default()
	})
	.await
	.unwrap();
	moving.carry().await.unwrap();
	let code = served
		.verb(&format!("account/code/{did}?for=identity"))
		.await;
	moving.switch(&code).await.unwrap();
	runtime.an_hour_on(&did).await;
	runtime.hear("m1", "is the garden open").await;
	vendor.sent("100").len().xpect_eq(1);

	let there = Pds::new(sign_in(&next).await);
	let laptop = laptop.through(&there, &runtime.service);
	laptop.sync().await;
	laptop.notes().await.len().xpect_eq(1);
	let told = laptop.background(BackgroundOp::Describe).await;
	told.agreed.unwrap().is_unconfirmed.xpect_true();
	laptop.agree(&next.url, &there, "/").await;
	let told = laptop.background(BackgroundOp::Describe).await;
	told.agreed.unwrap().is_unconfirmed.xpect_false();
	told.vendors.len().xpect_eq(1);
}

/// Whether any file beneath `dir` holds `text`.
fn files_hold(dir: &AbsPath, text: &str) -> bool {
	ReadDir::files_recursive(dir)
		.unwrap()
		.into_iter()
		.any(|file| {
			fs_ext::read(file)
				.unwrap()
				.windows(text.len())
				.any(|part| part == text.as_bytes())
		})
}

/// The titles of the notes a page shows, sorted.
pub(super) fn titles(world: &mut World) -> Vec<String> {
	let mut titles = world
		.query_once::<(&RecordRow, &Record)>()
		.into_iter()
		.map(|(_, record)| record.value["title"].as_str().unwrap().to_string())
		.collect::<Vec<_>>();
	titles.sort();
	titles
}

pub(super) async fn settle(world: &mut World) {
	for _ in 0..4 {
		AsyncRunner::settle_async_tasks(world).await;
		world.update_local();
	}
}

/// The page at `runtime` opened by a browser of a visitor's on a device
/// holding nothing, its document `document`.
async fn open_page(document: &str, runtime: &ServedRuntime) -> World {
	open_page_at(document, &runtime.url, &runtime.service, |_| {}).await
}

/// [`open_page`] of the runtime served at `url`, its records service
/// `service`, `setup` run on the world before it opens.
pub(super) async fn open_page_at(
	document: &str,
	url: &str,
	service: &str,
	setup: impl FnOnce(&mut World),
) -> World {
	let mut world = (AsyncPlugin, RouterPlugin).into_world();
	setup(&mut world);
	world.insert_resource(
		OriginRecords::new(RecordsClient::http(format!("{url}/xrpc")).unwrap())
			.with_service(service),
	);
	// a browser holds no key of the package's
	let keyless = OnSpawn::new(|page| {
		let parent = page.id();
		page.world_scope(|world| {
			let key =
				world.spawn((ChildOf(parent), RuntimeKey::default())).id();
			world.entity_mut(key).insert(RuntimeKeyring::refusing(
				RuntimeKey::LABEL,
				"a browser",
			));
		});
	});
	test_package::load_own_files_as(
		&mut world,
		&[("main.bsx", document)],
		(Inert, PackageStore, keyless),
	)
	.await;
	settle(&mut world).await;
	world
}

/// The page signed in to by `account`.
pub(super) async fn sign_in(world: &mut World, account: &Pds) {
	let user = UserAccount {
		did: Some(account.did().clone()),
		..default()
	};
	world.global_mut().insert((user, account.clone()));
	world
		.global_mut()
		.trigger(|entity| UserAccountChanged { entity });
	settle(world).await;
}

/// The list of notes a page shows.
fn list(world: &mut World) -> Entity {
	world.query_once::<(Entity, &RecordRows)>()[0].0
}

async fn create(world: &mut World, title: &str) {
	let (entity, title) = (list(world), title.to_string());
	world.entity_mut(entity).trigger(|entity| CreateRecord {
		entity,
		collection: NOTE,
		value: value!({ "title": title, "done": false }),
		key: None,
	});
	settle(world).await;
}

async fn sync(world: &mut World) {
	let entity = list(world);
	let (event, outcome) = SyncSpace::new(entity);
	world.entity_mut(entity).trigger(|_| event);
	settle(world).await;
	outcome.wait().await.unwrap();
}

/// One page keeps its user's notes in their space or with its runtime by the
/// collection's declaration alone: what one device writes another shows,
/// whichever it is. Where the runtime keeps them a write reaches it with no
/// one asking, and a page opens with what the others wrote. What a visitor
/// wrote is the account's once they sign in.
#[beet_core::test(timeout_ms = 120_000)]
async fn one_page_keeps_them_either_way() {
	let served = ServedPds::spawn().await;
	let [ada, ben] = people(&served).await;
	for (kept, account) in [("space", &ada), ("runtime", &ben)] {
		let page = format!(
			r#"<Router>
	<Package name="notes" version="0.1.0"/>
	<Collection name="org.beet.beetmania.note" kept="{kept}" key="tid">
		<StringField name="title"/>
		<BoolField name="done"/>
	</Collection>
	<ul bx:for="$collection:org.beet.beetmania.note"><li>{{$record:title}}</li></ul>
	<InMemoryTableStore {{UserTableStore}}/>
	<PackageSpaceStore {{SyncTableStore}}/>
	<DurableObjectStore binding="TABLES" {{(PackageTableStore, RuntimeTableStore)}}/>
	<ServeRecords/>
</Router>"#
		);
		let (dir, store) = (TempDir::new_ws().unwrap(), BlobStore::temp());
		let runtime = ServedRuntime::spawn(
			page.clone(),
			&store,
			&dir,
			served.plc.resolver(),
		)
		.await;
		let mut phone = open_page(&page, &runtime).await;
		sign_in(&mut phone, account).await;
		create(&mut phone, "plant").await;
		let mut laptop = open_page(&page, &runtime).await;
		create(&mut laptop, "before they signed in").await;
		sign_in(&mut laptop, account).await;
		titles(&mut laptop).xpect_eq(match kept {
			"runtime" => vec!["before they signed in", "plant"],
			_ => vec!["before they signed in"],
		});
		sync(&mut phone).await;
		sync(&mut laptop).await;
		create(&mut laptop, "water").await;
		sync(&mut laptop).await;
		sync(&mut phone).await;
		for device in [&mut phone, &mut laptop] {
			titles(device).xpect_eq(vec![
				"before they signed in",
				"plant",
				"water",
			]);
		}
	}
}

/// What a page tells its user of where their records are.
fn kept(world: &mut World) -> KeptRecords {
	world.query_once::<&KeptRecords>()[0].clone()
}

/// Move the user's records to the runtime `to` from a page, the one keeping
/// them given up on where it `is_from_copy`.
async fn move_to(world: &mut World, to: &ServedRuntime, is_from_copy: bool) {
	let host = RecordsClient::host_of(&to.service).unwrap();
	ask_move(world, &host, is_from_copy).await.unwrap();
}

/// Ask from a page for the user's records to move to `host`, answering how it
/// went.
async fn ask_move(world: &mut World, host: &str, is_from_copy: bool) -> Result {
	let entity = list(world);
	let (event, outcome) = MoveUserRecords::new(entity, host, is_from_copy);
	world.entity_mut(entity).trigger(|_| event);
	settle(world).await;
	let outcome = outcome.wait().await;
	settle(world).await;
	outcome
}

/// A page listing the notes a package's runtime keeps for its user.
const MOVING: &str = r#"<Router>
	<Package name="notes" version="0.1.0"/>
	<Collection name="org.beet.beetmania.note" kept="runtime" key="tid">
		<StringField name="title"/>
		<BoolField name="done"/>
	</Collection>
	<ul bx:for="$collection:org.beet.beetmania.note"><li>{$record:title}</li></ul>
	<InMemoryTableStore {UserTableStore}/>
	<DurableObjectStore binding="TABLES" {(PackageTableStore, RuntimeTableStore)}/>
	<ServeRecords/>
</Router>"#;

/// Two runtimes serving [`MOVING`].
async fn moving_runtimes(served: &ServedPds) -> Vec<(TempDir, ServedRuntime)> {
	let mut runtimes = Vec::new();
	for _ in 0..2 {
		let dir = TempDir::new_ws().unwrap();
		let runtime = ServedRuntime::spawn(
			MOVING.to_string(),
			&BlobStore::temp(),
			&dir,
			served.plc.resolver(),
		)
		.await;
		runtimes.push((dir, runtime));
	}
	runtimes
}

/// A user moves their records from a page, and another of their devices opening
/// it shows them from where they went. What the runtime given up on had
/// changed since is offered to them, and taken in.
#[beet_core::test(timeout_ms = 120_000)]
async fn a_page_moves_its_users_records() {
	let served = ServedPds::spawn().await;
	let [ada, _] = people(&served).await;
	let page = MOVING;
	let runtimes = moving_runtimes(&served).await;
	let (own, other) = (&runtimes[0].1, &runtimes[1].1);
	let host =
		|runtime: &ServedRuntime| RecordsClient::host_of(&runtime.service);
	let mut phone = open_page(page, own).await;
	sign_in(&mut phone, &ada).await;
	create(&mut phone, "plant").await;
	let told = kept(&mut phone);
	told.keeper.xpect_eq(host(own));
	told.immovable.xpect_none();
	told.unreached.xpect_none();
	told.copied.is_some().xpect_true();
	move_to(&mut phone, other, false).await;
	kept(&mut phone).keeper.xpect_eq(host(other));
	create(&mut phone, "water").await;

	let mut laptop = open_page(page, own).await;
	sign_in(&mut laptop, &ada).await;
	titles(&mut laptop).xpect_eq(vec!["plant", "water"]);
	kept(&mut laptop).keeper.xpect_eq(host(other));

	// a change the copy has not got, by a device that never returns
	create(&mut laptop, "weed").await;
	drop(laptop);
	other.set_down(true);
	let refused = ask_move(&mut phone, &host(own).unwrap(), false)
		.await
		.unwrap_err();
	RuntimeUnreached::of(&refused).is_some().xpect_true();
	move_to(&mut phone, own, true).await;
	kept(&mut phone).keeper.xpect_eq(host(own));
	titles(&mut phone)
		.contains(&"weed".to_string())
		.xpect_false();
	phone.query_once::<&LateRecords>().is_empty().xpect_true();

	// asked about once the one given up on answers again
	other.set_down(false);
	drop(phone);
	let mut phone = open_page(page, own).await;
	sign_in(&mut phone, &ada).await;
	let asking = phone.query_once::<(Entity, &LateRecords)>()[0].0;
	phone
		.get::<LateRecords>(asking)
		.unwrap()
		.summary()
		.xpect_contains("\"weed\"");
	LateRecords::agree(&mut phone.commands().entity(asking));
	settle(&mut phone).await;
	titles(&mut phone).xpect_eq(vec!["plant", "water", "weed"]);
	phone.query_once::<&LateRecords>().is_empty().xpect_true();
}

/// A record too large for the runtime is said to be on its device alone.
#[beet_core::test(timeout_ms = 120_000)]
async fn a_page_says_a_record_is_too_large_to_send() {
	let served = ServedPds::spawn().await;
	let [ada, _] = people(&served).await;
	let runtimes = moving_runtimes(&served).await;
	let mut phone = open_page(MOVING, &runtimes[0].1).await;
	sign_in(&mut phone, &ada).await;
	let large = "x".repeat(RuntimeRecords::MAX_RECORD + 1);
	create(&mut phone, &large).await;
	kept(&mut phone).refused.len().xpect_eq(1);
}

/// A page whose runtime, of a release declaring a field otherwise, refuses the
/// one note its user made.
async fn refused_page() -> (World, (ServedPds, TempDir, ServedRuntime)) {
	let served = ServedPds::spawn().await;
	let [ada, _] = people(&served).await;
	let dir = TempDir::new_ws().unwrap();
	let runtime = ServedRuntime::spawn(
		MOVING.replace(
			"<BoolField name=\"done\"/>",
			"<StringField name=\"done\"/>",
		),
		&BlobStore::temp(),
		&dir,
		served.plc.resolver(),
	)
	.await;
	let mut phone = open_page(MOVING, &runtime).await;
	sign_in(&mut phone, &ada).await;
	create(&mut phone, "plant").await;
	kept(&mut phone).refused.len().xpect_eq(1);
	(phone, (served, dir, runtime))
}

/// A page goes on saying that a record is on its device alone for as long as
/// it is, though the syncs after the one it was refused in, a page's own and
/// one following another change, say nothing new of it.
#[beet_core::test(timeout_ms = 120_000)]
async fn a_page_goes_on_saying_what_is_on_its_device_alone() {
	let (mut phone, _served) = refused_page().await;
	for nudge in phone.query_once::<&RuntimeNudge>() {
		nudge.nudge();
	}
	settle(&mut phone).await;
	kept(&mut phone).refused.len().xpect_eq(1);
	// refused as the first was, so there are two
	create(&mut phone, "water").await;
	kept(&mut phone).refused.len().xpect_eq(2);
	// and one deleted is on no device
	let row = phone.query_filtered_once::<Entity, With<RecordRow>>()[0];
	phone
		.entity_mut(row)
		.trigger(|entity| DeleteRecord { entity });
	settle(&mut phone).await;
	kept(&mut phone).refused.len().xpect_eq(1);
}

/// Asking for a sync is answered with what is on the device alone, refused
/// before it was asked for as much as in it.
#[beet_core::test(timeout_ms = 120_000)]
async fn a_sync_asked_for_says_what_is_on_its_device_alone() {
	let (mut phone, _served) = refused_page().await;
	let entity = list(&mut phone);
	let (event, outcome) = SyncSpace::new(entity);
	phone.entity_mut(entity).trigger(|_| event);
	settle(&mut phone).await;
	outcome
		.wait()
		.await
		.unwrap_err()
		.to_string()
		.xpect_contains("were not synced");
}

/// A user has the copy at their account removed from a page and no other made,
/// by any device of theirs, and has them copied again.
#[beet_core::test(timeout_ms = 120_000)]
async fn a_page_keeps_no_copy() {
	let served = ServedPds::spawn().await;
	let [ada, _] = people(&served).await;
	let runtimes = moving_runtimes(&served).await;
	let own = &runtimes[0].1;
	let mut phone = open_page(MOVING, own).await;
	sign_in(&mut phone, &ada).await;
	create(&mut phone, "plant").await;
	let ask = async |world: &mut World, is_copied: bool| {
		let entity = list(world);
		let (event, outcome) = CopyUserRecords::new(entity, is_copied);
		world.entity_mut(entity).trigger(|_| event);
		settle(world).await;
		outcome.wait().await.unwrap();
		settle(world).await;
	};
	kept(&mut phone).copied.is_some().xpect_true();
	ask(&mut phone, false).await;
	let told = kept(&mut phone);
	told.is_uncopied.xpect_true();
	told.copied.xpect_none();
	create(&mut phone, "water").await;
	let mut laptop = open_page(MOVING, own).await;
	sign_in(&mut laptop, &ada).await;
	titles(&mut laptop).xpect_eq(vec!["plant", "water"]);
	let told = kept(&mut laptop);
	told.is_uncopied.xpect_true();
	told.copied.xpect_none();
	ask(&mut laptop, true).await;
	let told = kept(&mut laptop);
	told.is_uncopied.xpect_false();
	told.copied.is_some().xpect_true();
}

/// A page whose sign in lets it reach the package's own runtime alone is told
/// so as its user moves their records to another, one it could not is refused
/// before anything is asked for, and the next sign in asks for the other,
/// known before they are signed in.
#[beet_core::test(timeout_ms = 120_000)]
async fn a_page_says_to_sign_in_again() {
	let served = ServedPds::spawn().await;
	let did = served.verb("account/create/ada.pds.example").await;
	let code = served.verb(&format!("account/code/{did}")).await;
	let session = PdsSession::sign_in(&served.url, &did, &code)
		.await
		.unwrap()
		.with_resolver(served.plc.resolver());
	let runtimes = moving_runtimes(&served).await;
	let (own, other) = (&runtimes[0].1, &runtimes[1].1);
	// as a sign in on this device was granted
	let granted = async |phone: &mut World| {
		let router = phone.query_filtered_once::<Entity, With<Router>>()[0];
		let did = Did::parse(&did).unwrap();
		let entity = phone.resource::<AsyncWorld>().entity(router);
		let asked = phone
			.run_async_local_then(async move |_| {
				SignInScope::of(&entity, Some(&did)).await
			})
			.await
			.unwrap();
		Pds::new(session.clone().with_granted(asked))
	};
	let mut phone = open_page(MOVING, own).await;
	let homepage = Url::parse(&own.url).unwrap();
	phone.resource_mut::<RuntimeConfig>().homepage = Some(homepage);
	let account = granted(&mut phone).await;
	account.proxies(&own.service).xpect_true();
	account.proxies(&other.service).xpect_false();
	sign_in(&mut phone, &account).await;
	create(&mut phone, "plant").await;

	for (host, refusal) in [
		("not a host", "is no address of a site"),
		// a PDS keeps no package's records
		(
			served.url.trim_start_matches("http://"),
			"answers as no `#beet_records`",
		),
	] {
		ask_move(&mut phone, host, false)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains(refusal);
		kept(&mut phone).ungranted_host.xpect_none();
	}
	let host = RecordsClient::host_of(&other.service).unwrap();
	let refused = ask_move(&mut phone, &host, false).await.unwrap_err();
	ServiceUngranted::of(&refused).is_some().xpect_true();
	let told = kept(&mut phone);
	told.ungranted_host.xpect_eq(Some(host.clone()));
	told.unreached.xpect_none();
	told.keeper.xpect_eq(RecordsClient::host_of(&own.service));

	// signed out, as a page sent back from the user's server is
	phone.global_mut().insert(UserAccount::default());
	phone.global_mut().remove::<Pds>();
	phone
		.global_mut()
		.trigger(|entity| UserAccountChanged { entity });
	settle(&mut phone).await;
	phone.query_once::<&KeptRecords>().is_empty().xpect_true();
	let account = granted(&mut phone).await;
	account.proxies(&other.service).xpect_true();
	sign_in(&mut phone, &account).await;
	// asked for nothing more, whether they go on with the move or not
	let told = kept(&mut phone);
	told.ungranted_host.xpect_none();
	told.keeper.xpect_eq(RecordsClient::host_of(&own.service));
	ask_move(&mut phone, &host, false).await.unwrap();
	let told = kept(&mut phone);
	told.keeper.xpect_eq(Some(host));
	told.ungranted_host.xpect_none();
	titles(&mut phone).xpect_eq(vec!["plant"]);

	// a new device, which no one told where they went, says so and asks no
	// other for them
	let mut tablet = open_page(MOVING, own).await;
	let homepage = Url::parse(&own.url).unwrap();
	tablet.resource_mut::<RuntimeConfig>().homepage = Some(homepage);
	let account = granted(&mut tablet).await;
	account.proxies(&other.service).xpect_false();
	sign_in(&mut tablet, &account).await;
	let host = RecordsClient::host_of(&other.service);
	let told = kept(&mut tablet);
	told.ungranted_host.xpect_eq(host.clone());
	told.keeper.xpect_eq(host);
	told.synced.xpect_none();
	titles(&mut tablet).xpect_empty();
	let account = granted(&mut tablet).await;
	sign_in(&mut tablet, &account).await;
	titles(&mut tablet).xpect_eq(vec!["plant"]);
	kept(&mut tablet).ungranted_host.xpect_none();
}

/// A user signed in for what a page asks, and nothing beside, keeps their
/// records with its runtime and a copy of them at their own server.
#[beet_core::test(timeout_ms = 120_000)]
async fn a_pages_own_sign_in_makes_the_copy() {
	let served = ServedPds::spawn().await;
	let did = Did::parse(&served.verb("account/create/ada.pds.example").await)
		.unwrap();
	let (_dir, own) = runtime_of(&served).await;
	let mut phone = open_page(MOVING, &own).await;
	let homepage = Url::parse(&own.url).unwrap();
	phone.resource_mut::<RuntimeConfig>().homepage = Some(homepage);
	let router = phone.query_filtered_once::<Entity, With<Router>>()[0];
	let scope = phone
		.with_state::<SignInScope, _>(|scope| scope.get(router))
		.unwrap();
	let account = served.sign_in_for(&did, &scope).await;
	account.proxies(&own.service).xpect_true();
	sign_in(&mut phone, &account).await;
	create(&mut phone, "plant").await;
	let told = kept(&mut phone);
	told.uncopied.xpect_none();
	told.copied.is_some().xpect_true();
}

/// A page whose records are kept in its user's space alone says nothing they
/// change is saved, where the account's host keeps no space.
#[beet_core::test(timeout_ms = 120_000)]
async fn a_page_says_when_nothing_is_saved() {
	let served = ServedPds::spawn().await;
	let did = served.verb("account/create/ada.pds.example").await;
	let code = served.verb(&format!("account/code/{did}")).await;
	let account = PdsSession::sign_in(&served.url, &did, &code)
		.await
		.unwrap()
		.with_resolver(served.plc.resolver())
		.with_granted("atproto");
	for (stores, said) in [
		(
			"<PackageSpaceStore {UserTableStore}/>",
			UserAccount::NO_STORE,
		),
		(
			"<InMemoryTableStore {UserTableStore}/>
			<PackageSpaceStore {SyncTableStore}/>",
			UserAccount::NO_SPACE,
		),
	] {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let page = format!(
			r#"<Router><Package name="notes" version="0.1.0"/>{stores}</Router>"#
		);
		test_package::load_own_files(&mut world, &[("main.bsx", &page)]).await;
		settle(&mut world).await;
		sign_in(&mut world, &Pds::new(account.clone())).await;
		world
			.global_mut()
			.get::<UserAccount>()
			.unwrap()
			.lacks
			.as_deref()
			.xpect_eq(Some(said));
	}
}

/// A local terminal of a package designating no tables for its users keeps
/// their notes on its device and brings them together with the runtime all the
/// same, once they sign in: a write reaches it with no one asking, and what
/// another device wrote is there as the package is next opened.
#[beet_core::test(timeout_ms = 120_000)]
async fn a_local_terminal_reaches_the_runtime() {
	let served = ServedPds::spawn().await;
	let [ada, _] = people(&served).await;
	let page = r#"<Router>
	<Package name="notes" version="0.1.0"/>
	<Collection name="org.beet.beetmania.note" kept="runtime" key="tid">
		<StringField name="title"/>
		<BoolField name="done"/>
	</Collection>
	<ul bx:for="$collection:org.beet.beetmania.note"><li>{$record:title}</li></ul>
	<DurableObjectStore binding="TABLES" {(PackageTableStore, RuntimeTableStore)}/>
	<ServeRecords/>
</Router>"#;
	let (dir, store) = (TempDir::new_ws().unwrap(), BlobStore::temp());
	let runtime =
		ServedRuntime::spawn(page.into(), &store, &dir, served.plc.resolver())
			.await;
	let open = async |folders: &BlobStore| {
		let mut world = open_page(page, &runtime).await;
		world
			.global_mut()
			.insert(DeviceSpaces::new(folders.clone()));
		settle(&mut world).await;
		sign_in(&mut world, &ada).await;
		world
	};
	let phone = Device::new(&ada, &runtime.service);
	let folders = BlobStore::temp();
	let mut terminal = open(&folders).await;
	create(&mut terminal, "plant").await;
	let clock = OwnClock::start();
	while phone.sync().await.pulled.is_empty() {
		clock.elapsed().xpect_less_than(Duration::from_secs(20));
		settle(&mut terminal).await;
	}
	drop(terminal);

	phone
		.put(NOTE, value!({ "title": "water", "done": false }))
		.await;
	phone.sync().await.pushed.len().xpect_eq(1);
	let mut terminal = open(&folders).await;
	let clock = OwnClock::start();
	while titles(&mut terminal) != ["plant", "water"] {
		clock.elapsed().xpect_less_than(Duration::from_secs(20));
		settle(&mut terminal).await;
	}
}
