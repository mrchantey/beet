//! Integration test for the cross-transport analytics flow: a web page request
//! records a `Request` event and the web client beacon records a `PageView`,
//! both persisted to the same store without dropping prior data, and the
//! site's page-load count shares those package tables without touching what
//! analytics counts.
//!
//! This exercises the full path the unit tests only touch in pieces: emitter ->
//! the `On<AnalyticsEvent>` observer -> the `AnalyticsStore` over the package's
//! designated tables (`PackageTableStore`). The deploy skill's
//! check `e` verifies the same flow against the live remote store.
beet::test_main!();

use beet::prelude::*;

/// An analytics store seeded with one prior event (to prove new events are added,
/// not a fresh store), returned alongside its prior event's id.
async fn seeded_store() -> (AnalyticsStore, Uuid) {
	let store = AnalyticsStore::new(TableStore::new(InMemoryTableStore::new()));
	let prior = AnalyticsEvent::new("/old", AnalyticsEventData::PageView {
		duration_ms: 500,
		referrer: None,
		title: None,
		client: ClientDescriptor::default(),
	})
	.with_client_kind(ClientKind::Web);
	let prior_id = prior.id;
	store.record(prior).await.unwrap();
	(store, prior_id)
}

/// A router with analytics enabled, its beacon route and one content route,
/// in a package designating `store`'s tables as its own, so the config
/// resolves exactly the store the test reads back.
async fn analytics_world(store: AnalyticsStore) -> (World, Entity) {
	analytics_world_with(store, ()).await
}

/// [`analytics_world`] with `route` beside its own, an empty child when
/// none.
async fn analytics_world_with(
	store: AnalyticsStore,
	route: impl Bundle,
) -> (World, Entity) {
	let mut world = (AsyncPlugin, RouterPlugin).into_world();
	world.insert_resource(pkg_config!());
	let package = world.spawn(PackageStore::root(BlobStore::temp())).id();
	world.spawn((ChildOf(package), store.store().clone(), PackageTableStore));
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
	(world, root)
}

/// A web page request records a `Request` event and the client beacon records a
/// `PageView`, both landing in the store alongside the retained prior event.
#[beet::test]
async fn web_flow_records_and_retains_prior() {
	let (store, prior_id) = seeded_store().await;
	let readback = store.clone();
	let (mut world, root) = analytics_world(store).await;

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

/// The page-load count is a key-value entry of the same package tables
/// analytics writes, and recording a load leaves analytics' own meanings
/// alone: a session loading two pages is still one visit with no extra page
/// view, however many loads the counter advances by.
#[beet::test]
async fn page_loads_share_the_package_tables() {
	let (store, _) = seeded_store().await;
	let readback = store.clone();
	let (mut world, root) = analytics_world_with(store, RecordVisit).await;
	let session = Uuid::new_v4();
	for _ in 0..2 {
		let body =
			format!(r#"{{"token":"{}","page":"/about"}}"#, Uuid::new_v4());
		world
			.entity_mut(root)
			.exchange(
				Request::post(RecordVisit::PATH)
					.with_header_raw(
						"cookie",
						&format!("beet_session={session}"),
					)
					.with_body(body.into_bytes())
					.with_content_type(MediaType::Json),
			)
			.await
			.status()
			.xpect_eq(StatusCode::NO_CONTENT);
	}
	AsyncRunner::settle_async_tasks(&mut world).await;

	// the count is the package tables' own key-value entry
	VisitCounter::new(PackageKvStore::new(readback.store().clone()))
		.count()
		.await
		.unwrap()
		.xpect_eq(2);
	// analytics still counts one session and only the prior page view
	let summary = AnalyticsSummary::from_events(
		&readback.day(Date::today()).await.unwrap(),
	);
	summary.page_views.xpect_eq(1);
	summary.visits.xpect_eq(1);
}
