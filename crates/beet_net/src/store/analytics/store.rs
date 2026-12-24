//! Analytics persistence: each event a row the moment it happens.
use crate::prelude::*;
use beet_core::prelude::*;

/// The analytics tables of one [`TableStore`]: raw events in
/// `org.beet.net.analyticsEvent`, one row each, written as they happen with no buffer,
/// and their daily aggregates in `org.beet.net.analyticsRollup`.
///
/// Every writer writes its own rows, so any number of processes record at
/// once, a serverless one evicted without notice included, and nothing is
/// lost at exit that was recorded before it.
#[derive(Clone, Component)]
pub struct AnalyticsStore {
	store: TableStore,
}

impl AnalyticsStore {
	/// How many fresh keys a write tries before giving up on a collision,
	/// which needs two writers to draw the same of a million keys in one
	/// millisecond.
	const KEY_ATTEMPTS: usize = 4;

	/// The analytics tables of `store`.
	pub fn new(store: TableStore) -> Self { Self { store } }

	/// The store the tables live in.
	pub fn store(&self) -> &TableStore { &self.store }

	/// The raw events.
	pub fn events(&self) -> Table<AnalyticsEvent> { self.store.table() }

	/// The daily aggregates.
	pub fn rollups(&self) -> Table<AnalyticsRollup> { self.store.table() }

	/// Where the tables live, for any error naming them.
	pub fn describe(&self) -> String { self.store.describe() }

	/// The events' and the aggregates' collections, which a package keeping
	/// the tables declares ([`declare_collections`](Self::declare_collections))
	/// and beet publishes the lexicons of ([`LexiconSet::beet`]).
	pub fn collections() -> Vec<CollectionDecl> {
		[AnalyticsEvent::collection(), AnalyticsRollup::collection()]
			.into_iter()
			.flatten()
			.collect()
	}

	/// Hoist the events' and the aggregates' [`collections`](Self::collections)
	/// onto the scene being compiled, from a component keeping them.
	///
	/// ## Errors
	/// Errors when another declaration holds either name.
	pub fn declare_collections(cx: &mut SceneMetaContext) -> Result {
		for decl in Self::collections() {
			Collections::hoist(cx, decl)?;
		}
		OK
	}

	/// Write `event` as a new row, retrying a key another writer took.
	pub async fn record(&self, mut event: AnalyticsEvent) -> Result {
		let events = self.events();
		for _ in 0..Self::KEY_ATTEMPTS {
			match events.push(event.clone()).await {
				Ok(_) => return Ok(()),
				Err(err) if TableError::is_conflict(&err) => {
					event = event.with_fresh_key();
				}
				Err(err) => {
					bevybail!(
						"analytics: could not record an event to {}: {err}",
						self.describe()
					)
				}
			}
		}
		bevybail!(
			"analytics: {} keys collided recording an event to {}",
			Self::KEY_ATTEMPTS,
			self.describe()
		)
	}

	/// Every event recorded on `date`, a page view's heartbeats reduced to
	/// its last.
	pub async fn day(&self, date: Date) -> Result<Vec<AnalyticsEvent>> {
		self.events()
			.scan_all(AnalyticsEvent::day_scan(date))
			.await?
			.xmap(AnalyticsEvent::dedupe)
			.xok()
	}

	/// The day of the earliest event still in the table, `None` when it is
	/// empty.
	pub async fn first_day(&self) -> Result<Option<Date>> {
		self.events()
			.scan(Scan::default().limit(1))
			.await?
			.rows
			.first()
			.map(|event| Date::from(event.timestamp()))
			.xok()
	}

	/// The latest day rolled up whole, `None` before the first rollup: the
	/// last day with aggregates when its site-wide row, written last, is
	/// among them, else the day before it, the last one having been cut short.
	pub async fn last_rolled_day(&self) -> Result<Option<Date>> {
		let rollups = self.rollups();
		let page = rollups.scan(Scan::default().reverse().limit(1)).await?;
		let Some(last) = page.rows.first() else {
			return None.xok();
		};
		let date = Date::parse(&last.date)?;
		match rollups.exists(Self::site_key(date)).await? {
			true => date,
			false => date.add_days(-1),
		}
		.xsome()
		.xok()
	}

