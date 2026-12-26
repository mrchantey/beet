//! Records a package's runtime keeps for its users: one suite over every
//! runtime keeping them, a native one here and a Worker's Durable Objects in
//! `pds_worker`, called by accounts of beet's PDS and, in `pds_peers`, of
//! Bluesky's.
use crate::prelude::*;
use crate::testing::ServedPds;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_scene::prelude::*;
use bevy::tasks::futures_lite;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;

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

/// A native runtime of the suite's package served over http, its users'
/// records in SQLite files beneath a directory.
pub(super) struct ServedRuntime {
	/// Its records service, which an account's PDS proxies a call to.
	pub service: SmolStr,
	/// Where it is served.
	pub url: String,
	/// The world serving it.
	world: AsyncWorld,
	/// Whether it answers nobody.
	down: Arc<AtomicBool>,
}

impl ServedRuntime {
	/// One of the package `document` declares, its source in `store`, keeping its
	/// tables in `dir`, its callers' dids resolved by `resolver`.
	pub async fn spawn(
		document: String,
		store: &BlobStore,
		dir: &TempDir,
		resolver: DidResolver,
	) -> Self {
		store
			.insert(&fwd_path!("main.bsx"), document)
			.await
			.unwrap();
		let (send, recv) = std::sync::mpsc::channel();
		let (store, tables) = (store.clone(), dir.path().clone());
		std::thread::spawn(move || {
			let mut app = App::new();
			app.add_plugins((WakeRunnerPlugin::minimal(), RouterPlugin));
			let router = futures_lite::future::block_on(
				test_package::load_own(app.world_mut(), &store),
			);
			let world = app.world_mut();
			let declared = world
				.query_filtered::<Entity, With<DurableObjectStore>>()
				.single(world)
				.unwrap();
			world
				.entity_mut(declared)
				.insert(DurableObjectStore::new("TABLES").with_dir(tables));
			world.insert_resource(resolver);
			world.flush();
			let async_world = world.resource::<AsyncWorld>().clone();
			send.send((async_world, router)).ok();
			app.run();
		});
		let (world, router) = recv.recv().unwrap();
		let served = world.entity(router);
		let down = Arc::new(AtomicBool::new(false));
		let is_down = down.clone();
		let url = HttpServer::spawn_test(exchange_ext::handler_async(
			move |request: Request| {
				let served = served.clone();
				let is_down = is_down.load(Ordering::SeqCst);
				async move {
					match is_down {
						true => StatusCode::SERVICE_UNAVAILABLE.into_response(),
						false => served.exchange(request).await,
					}
				}
			},
		))
		.await
		// the name Bluesky's PDS asks this machine by without tls
		.replace("127.0.0.1", "localhost");
		let homepage = Url::parse(&url).unwrap();
		let service = RecordsClient::service(homepage.authority().unwrap());
		world
			.with(move |world: &mut World| {
				world.resource_mut::<RuntimeConfig>().homepage = Some(homepage);
			})
			.await;
		Self {
			service,
			url,
			world,
			down,
		}
	}

	/// Stop serving, as a runtime restarted elsewhere over its files was.
	/// Whether it answers nobody from here, as one out of reach.
	fn set_down(&self, is_down: bool) {
		self.down.store(is_down, Ordering::SeqCst);
	}

	async fn stop(self) {
		self.world
			.with(|world: &mut World| {
				world.write_message(AppExit::Success);
			})
			.await;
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
		.list::<SnapshotRecord>()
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
	for private in ["past the copy", "org.beet.snapshot", "org.beet.runtime"] {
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
		SnapshotRecord::COLLECTION,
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
	let mut people = Vec::new();
	for name in ["ada", "ben"] {
		let did = Did::parse(
			&served
				.verb(&format!("account/create/{name}.pds.example"))
				.await,
		)
		.unwrap();
		let code = served.verb(&format!("account/code/{did}")).await;
		people.push(Pds::new(
			PdsSession::sign_in(&served.url, did.as_str(), &code)
				.await
				.unwrap()
				.with_resolver(served.plc.resolver()),
		));
	}
	people.try_into().ok().unwrap()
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

/// The titles of the notes a page shows, sorted.
fn titles(world: &mut World) -> Vec<String> {
	let mut titles = world
		.query_once::<(&RecordRow, &Record)>()
		.into_iter()
		.map(|(_, record)| record.value["title"].as_str().unwrap().to_string())
		.collect::<Vec<_>>();
	titles.sort();
	titles
}

async fn settle(world: &mut World) {
	for _ in 0..4 {
		AsyncRunner::settle_async_tasks(world).await;
		world.update_local();
	}
}

/// The page at `runtime` opened by a browser of a visitor's on a device
/// holding nothing, its document `document`.
async fn open_page(document: &str, runtime: &ServedRuntime) -> World {
	let mut world = (AsyncPlugin, RouterPlugin).into_world();
	world.insert_resource(
		OriginRecords::new(
			RecordsClient::http(format!("{}/xrpc", runtime.url)).unwrap(),
		)
		.with_service(runtime.service.clone()),
	);
	let page =
		test_package::load_own_files(&mut world, &[("main.bsx", document)])
			.await;
	// a browser holds no key of the package's
	let key = world.spawn((ChildOf(page), RuntimeKey::default())).id();
	world
		.entity_mut(key)
		.insert(RuntimeKeyring::refusing(RuntimeKey::LABEL, "a browser"));
	settle(&mut world).await;
	world
}

/// The page signed in to by `account`.
async fn sign_in(world: &mut World, account: &Pds) {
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
	told.stays.xpect_none();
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
		kept(&mut phone).ungranted.xpect_none();
	}
	let host = RecordsClient::host_of(&other.service).unwrap();
	let refused = ask_move(&mut phone, &host, false).await.unwrap_err();
	ServiceUngranted::of(&refused).is_some().xpect_true();
	let told = kept(&mut phone);
	told.ungranted.xpect_eq(Some(host.clone()));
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
	told.ungranted.xpect_none();
	told.keeper.xpect_eq(RecordsClient::host_of(&own.service));
	ask_move(&mut phone, &host, false).await.unwrap();
	let told = kept(&mut phone);
	told.keeper.xpect_eq(Some(host));
	told.ungranted.xpect_none();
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
	told.ungranted.xpect_eq(host.clone());
	told.keeper.xpect_eq(host);
	told.synced.xpect_none();
	titles(&mut tablet).xpect_empty();
	let account = granted(&mut tablet).await;
	sign_in(&mut tablet, &account).await;
	titles(&mut tablet).xpect_eq(vec!["plant"]);
	kept(&mut tablet).ungranted.xpect_none();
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
