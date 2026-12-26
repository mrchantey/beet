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
		let url = HttpServer::spawn_test(exchange_ext::handler_async(
			move |request: Request| {
				let served = served.clone();
				async move { served.exchange(request).await }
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
		}
	}

	/// Stop serving, as a runtime restarted elsewhere over its files was.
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
	fn new(pds: &Pds, service: &str) -> Self {
		pds.proxies(service).xpect_true();
		Self {
			records: Records::user(TableStore::new(InMemoryTableStore::new()))
				.with_collections(&collections())
				.with_runtime(RecordsClient::through(pds.clone(), service)),
		}
	}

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
	let laptop = Device {
		records: laptop.records.with_runtime(RecordsClient::through(
			ada.clone(),
			again.service.clone(),
		)),
	};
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
	let other = Device::new(&ada, &other.service);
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
	let began = Instant::now();
	while phone.sync().await.pulled.is_empty() {
		began.elapsed().xpect_less_than(Duration::from_secs(20));
		settle(&mut terminal).await;
	}
	drop(terminal);

	phone
		.put(NOTE, value!({ "title": "water", "done": false }))
		.await;
	phone.sync().await.pushed.len().xpect_eq(1);
	let mut terminal = open(&folders).await;
	let began = Instant::now();
	while titles(&mut terminal) != ["plant", "water"] {
		began.elapsed().xpect_less_than(Duration::from_secs(20));
		settle(&mut terminal).await;
	}
}