	/// Each aggregate written at another version than
	/// [`AnalyticsRollup::VERSION`], by key and day, which a full rollup
	/// rebuilds and retires, read as stored since no such row decodes.
	///
	/// ## Errors
	/// Errors when a row holds no readable day.
	pub async fn superseded_rollups(&self) -> Result<Vec<(TableKey, Date)>> {
		let mut superseded = Vec::new();
		for row in self.rollups().scan_stored(Scan::default()).await? {
			let (key, _, row) = row.into_parts();
			if AnalyticsRollup::version_of(&row)
				== Some(AnalyticsRollup::VERSION)
			{
				continue;
			}
			let date = row
				.field("date")
				.and_then(|date| date.as_str().ok())
				.and_then(|date| Date::parse(date).ok())
				.ok_or_else(|| {
					bevyhow!(
						"the analytics aggregate {key} in {} holds no readable \
						 `date`",
						self.describe()
					)
				})?;
			superseded.push((key, date));
		}
		superseded.xok()
	}

	/// Compose the [`AnalyticsSummary`] of everything recorded: the daily
	/// aggregates for the days they cover whole, and the raw events of the
	/// days after the last of them. `raw_only` reads the raw events alone. An
	/// unreadable row is skipped with a warning rather than failing the
	/// summary, and a store never written to summarizes as empty.
	pub async fn summary(&self, raw_only: bool) -> Result<AnalyticsSummary> {
		let last = match raw_only {
			true => None,
			false => self.last_rolled_day().await?,
		};
		let rollups = match last {
			Some(last) => self
				.rollups()
				.get_all_lossy()
				.await?
				.into_iter()
				.filter(|row| {
					Date::parse(&row.date).is_ok_and(|date| date <= last)
				})
				.collect(),
			None => Vec::new(),
		};
		let events = self.events_after(last).await?;
		AnalyticsSummary::compose(&rollups, &events).xok()
	}

	/// The key of `date`'s site-wide aggregate.
	fn site_key(date: Date) -> TableKey {
		AnalyticsRollup::new(date.to_string(), AnalyticsScope::Site).key()
	}

	/// Every event after `last`, all of them without one, a page view's
	/// heartbeats reduced to its last and an unreadable row skipped with a
	/// warning.
	async fn events_after(
		&self,
		last: Option<Date>,
	) -> Result<Vec<AnalyticsEvent>> {
		let scan = match last {
			Some(last) => {
				Scan::default().from(Tid::from(last.add_days(1).timestamp()))
			}
			None => Scan::default(),
		};
		self.events()
			.scan_stored(scan)
			.await?
			.into_iter()
			.filter_map(|row| {
				let (key, _, row) = row.into_parts();
				AnalyticsEvent::from_row(&key, row)
					.map_err(|err| {
						warn!(
							"skipping unreadable analytics event {key}: {err}"
						)
					})
					.ok()
			})
			.xmap(AnalyticsEvent::dedupe)
			.xok()
	}
}

/// Recording to the analytics tables, the config hoists their collections.
impl SceneMeta for AnalyticsConfig {
	fn apply(cx: &mut SceneMetaContext) -> Result {
		AnalyticsStore::declare_collections(cx)
	}
}

