//! A PDS beet serves from a Worker, each account a Durable Object, under a
//! local `wrangler dev`. `just test-pds-worker` builds and starts it
//! (`tests/fixtures/pds_worker.bsx`) and runs these.
use super::others_changes_test;
use super::pds_peers;
use super::runtime_records_test;
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

fn notes() -> Nsid { nsid!("com.example.note") }

fn note(key: &str) -> Rkeyed<AtprotoValue> {
	Rkeyed::new(
		Rkey::parse(key).unwrap(),
		value!({ "text": key }).try_into().unwrap(),
	)
}

/// The Worker.
const WORKER: &str = "http://127.0.0.1:8787";
/// The Worker of a package's runtime (`tests/fixtures/runtime_worker.bsx`).
const RUNTIME: &str = "http://127.0.0.1:8788";
/// That of one keeping records for those that ask it to
/// (`tests/fixtures/hosting_worker.bsx`).
const HOST: &str = "http://127.0.0.1:8789";

/// An account begun at the Worker, and its person signed in there.
async fn worker_account(handle: &str) -> XrpcPds {
	let verb = async |verb: String| {
		Request::post(format!("{WORKER}/pds/{verb}"))
			.send()
			.await
			.unwrap()
			.into_result()
			.await
			.unwrap()
			.text()
			.await
			.unwrap()
	};
	let did = verb(format!("account/create/{handle}.pds.example")).await;
	let code = verb(format!("account/code/{did}")).await;
	PdsSession::sign_in(WORKER, &did, &code)
		.await
		.unwrap()
		.with_resolver(DidResolver {
			plc_directory: "http://localhost:2582".into(),
		})
}

/// A PDS in a Worker, each account a Durable Object, is one like any other.
#[beet_core::test(timeout_ms = 300_000)]
#[ignore = "needs the Worker `just test-pds-worker` starts"]
async fn conforms_in_a_worker() {
	let pds = Pds::new(worker_account("suite").await);
	pds_test::run(&pds).await;
	pds_test::run_groups(&pds).await;
}

/// An account's partition goes from its Durable Object to a SQLite file and
/// back by its rollup alone: whoever takes it up holds every row the last
/// kept, and where it was adds nothing to it after.
#[beet_core::test(timeout_ms = 120_000)]
#[ignore = "needs the Worker `just test-pds-worker` starts"]
async fn a_partition_leaves_its_object_and_returns() {
	let account = worker_account("mover").await;
	let did = PdsProvider::did(&account).clone();
	let pds = Pds::new(account);
	let write = async |key: &str| pds.put_record(&notes(), note(key)).await;
	write("in-its-object").await.unwrap();
	let object = TableStore::new(table_test::wrangler_dev("tables").await)
		.partition(did.as_str())
		.unwrap();
	object.kept().await.unwrap();
	// the same bucket, from this machine
	let native = TableRollup::new(
		TableStore::new(SqliteStore::memory("from-an-object")),
		BlobStore::new(HttpStore::new(format!("{WORKER}/archive"))),
	)
	.unwrap()
	.store()
	.partition(did.as_str())
	.unwrap();
	let report = TableVerify::new(object.clone(), native.clone())
		.run()
		.await
		.unwrap();
	assert!(report.agrees(), "{report:#?}");
	let mark = |key: &str| table_test::NamedRow::new(key, 1);
	native
		.table::<table_test::NamedRow>()
		.put(mark("from-sqlite"))
		.await
		.unwrap();
	native.kept().await.unwrap();
	// the object finds it is no longer its own as it next ships, calls
	// nothing kept and from then takes nothing
	object.kept().await.unwrap();
	write("lost").await.unwrap();
	object.kept().await.unwrap_err();
	write("refused").await.unwrap_err();
	object.take().await.unwrap();
	object
		.table::<table_test::NamedRow>()
		.get("from-sqlite")
		.await
		.unwrap()
		.xpect_some();
	write("home-again").await.unwrap();
	object.kept().await.unwrap();
	native
		.table::<table_test::NamedRow>()
		.put(mark("too-late"))
		.await
		.unwrap();
	native.kept().await.unwrap_err();
}

/// A package's runtime in a Worker keeps its users' records as a native one
/// does, an object for each account, one of Bluesky's PDS and one of
/// beet's in its own Worker.
#[beet_core::test(timeout_ms = 120_000)]
#[ignore = "needs the Worker `just test-pds-worker` starts"]
async fn a_runtime_keeps_records_in_objects() {
	runtime_records_test::suite(
		RUNTIME,
		&RecordsClient::service("localhost:8788"),
		&Pds::new(pds_peers::peer_account("object-keeper").await),
		&Pds::new(worker_account("keeper").await),
	)
	.await;
}

