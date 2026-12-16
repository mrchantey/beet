//! Integration test for the cross-transport analytics flow: a web page request
//! records a `Request` event and the web client beacon records a `PageView`,
//! both persisted to the same store without dropping prior data, and the
//! site's visit count, a counter record of the package, shares those package
//! tables without touching what analytics counts.
//!
//! This exercises the full path the unit tests only touch in pieces: emitter ->
//! the `On<AnalyticsEvent>` observer -> the `AnalyticsStore` over the package's
//! designated tables (`PackageTableStore`), declared as the site declares
//! them, a `<DurableObjectStore>` a local launch hosts in a `PartitionHost`,
//! each partition a SQLite file as each is an object in the Worker. The
//! deploy skill's check `e` verifies the same flow against the live remote
//! store.
beet::test_main!();

use beet::prelude::*;

/// A router with analytics enabled, its beacon route and one content route,
/// in a package whose tables are the site's declaration.
struct AnalyticsWorld {
	world: World,
	/// The router.
	root: Entity,
	/// The package's tables, which the config resolves too.
	store: AnalyticsStore,
	/// The event recorded before the world served anything.
	prior_id: Uuid,
	/// Where the partition host keeps its files.
	_dir: TempDir,
}

/// Records one prior event into `store`, to prove new events are added to
/// what the tables hold rather than to a fresh store, returning its id.
async fn seed(store: &AnalyticsStore) -> Uuid {
	let prior = AnalyticsEvent::new("/old", AnalyticsEventData::PageView {
		duration_ms: 500,
		referrer: None,
		title: None,
		client: ClientDescriptor::default(),
	})
	.with_client_kind(ClientKind::Web);
	let prior_id = prior.id;
	store.record(prior).await.unwrap();
	prior_id
}

/// The visits collection, as the site's entry declares it.
const VISITS: &str = r#"<Collection name="org.beet.visits" owner="package" key="literal:self" read="anyone">
	<CounterField name="count" increment="anyone"/>
</Collection>"#;

/// The world with `route` beside its own routes, an empty child when none,
/// its package compiled from `entry` where given.
async fn analytics_world(
	route: impl Bundle,
	entry: Option<&str>,
) -> AnalyticsWorld {
	let dir = TempDir::new_ws().unwrap();
	let mut world = (AsyncPlugin, RouterPlugin).into_world();
	world.insert_resource(pkg_config!());
	let source = BlobStore::temp();
	let package = world.spawn(PackageStore::root(source.clone())).id();
	if let Some(entry) = entry {
		source
			.insert(&fwd_path!("main.bsx"), entry.to_string())
			.await
			.unwrap();
		let linked = world
			.run_async_local_then(async move |world| {
				LinkedPackage::compile_documents(&world, &source).await
			})
			.await
			.unwrap();
		world.entity_mut(package).insert(linked);
	}
	let tables = world
		.spawn((
			ChildOf(package),
			DurableObjectStore::new("TABLES").with_dir(dir.path().clone()),
			PackageTableStore,
		))
		.flush();
	let store = AnalyticsStore::new(
		world.entity(tables).get::<TableStore>().unwrap().clone(),
	);
	let prior_id = seed(&store).await;
	let root = world
		.spawn((
			ChildOf(package),
			Router::with_defaults(),
			AnalyticsConfig::default(),
			AnalyticsMiddleware::default(),
			children![
				render_action::fixed_func_route("about", || rsx! {
					<p>"About"</p>
				}),
				AnalyticsBeacon,
				route
			],
		))
		.flush();
	// the config lands its store over the package tables
	AsyncRunner::settle_async_tasks(&mut world).await;
	world
		.entity(root)
		.get::<AnalyticsStore>()
		.unwrap()
		.store()
		.same(store.store())
		.xpect_true();
	AnalyticsWorld {
		world,
		root,
		store,
		prior_id,
		_dir: dir,
	}
}

/// A web page request records a `Request` event and the client beacon records a
/// `PageView`, both landing in the store alongside the retained prior event.
#[beet::test(timeout_ms = 60_000)]
async fn web_flow_records_and_retains_prior() {
	let AnalyticsWorld {
		mut world,
		root,
		store: readback,
		prior_id,
		_dir,
	} = analytics_world((), None).await;

	// a web page request -> a Request event (carrying the user agent).
	world
		.entity_mut(root)
		.exchange(Request::get("about").with_user_agent("Mozilla/5.0 Test"))
		.await
		.status()
		.xpect_eq(StatusCode::OK);
	// the web client beacon -> a PageView event.
	let beacon = r#"{"kind":"page_view","page_view_id":"0192f8a0-0000-7000-8000-0000000000aa","path":"/about","duration_ms":1500}"#;
	world
		.entity_mut(root)
		.exchange(Request::with_json_str("analytics", beacon))
		.await
		.status()
		.xpect_eq(StatusCode::OK);

	// drain the fire-and-forget records, each a row once written
	AsyncRunner::settle_async_tasks(&mut world).await;
	let events = readback.day(Date::today()).await.unwrap();

	// the prior event is retained.
	events.iter().any(|event| event.id == prior_id).xpect_true();
	// the page request recorded a Request event carrying the user agent.
	events
		.iter()
		.any(|event| {
			event.event_kind == AnalyticsEventKind::Request
				&& event.path == "/about"
				&& event.client_kind == ClientKind::Web
		})
		.xpect_true();
	// the beacon recorded a web page view for the same path.
	events
		.iter()
		.any(|event| {
			event.event_kind == AnalyticsEventKind::PageView
				&& event.path == "/about"
				&& event.client_kind == ClientKind::Web
		})
		.xpect_true();
	// the beacon endpoint itself is skipped by the request middleware (no feedback).
	events
		.iter()
		.any(|event| event.path == "/analytics")
		.xpect_false();
}

/// The visit count is a counter record of the same package tables analytics
/// writes, and recording a load leaves analytics' own meanings alone: a
/// session loading two pages is still one visit with no extra page view,
/// however many loads the counter advances by.
#[beet::test(timeout_ms = 60_000)]
async fn page_loads_share_the_package_tables() {
	let AnalyticsWorld {
		mut world,
		root,
		store: readback,
		_dir,
		..
	} = analytics_world(ServeRecords {}.into_snippet_bundle(), Some(VISITS)).await;
	let session = Uuid::new_v4();
	for _ in 0..2 {
		let change = RecordChange::new(VisitRecorder::ops());
		world
			.entity_mut(root)
			.exchange(
				Request::post(VisitRecorder::action().as_str())
					.with_header_raw(
						"cookie",
						&format!("beet_session={session}"),
					)
					.with_header_raw(
						RecordWriter::TOKEN_HEADER,
						&Uuid::new_v4().to_string(),
					)
					.with_body(MediaType::Json.serialize(&change).unwrap())
					.with_content_type(MediaType::Json),
			)
			.await
			.status()
			.xpect_eq(StatusCode::OK);
	}
	AsyncRunner::settle_async_tasks(&mut world).await;

	// the count is a record of the package tables
	readback
		.store()
		.get(VisitCount::COLLECTION.as_str(), Rkey::SELF)
		.await
		.unwrap()
		.unwrap()
		.into_row()
		.field("count")
		.cloned()
		.xpect_eq(Some(Value::Int(2)));
	// analytics still counts one session and only the prior page view
	let summary = AnalyticsSummary::from_events(
		&readback.day(Date::today()).await.unwrap(),
	);
	summary.page_views.xpect_eq(1);
	summary.visits.xpect_eq(1);
}