/// Observer: attach the [`AnalyticsStore`] over the package tables of an
/// [`AnalyticsConfig`]'s entity to it, unless it is [`Inert`] and no
/// [`RequestHost`], ie an export, or the runtime is a visitor's, holding
/// none of its package's runtime keys ([`RuntimeKeyQuery::holds`]).
pub(super) fn spawn_store_on_config(
	ev: On<Add<AnalyticsConfig>>,
	stores: Query<&AnalyticsStore>,
	inert: AncestorQuery<(), (With<Inert>, Without<RequestHost>)>,
	keys: RuntimeKeyQuery,
	commands: AsyncCommands,
) {
	if stores.contains(ev.entity)
		|| inert.contains(ev.entity)
		|| !keys.holds(ev.entity)
	{
		return;
	}
	let entity = ev.entity;
	commands.run(async move |world| {
		let config_entity = world.entity(entity);
		let store = PackageTableStore::resolve(&config_entity).await?;
		config_entity.insert(AnalyticsStore::new(store)).await?;
		Ok(())
	});
}

/// Observer: write every emitted event once to the package tables, however
/// many configs landed them: every running config resolves the driver
/// package's one [`PackageTableStore`], so any landed handle is that store.
pub(super) fn handle_analytics_event(
	ev: On<AnalyticsEvent>,
	stores: Query<&AnalyticsStore, With<AnalyticsConfig>>,
	commands: AsyncCommands,
) {
	let Some(store) = stores.iter().next().cloned() else {
		return;
	};
	let event = ev.event().clone();
	commands.run(async move |_| store.record(event).await);
}

#[cfg(test)]
mod test {
	use super::*;
	use crate::exports::bytes::Bytes;
	use std::sync::Arc;
	use std::sync::atomic::AtomicUsize;
	use std::sync::atomic::Ordering;

	/// The analytics tables' lexicons, generated from the collections they
	/// declare, each stored event and aggregate valid against its own.
	#[beet_core::test]
	fn generates_the_analytics_lexicons() {
		let mut set = LexiconSet::default();
		for decl in AnalyticsStore::collections() {
			decl.insert_lexicon(&mut set).unwrap();
		}
		let events = [
			analytics_test::page_view(1, "/a", 1),
			// a linked 404, so the aggregate's every count map holds a key
			AnalyticsEvent::new("/b", AnalyticsEventData::Request {
				status: 404,
				method: "GET".into(),
				user_agent: Some("curl".into()),
				referrer: Some("https://beetmania.beet.org/".into()),
			})
			.with_country(Some("AU".into())),
		];
		for event in &events {
			let row = event.clone().into_row().unwrap();
			set.validate("org.beet.net.analyticsEvent", &row.into_json_form())
				.unwrap();
		}
		for rollup in AnalyticsRollup::from_events(&events) {
			set.validate(
				"org.beet.net.analyticsRollup",
				&rollup.into_row().unwrap().into_json_form(),
			)
			.unwrap();
		}
		set.docs()
			.map(|doc| {
				let mut value = Value::from_serde(doc).unwrap();
				value.sort_maps();
				value.to_json_pretty()
			})
			.collect::<Vec<_>>()
			.join("\n")
			.xpect_snapshot();
	}

	fn request(path: &str) -> AnalyticsEvent {
		AnalyticsEvent::new(path, AnalyticsEventData::Request {
			status: 200,
			method: "GET".into(),
			user_agent: None,
			referrer: None,
		})
	}

	/// A driver package designating `store` its tables, and a config in it,
	/// answering the config and the designation.
	fn config_with_store(
		world: &mut World,
		store: impl Bundle,
	) -> (Entity, Entity) {
		let root = world.spawn(PackageStore::root(BlobStore::temp())).id();
		let store = world
			.spawn((ChildOf(root), store, PackageTableStore))
			.flush();
		let config = world
			.spawn((ChildOf(root), AnalyticsConfig::default()))
			.flush();
		(config, store)
	}

	/// An event is a row the moment it is recorded, read back by its day.
	#[beet_core::test]
	async fn records_a_row() {
		let analytics =
			AnalyticsStore::new(TableStore::new(InMemoryTableStore::new()));
		let event = request("/about");
		let id = event.id;
		analytics.record(event).await.unwrap();
		let loaded = analytics.day(Date::today()).await.unwrap();
		loaded.len().xpect_eq(1);
		loaded[0].id.xpect_eq(id);
		loaded[0].path.as_str().xpect_eq("/about");
		analytics
			.first_day()
			.await
			.unwrap()
			.xpect_eq(Some(Date::today()));
	}