/// A runtime in a Worker works for its users while their devices are off, each
/// one's timers and messages in an object of their own.
#[beet_core::test(timeout_ms = 120_000)]
#[ignore = "needs the Worker `just test-pds-worker` starts"]
async fn a_runtime_works_in_objects_while_devices_are_off() {
	runtime_records_test::background_suite(
		RUNTIME,
		&RecordsClient::service("localhost:8788"),
		WORKER,
		// where `runtime_worker.bsx` looks for it
		&crate::prelude::callback_test::MockVendor::spawn(2586),
		[
			&Pds::new(worker_account("answering").await),
			&Pds::new(worker_account("orchard").await),
		],
	)
	.await;
}

/// A runtime in a Worker keeps records for those that ask it to, an account of
/// Bluesky's PDS and one of beet's, whoever runs it reaching its objects from
/// their own machine.
#[beet_core::test(timeout_ms = 120_000)]
#[ignore = "needs the Worker `just test-pds-worker` starts"]
async fn objects_are_kept_for_those_that_ask() {
	let store = BlobStore::temp();
	store
		.insert(
			&fwd_path!("main.bsx"),
			runtime_records_test::hosting_document(
				runtime_records_test::HOSTING_TERMS,
			),
		)
		.await
		.unwrap();
	let mut world = RouterPlugin::world();
	let entry = entry_build::load_entry_owned(
		&mut world,
		ResolvedEntry::source(store, fwd_path!("main.bsx")),
	)
	.await
	.unwrap();
	// its tables are the deployed ones, as an operator's are under remote
	// access
	let tables = table_test::wrangler_dev_mount(format!("{HOST}/tables")).await;
	let declared =
		world.query_filtered_once::<Entity, With<DurableObjectStore>>()[0];
	world.entity_mut(declared).insert(TableStore::new(tables));
	world
		.run_async_local_then(async move |world| {
			runtime_records_test::hosting_suite(
				&RecordsClient::service("localhost:8789"),
				&world.entity(entry),
				&Pds::new(pds_peers::peer_account("object-asker").await),
				&Pds::new(worker_account("asker").await),
			)
			.await;
		})
		.await;
}

/// An account's records go from a native runtime to one in a Worker and back
/// from their copy, and the other way about: calls enough, one after another,
/// to need the time on a machine kept busy.
#[beet_core::test(timeout_ms = 300_000)]
#[ignore = "needs the Worker `just test-pds-worker` starts"]
async fn records_move_to_objects_and_back() {
	let (dir, store) = (TempDir::new_ws().unwrap(), BlobStore::temp());
	let native = crate::testing::ServedRuntime::spawn(
		runtime_records_test::document("notes"),
		&store,
		&dir,
		pds_peers::resolver(),
	)
	.await;
	let worker = RecordsClient::service("localhost:8788");
	runtime_records_test::moving_suite(
		WORKER,
		&Pds::new(worker_account("moving").await),
		&native.service,
		&worker,
	)
	.await;
	runtime_records_test::moving_suite(
		pds_peers::PEER,
		&Pds::new(pds_peers::peer_account("object-mover").await),
		&worker,
		&native.service,
	)
	.await;
}

/// The object keeping a package's own records tells nobody of a record they
/// may not read.
#[beet_core::test(timeout_ms = 120_000)]
#[ignore = "needs the Worker `just test-pds-worker` starts"]
async fn an_object_tells_each_their_own() {
	others_changes_test::own_suite(
		RUNTIME,
		&RecordsClient::service("localhost:8788"),
		[
			&Pds::new(worker_account("diarist").await),
			&Pds::new(worker_account("other-diarist").await),
		],
	)
	.await;
}

/// The object keeping a package's own records tells nobody of a members' list
/// but its members.
#[beet_core::test(timeout_ms = 120_000)]
#[ignore = "needs the Worker `just test-pds-worker` starts"]
async fn an_object_tells_its_members() {
	others_changes_test::members_suite(
		RUNTIME,
		&RecordsClient::service("localhost:8788"),
		[
			&Pds::new(worker_account("let-in").await),
			&Pds::new(worker_account("left-out").await),
		],
	)
	.await;
}

/// The object keeping a package's own records tells whoever shows them that
/// they changed, a native runtime's suite over a Worker.
#[beet_core::test(timeout_ms = 120_000)]
#[ignore = "needs the Worker `just test-pds-worker` starts"]
async fn an_object_tells_its_readers() {
	others_changes_test::suite(
		RUNTIME,
		&RecordsClient::service("localhost:8788"),
		[
			&Pds::new(worker_account("sharing").await),
			&Pds::new(worker_account("shared-with").await),
		],
	)
	.await;
}