	/// A float, ie a page view's device pixel ratio, crosses into the event
	/// record as the data model's float object and reads back as itself.
	#[beet_core::test]
	async fn records_a_float() {
		let analytics =
			AnalyticsStore::new(TableStore::new(InMemoryTableStore::new()));
		let event = AnalyticsEvent::from_beacon(
			value!({
				"kind": "page_view",
				"page_view_id": "0192f8a0-0000-7000-8000-000000000000",
				"path": "/",
				"duration_ms": 4200u64,
				"client": { "device_pixel_ratio": 1.5 }
			}),
			None,
			None,
			None,
		)
		.unwrap();
		analytics.record(event).await.unwrap();
		let loaded = analytics.day(Date::today()).await.unwrap();
		let AnalyticsEventData::PageView { client, .. } = &loaded[0].data
		else {
			panic!("a page view");
		};
		client.device_pixel_ratio.xpect_eq(Some(1.5));
	}

	/// A key another writer took is retried with a fresh one, so both
	/// events land.
	#[beet_core::test]
	async fn retries_a_taken_key() {
		let analytics =
			AnalyticsStore::new(TableStore::new(InMemoryTableStore::new()));
		let first = request("/first");
		let mut second = request("/second");
		second.key = first.key;
		analytics.record(first).await.unwrap();
		analytics.record(second).await.unwrap();
		analytics.events().list().await.unwrap().len().xpect_eq(2);
	}

	/// A page view's heartbeats share its id and keep only the newest.
	#[beet_core::test]
	async fn heartbeats_dedupe() {
		let analytics =
			AnalyticsStore::new(TableStore::new(InMemoryTableStore::new()));
		let first = request("/view");
		let mut later = first
			.clone()
			.with_timestamp(first.timestamp() + Duration::from_millis(1));
		later.path = "/view-later".into();
		analytics.record(first).await.unwrap();
		analytics.record(later).await.unwrap();
		let day = analytics.day(Date::today()).await.unwrap();
		day.len().xpect_eq(1);
		day[0].path.as_str().xpect_eq("/view-later");
	}

	/// A summary reads the aggregates for the days they cover and the raw
	/// events after them, each day from one source.
	#[beet_core::test]
	async fn summary_composes_rollups_and_events() {
		let analytics =
			AnalyticsStore::new(TableStore::new(InMemoryTableStore::new()));
		analytics.record(request("/today")).await.unwrap();
		let old = request("/old")
			.with_timestamp(Timestamp::now() - Duration::from_secs(2 * 86_400));
		for row in AnalyticsRollup::from_events(&[old.clone()]) {
			analytics.rollups().put(row).await.unwrap();
		}
		// the old day's raw event, already rolled, is not counted twice
		analytics.record(old).await.unwrap();
		analytics.summary(false).await.unwrap().requests.xpect_eq(2);
		analytics.summary(true).await.unwrap().requests.xpect_eq(2);
	}

	#[beet_core::test]
	async fn config_entity_carries_the_store() {
		let mut world =
			(AsyncPlugin, StorePlugin, analytics_plugin).into_world();
		let (config, _) = config_with_store(
			&mut world,
			TableStore::new(InMemoryTableStore::new()),
		);
		AsyncRunner::settle_async_tasks(&mut world).await;
		world
			.entity(config)
			.contains::<AnalyticsStore>()
			.xpect_true();
	}

	#[beet_core::test]
	async fn records_to_the_declared_store() {
		let mut world =
			(AsyncPlugin, StorePlugin, analytics_plugin).into_world();
		let (_, store_entity) = config_with_store(
			&mut world,
			TableStore::new(InMemoryTableStore::new()),
		);
		AsyncRunner::settle_async_tasks(&mut world).await;
		world.trigger(request("/about"));
		AsyncRunner::settle_async_tasks(&mut world).await;
		let store = world
			.entity(store_entity)
			.get::<TableStore>()
			.unwrap()
			.clone();
		AnalyticsStore::new(store).day(Date::today()).await.unwrap()[0]
			.path
			.as_str()
			.xpect_eq("/about");
	}

	static RAISED: std::sync::Mutex<Vec<String>> =
		std::sync::Mutex::new(Vec::new());

	fn collect_error(err: BevyError, _cx: bevy::ecs::error::ErrorContext) {
		RAISED.lock().unwrap().push(err.to_string());
	}

	fn collecting_world() -> World {
		RAISED.lock().unwrap().clear();
		let mut world =
			(AsyncPlugin, StorePlugin, analytics_plugin).into_world();
		world.insert_resource(bevy::ecs::error::FallbackErrorHandler(
			collect_error,
		));
		world
	}

	fn raised() -> Vec<String> { RAISED.lock().unwrap().clone() }

	/// Several configs of one package write each event once.
	#[beet_core::test]
	async fn shared_tables_record_once() {
		let mut world =
			(AsyncPlugin, StorePlugin, analytics_plugin).into_world();
		let (config, store_entity) = config_with_store(
			&mut world,
			TableStore::new(InMemoryTableStore::new()),
		);
		let root = world.entity(config).get::<ChildOf>().unwrap().parent();
		world
			.spawn((ChildOf(root), AnalyticsConfig::default()))
			.flush();
		AsyncRunner::settle_async_tasks(&mut world).await;
		world.trigger(request("/once"));
		AsyncRunner::settle_async_tasks(&mut world).await;
		let store = world
			.entity(store_entity)
			.get::<TableStore>()
			.unwrap()
			.clone();
		AnalyticsStore::new(store)
			.events()
			.list()
			.await
			.unwrap()
			.len()
			.xpect_eq(1);
	}

	/// A config built to render, not run, records nothing and needs no
	/// tables: under the test runner a refusal raised here would fail it.
	#[beet_core::test]
	async fn inert_configs_resolve_nothing() {
		let mut world =
			(AsyncPlugin, StorePlugin, analytics_plugin).into_world();
		let root = world.spawn(Inert).id();
		let config = world
			.spawn((ChildOf(root), AnalyticsConfig::default()))
			.flush();
		AsyncRunner::settle_async_tasks(&mut world).await;
		world
			.entity(config)
			.contains::<AnalyticsStore>()
			.xpect_false();
	}

	/// A config beneath a request host records, its host answering real
	/// requests, while an inert subtree beneath the host stays silent.
	#[beet_core::test]
	async fn request_hosts_record() {
		let mut world =
			(AsyncPlugin, StorePlugin, analytics_plugin).into_world();
		let root = world
			.spawn((PackageStore::root(BlobStore::temp()), Inert, RequestHost))
			.id();
		world.spawn((
			ChildOf(root),
			TableStore::new(InMemoryTableStore::new()),
			PackageTableStore,
		));
		let live = world
			.spawn((ChildOf(root), AnalyticsConfig::default()))
			.id();
		let preview = world.spawn((ChildOf(root), Inert)).id();
		let silent = world
			.spawn((ChildOf(preview), AnalyticsConfig::default()))
			.flush();
		AsyncRunner::settle_async_tasks(&mut world).await;
		world.entity(live).contains::<AnalyticsStore>().xpect_true();
		world
			.entity(silent)
			.contains::<AnalyticsStore>()
			.xpect_false();
	}

	#[beet_core::test]
	async fn analytics_failures_are_loud() {
		let mut world = collecting_world();
		world.spawn(AnalyticsConfig::default()).flush();
		AsyncRunner::settle_async_tasks(&mut world).await;
		raised().join("\n").xpect_contains("belongs to no package");

		let mut world = collecting_world();
		let attempts = Arc::new(AtomicUsize::new(0));
		config_with_store(
			&mut world,
			JsonTableStore::over(BlobStore::new(FailingStore {
				attempts: attempts.clone(),
			}))
			.unwrap(),
		);
		AsyncRunner::settle_async_tasks(&mut world).await;
		for index in 0..8 {
			world.trigger(request(&format!("/page-{index}")));
			AsyncRunner::settle_async_tasks(&mut world).await;
		}
		let raised = raised();
		raised.len().xpect_eq(8);
		raised[0]
			.as_str()
			.xpect_contains("could not record an event to")
			.xpect_contains("no-such-store");
		attempts.load(Ordering::SeqCst).xpect_eq(8);
	}

	#[derive(Clone)]
	struct FailingStore {
		attempts: Arc<AtomicUsize>,
	}

	impl StoreBackend for FailingStore {
		fn id(&self) -> &'static str { "failing" }

		fn describe(&self) -> String { self.root_key().to_string() }

		fn region(&self) -> Option<String> { None }

		fn store_exists(&self) -> SendBoxedFuture<Result<bool>> {
			Box::pin(async { true.xok() })
		}

		fn store_create(&self) -> SendBoxedFuture<Result> {
			Box::pin(async { Ok(()) })
		}

		fn store_remove(&self) -> SendBoxedFuture<Result> {
			Box::pin(async { Ok(()) })
		}
	}

	impl BlobProvider for FailingStore {
		fn box_clone(&self) -> Box<dyn BlobProvider> { Box::new(self.clone()) }
		fn with_subfolder(&self, _path: FwdPath) -> Box<dyn BlobProvider> {
			Box::new(self.clone())
		}
		fn base(&self) -> Box<dyn BlobProvider> { Box::new(self.clone()) }
		fn root_key(&self) -> SmolStr { "no-such-store".into() }
		fn insert(
			&self,
			_path: &FwdPath,
			_body: Bytes,
		) -> SendBoxedFuture<Result> {
			Box::pin(async { bevybail!("store unavailable") })
		}
		fn conditional_writes(&self) -> bool { true }

		fn get_versioned(
			&self,
			_path: &FwdPath,
		) -> SendBoxedFuture<Result<Option<(Bytes, BlobVersion)>>> {
			Box::pin(async { None.xok() })
		}

		fn insert_if(
			&self,
			_path: &FwdPath,
			_body: Bytes,
			_condition: BlobCondition,
		) -> SendBoxedFuture<Result<BlobVersion>> {
			self.attempts.fetch_add(1, Ordering::SeqCst);
			Box::pin(async { bevybail!("store unavailable") })
		}
		fn list(&self) -> SendBoxedFuture<Result<Vec<FwdPath>>> {
			Box::pin(async { Vec::new().xok() })
		}
		fn get(&self, path: &FwdPath) -> SendBoxedFuture<Result<Bytes>> {
			let path = path.clone();
			Box::pin(async move { bevybail!("no object at {path}") })
		}
		fn insert_from(
			&self,
			path: &FwdPath,
			source: BlobSource,
		) -> SendBoxedFuture<Result> {
			WholeFiles::up_to(0).insert_from(self, path, source)
		}
		fn get_range(
			&self,
			path: &FwdPath,
			range: core::ops::Range<u64>,
		) -> SendBoxedFuture<Result<Bytes>> {
			WholeFiles::up_to(0).get_range(self, path, range)
		}
		fn exists(&self, _path: &FwdPath) -> SendBoxedFuture<Result<bool>> {
			Box::pin(async { false.xok() })
		}
		fn remove(&self, _path: &FwdPath) -> SendBoxedFuture<Result> {
			Box::pin(async { Ok(()) })
		}
		fn public_url(
			&self,
			_path: &FwdPath,
		) -> SendBoxedFuture<Result<Option<String>>> {
			Box::pin(async { None.xok() })
		}
	}
}
