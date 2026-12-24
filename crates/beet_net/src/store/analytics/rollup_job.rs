//! The nightly analytics job: each complete day rolled up, then each cold day
//! archived.
use crate::prelude::*;
use beet_core::prelude::*;
use serde::Deserialize;
use serde::Serialize;

/// One run of the nightly job over an [`AnalyticsStore`].
///
/// Each complete UTC day after the last one rolled up is scanned (one key
/// range of `org.beet.net.analyticsEvent`), reduced to [`AnalyticsRollup`] rows, and each
/// row written and read back. The rows are keyed by day and scope, so a rerun
/// rewrites the same rows: idempotent. A `full` run rebuilds every day from
/// its rows and its archive both, then retires every aggregate of an earlier
/// [`version`](AnalyticsRollup::VERSION), which no other run reads past, and
/// refuses before writing anything when such an aggregate's day has nothing
/// left to rebuild it from. Then every day older than `keep_days` is moved to
/// the archive bucket as one SQLite file, `analytics/events/<date>.db`
/// ([`TableArchive`]), and its rows retired from the table, so the hot table
/// holds a bounded window while the aggregates and the archives hold
/// everything.
pub struct AnalyticsRollupRun {
	store: AnalyticsStore,
	archive: Option<BlobStore>,
	keep_days: u32,
	full: bool,
}

impl AnalyticsRollupRun {
	/// The raw days a run keeps in the table by default before archiving.
	pub const KEEP_DAYS: u32 = 30;

	/// A run over `store`, archiving into `archive` when given.
	pub fn new(store: AnalyticsStore, archive: Option<BlobStore>) -> Self {
		Self {
			store,
			archive,
			keep_days: Self::KEEP_DAYS,
			full: false,
		}
	}

	/// Rebuild every day, archived ones included, not only the new ones.
	pub fn with_full(mut self, full: bool) -> Self {
		self.full = full;
		self
	}

	/// Keep `keep_days` complete days of raw events before archiving.
	pub fn with_keep_days(mut self, keep_days: u32) -> Self {
		self.keep_days = keep_days;
		self
	}

	/// Where a day's archive lives in the archive bucket.
	pub fn archive_path(date: Date) -> FwdPath {
		fwd_path!("analytics/events")
			.join_segment(&path_segment!("{}.db", date))
	}

	/// Roll up, then archive, reporting the verified work.
	pub async fn call(&self) -> Result<AnalyticsRollupReport> {
		let today = Date::today();
		let mut report = AnalyticsRollupReport {
			full: self.full,
			..default()
		};
		let first = self.store.first_day().await?;
		let (archived, superseded) = match self.full {
			true => {
				let archived = self.archived_days().await?;
				let superseded = self.store.superseded_rollups().await?;
				Self::refuse_unrebuilt(&superseded, first, &archived)?;
				(archived, superseded)
			}
			false => default(),
		};
		let Some(start) =
			first.into_iter().chain(archived.iter().copied()).min()
		else {
			return report.xok();
		};
		let start = match self.full {
			true => start,
			false => match self.store.last_rolled_day().await? {
				Some(last) => last.add_days(1).max(start),
				None => start,
			},
		};
		let mut date = start;
		while date < today {
			let events = self.day(date, archived.contains(&date)).await?;
			report.scanned += events.len() as u32;
			report.rollups += self.roll_up(&events).await?;
			if !events.is_empty() {
				report.dates.push(date.to_string().into());
			}
			date = date.add_days(1);
		}
		report.superseded = self.retire(superseded).await?;
		if let (Some(archive), Some(first)) = (&self.archive, first) {
			cfg_if! {
				if #[cfg(feature = "sqlite")] {
					self.archive(archive, first, today, &mut report).await?;
				} else {
					let _ = (archive, first);
					bevybail!(
						"archiving analytics needs the `sqlite` feature: each cold \
						 day is archived as a SQLite file"
					);
				}
			}
		}
		report.xok()
	}

	/// Write one day's aggregates and read each back, answering how many. The
	/// site-wide row goes last, alone: its presence is what marks the day
	/// complete ([`AnalyticsStore::last_rolled_day`]), so a run that dies
	/// partway leaves a day the next run redoes.
	async fn roll_up(&self, events: &[AnalyticsEvent]) -> Result<u32> {
		let table = self.store.rollups();
		let write = async |row: AnalyticsRollup| -> Result {
			table.put(row.clone()).await?;
			if table.get(row.key()).await?.as_ref() != Some(&row) {
				bevybail!(
					"analytics rollup row {} for {} was written to {} but failed read-back verification",
					row.id,
					row.date,
					table.describe()
				);
			}
			Ok(())
		};
		let (site, paths): (Vec<_>, Vec<_>) =
			AnalyticsRollup::from_events(events)
				.into_iter()
				.partition(|row| row.scope == AnalyticsScope::Site);
		let written = site.len() + paths.len();
		async_ext::try_join_all_bounded(
			BlobStore::GET_ALL_CONCURRENCY,
			paths.into_iter().map(&write),
		)
		.await?;
		for row in site {
			write(row).await?;
		}
		(written as u32).xok()
	}

	/// Refuse a full run that would retire an aggregate of an earlier version
	/// whose day it cannot rebuild, before the run writes anything: a day
	/// before the table's `first` with no archive, ie one whose raw events
	/// expired before archiving began.
	fn refuse_unrebuilt(
		superseded: &[(TableKey, Date)],
		first: Option<Date>,
		archived: &[Date],
	) -> Result {
		let unrebuilt = superseded
			.iter()
			.map(|(_, date)| *date)
			.filter(|date| {
				!archived.contains(date)
					&& first.is_none_or(|first| *date < first)
			})
			.collect::<BTreeSet<_>>();
		if unrebuilt.is_empty() {
			return OK;
		}
		bevybail!(
			"{} days hold analytics aggregates of an earlier version and no \
			 events or archive to rebuild them from, so a full rollup would \
			 lose them: {}",
			unrebuilt.len(),
			unrebuilt
				.iter()
				.map(Date::to_string)
				.collect::<Vec<_>>()
				.join(", ")
		)
	}

	/// Remove each superseded aggregate, answering how many, once every day
	/// is rebuilt at the current version.
	async fn retire(&self, superseded: Vec<(TableKey, Date)>) -> Result<u32> {
		let table = self.store.rollups();
		let retired = superseded.len() as u32;
		async_ext::try_join_all_bounded(
			BlobStore::GET_ALL_CONCURRENCY,
			superseded.into_iter().map(|(key, _)| table.remove(key)),
		)
		.await?;
		retired.xok()
	}

	/// The events of `date`: the table's, and its archive's when it has one,
	/// so a rebuild never sees a day some of whose rows were retired.
	async fn day(
		&self,
		date: Date,
		archived: bool,
	) -> Result<Vec<AnalyticsEvent>> {
		let events = self.store.day(date).await?;
		let Some(archive) = self.archive.as_ref().filter(|_| archived) else {
			return events.xok();
		};
		cfg_if! {
			if #[cfg(feature = "sqlite")] {
				let cold =
					TableArchive::open(archive, &Self::archive_path(date))
						.await?;
				let mut all = events;
				all.extend(
					Table::<AnalyticsEvent>::new(cold.clone()).get_all().await?,
				);
				cold.store_remove().await?;
				AnalyticsEvent::dedupe(all).xok()
			} else {
				// the table alone would rebuild the day short of its history
				bevybail!(
					"rebuilding {date} needs the `sqlite` feature: its events \
					 are archived as a SQLite file in {}",
					archive.describe()
				);
			}
		}
	}

	/// Every day the archive bucket holds a file for.
	async fn archived_days(&self) -> Result<Vec<Date>> {
		let Some(archive) = &self.archive else {
			return Vec::new().xok();
		};
		archive
			.list()
			.await?
			.into_iter()
			.filter_map(|path| {
				path.as_str()
					.strip_prefix("analytics/events/")?
					.strip_suffix(".db")
					.and_then(|date| Date::parse(date).ok())
			})
			.collect::<Vec<_>>()
			.xok()
	}

	/// Archive each day from `first` past the window whose aggregate is
	/// already written.
	#[cfg(feature = "sqlite")]
	async fn archive(
		&self,
		archive: &BlobStore,
		first: Date,
		today: Date,
		report: &mut AnalyticsRollupReport,
	) -> Result {
		let cutoff = today.add_days(-(self.keep_days as i64));
		let rolled = self.store.last_rolled_day().await?;
		let mut date = first;
		while date < cutoff && rolled.is_some_and(|rolled| date <= rolled) {
			let path = Self::archive_path(date);
			let moved = TableArchive::new(
				&self.store.events(),
				AnalyticsEvent::day_scan(date),
			)
			.run(archive, &path)
			.await?;
			if moved.rows > 0 {
				report.archived.push(path.to_string().into());
				report.retired += moved.rows as u32;
			}
			date = date.add_days(1);
		}
		Ok(())
	}
}

/// The verified work of one [`AnalyticsRollupRun`].
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct AnalyticsRollupReport {
	/// Whether the run rebuilt every day, archived ones included.
	pub full: bool,
	/// Raw events reduced, heartbeats deduplicated.
	pub scanned: u32,
	/// The days rolled up, ascending.
	pub dates: Vec<SmolStr>,
	/// Aggregate rows written and verified.
	pub rollups: u32,
	/// Aggregates of an earlier version a full run retired.
	pub superseded: u32,
	/// Archive files written and verified.
	pub archived: Vec<SmolStr>,
	/// Raw events moved out of the table into those archives.
	pub retired: u32,
}

impl core::fmt::Display for AnalyticsRollupReport {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		writeln!(
			f,
			"analytics {}: {} days from {} raw events",
			if self.full { "backfill" } else { "rollup" },
			self.dates.len(),
			self.scanned
		)?;
		if let (Some(first), Some(last)) =
			(self.dates.first(), self.dates.last())
		{
			writeln!(f, "  days:       {first} .. {last}")?;
		}
		write!(f, "  aggregates: {} rows", self.rollups)?;
		if self.superseded > 0 {
			write!(f, ", {} of an earlier version retired", self.superseded)?;
		}
		writeln!(f)?;
		write!(
			f,
			"  archived:   {} days, {} events",
			self.archived.len(),
			self.retired
		)
	}
}

/// Rolls up each complete day of analytics and archives the cold ones, run
/// inside its package's tables ([`PartitionAction`]): called from anywhere,
/// a run is sent to where they host their partition, so it holds its
/// partition from its first read to its last write and two runs never
/// interleave.
///
/// Its tables are the partition it runs in, read through its
/// [`PartitionScope`] and written through directly, since a run is
/// idempotent and archives as it goes, and the bucket cold days are
/// archived to is named by its one field, so a missing one is an error by
/// field name. A run is idempotent, see [`AnalyticsRollupRun`].
///
/// It holds what the analytics collections grant `action:analytics/rollup`
/// ([`AnalyticsEvent`] and [`AnalyticsRollup`]'s
/// [`collection`](TableStoreRow::collection)), which it hoists onto its
/// package beside an [`AnalyticsConfig`], so it is authored at that path
/// ([`PATH`](Self::PATH)) and a run anywhere else is refused its tables.
///
/// ```html
/// <DurableObjectStore binding="TABLES" {PackageTableStore}/>
/// <Route path="analytics/rollup" {AnalyticsRollupJob{archive: $entity:archive}}/>
/// ```
///
/// ## Errors
/// Errors when its package's tables host nothing, naming the declaration
/// that hosts one, and as the run errors.
#[action]
#[derive(Default, Component, Reflect, MapEntities)]
#[reflect(Component, Default, MapEntities, SceneMeta)]
#[require(PartitionAction)]
pub async fn AnalyticsRollupJob(
	/// The bucket each cold day is archived to as a SQLite file.
	#[field(required)]
	#[entities]
	archive: Entity,
	/// Rebuilds every day, archived ones included, not only new days, and
	/// retires the aggregates of an earlier version.
	#[param]
	full: bool,
	/// Complete days of raw events kept in the table before archiving.
	#[param]
	keep_days: Option<u32>,
	cx: ActionContext<Request>,
) -> Result<Response> {
	// a run is idempotent and archives as it goes, so it writes through
	// rather than holding a day's every row until it answers
	let tables = PartitionScope::of(&cx.input)?.direct().clone();
	let world = cx.caller.world().clone();
	let report = AnalyticsRollupRun::new(
		AnalyticsStore::new(tables),
		Some(StoreRef::resolve::<BlobStore>(&world, archive).await?),
	)
	.with_full(full)
	.with_keep_days(keep_days.unwrap_or(AnalyticsRollupRun::KEEP_DAYS))
	.call()
	.await?;
	info!("{report}");
	Response::ok_text(report.to_string()).xok()
}

impl AnalyticsRollupJob {
	/// The route path the analytics collections grant the job at.
	pub const PATH: &'static str = "analytics/rollup";

	/// The grantee the analytics collections name, the job at
	/// [`PATH`](Self::PATH).
	pub fn grantee() -> Grantee {
		Grantee::Action(fwd_path!("analytics/rollup"))
	}
}

/// Keeping the analytics tables, the job hoists their collections.
impl SceneMeta for AnalyticsRollupJob {
	fn apply(cx: &mut SceneMetaContext) -> Result {
		AnalyticsStore::declare_collections(cx)
	}
}

#[cfg(test)]
mod test {
	use super::*;
	#[cfg(feature = "sqlite")]
	use beet_action::prelude::*;

	use analytics_test::page_view;

	async fn recorded(events: &[AnalyticsEvent]) -> AnalyticsStore {
		recorded_in(TableStore::new(InMemoryTableStore::new()), events).await
	}

	/// `events` recorded in `tables`.
	async fn recorded_in(
		tables: TableStore,
		events: &[AnalyticsEvent],
	) -> AnalyticsStore {
		let store = AnalyticsStore::new(tables);
		for event in events {
			store.record(event.clone()).await.unwrap();
		}
		store
	}

	/// Complete days roll up, today does not, and a rerun rewrites the same
	/// rows.
	#[beet_core::test]
	async fn rolls_up_complete_days() {
		let store = recorded(&[
			page_view(2, "/a", 1),
			page_view(2, "/b", 1),
			page_view(1, "/a", 2),
			page_view(0, "/today", 3),
		])
		.await;
		let report = AnalyticsRollupRun::new(store.clone(), None)
			.call()
			.await
			.unwrap();
		report.dates.len().xpect_eq(2);
		report.scanned.xpect_eq(3);
		let yesterday = Date::today().add_days(-1);
		let rows = store.rollups().get_all().await.unwrap();
		let site = rows
			.iter()
			.find(|row| {
				row.date == yesterday.to_string()
					&& row.scope == AnalyticsScope::Site
			})
			.unwrap();
		site.views.xpect_eq(1);
		rows.iter()
			.any(|row| row.date == Date::today().to_string())
			.xpect_false();
		// the next run has nothing new, a full one rebuilds the same rows
		AnalyticsRollupRun::new(store.clone(), None)
			.call()
			.await
			.unwrap()
			.dates
			.xpect_empty();
		AnalyticsRollupRun::new(store.clone(), None)
			.with_full(true)
			.call()
			.await
			.unwrap()
			.dates
			.len()
			.xpect_eq(2);
		store
			.rollups()
			.get_all()
			.await
			.unwrap()
			.len()
			.xpect_eq(rows.len());
	}

	/// A day past the window is archived into its own file and leaves the
	/// table, its aggregate kept; the summary still counts it, and the rest
	/// of the package tables are untouched.
	#[cfg(feature = "sqlite")]
	#[beet_core::test]
	async fn archives_cold_days() {
		let tables = TableStore::new(InMemoryTableStore::new());
		let other = tables.table::<table_test::NamedRow>();
		other
			.put(table_test::NamedRow::new("visits", 7))
			.await
			.unwrap();
		let store = recorded_in(tables, &[
			page_view(40, "/cold", 1),
			page_view(1, "/warm", 2),
		])
		.await;
		let archive = BlobStore::temp();
		let report =
			AnalyticsRollupRun::new(store.clone(), Some(archive.clone()))
				.call()
				.await
				.unwrap();
		let cold = Date::today().add_days(-40);
		report.archived.xpect_eq(vec![SmolStr::from(
			AnalyticsRollupRun::archive_path(cold).to_string(),
		)]);
		report.retired.xpect_eq(1);
		store.day(cold).await.unwrap().xpect_empty();
		store.events().list().await.unwrap().len().xpect_eq(1);
		Table::<AnalyticsEvent>::new(
			TableArchive::open(
				&archive,
				&AnalyticsRollupRun::archive_path(cold),
			)
			.await
			.unwrap(),
		)
		.get_all()
		.await
		.unwrap()[0]
			.path
			.as_str()
			.xpect_eq("/cold");
		store.summary(false).await.unwrap().page_views.xpect_eq(2);
		// a rerun moves nothing more
		AnalyticsRollupRun::new(store, Some(archive))
			.call()
			.await
			.unwrap()
			.retired
			.xpect_eq(0);
		other
			.get("visits")
			.await
			.unwrap()
			.unwrap()
			.value
			.xpect_eq(7);
	}

	/// The job runs in a Worker under `wrangler dev` as a partition action,
	/// inside the Durable Object holding its events, its archive built as a
	/// SQLite file in the object's memory (`sqlite-wasm-rs`) and written to
	/// R2 through the Worker's binding:
	/// `examples/infra/cloudflare_tables.bsx`, whose `/analytics/rollup` route
	/// is the job.
	#[cfg(all(feature = "ureq", not(target_arch = "wasm32")))]
	#[beet_core::test(timeout_ms = 600_000)]
	#[ignore = "needs a Worker under wrangler dev on 127.0.0.1:8787"]
	async fn archives_in_a_worker() {
		let store = AnalyticsStore::new(TableStore::new(
			table_test::wrangler_dev("tables").await,
		));
		store.record(page_view(3, "/cold", 1)).await.unwrap();
		Request::post("http://127.0.0.1:8787/analytics/rollup?keep_days=0")
			.send()
			.await
			.unwrap()
			.text()
			.await
			.unwrap()
			.xpect_contains("archived:   1 days, 1 events");
		store
			.day(Date::today().add_days(-3))
			.await
			.unwrap()
			.xpect_empty();
	}

	/// The rollup fired by the Worker's cron trigger rather than a request:
	/// under `wrangler dev`, whose `/cdn-cgi/local/scheduled` fires the
	/// Worker's `scheduled` handler, with the test Worker's
	/// `BEET_CRON_INVOKES` mapping `0 3 * * *` to
	/// `/analytics/rollup?keep_days=0` and `0 4 * * *` to a route the
	/// document lacks. A failed invoke and a trigger the table lacks each
	/// fail the invocation.
	#[cfg(all(feature = "ureq", not(target_arch = "wasm32")))]
	#[beet_core::test(timeout_ms = 600_000)]
	#[ignore = "needs a Worker under wrangler dev on 127.0.0.1:8787"]
	async fn rolls_up_from_a_cron_trigger() {
		let fire = async |cron: &str| {
			Request::get(table_test::wrangler_dev_url(&format!(
				"cdn-cgi/local/scheduled?cron={}&format=json",
				cron.replace(' ', "+")
			)))
			.send()
			.await
			.unwrap()
			.text()
			.await
			.unwrap()
		};
		let store = AnalyticsStore::new(TableStore::new(
			table_test::wrangler_dev("tables").await,
		));
		store.record(page_view(3, "/cron", 1)).await.unwrap();
		fire("0 3 * * *").await.xpect_contains("\"outcome\":\"ok\"");
		store
			.day(Date::today().add_days(-3))
			.await
			.unwrap()
			.xpect_empty();
		for cron in ["0 4 * * *", "0 5 * * *"] {
			fire(cron).await.xnot().xpect_contains("\"outcome\":\"ok\"");
		}
	}

	/// A full run rebuilds an archived day from its archive, so a straggler
	/// left in the table never overwrites the day's aggregate with itself.
	#[cfg(feature = "sqlite")]
	#[beet_core::test]
	async fn full_rebuilds_from_the_archive() {
		let store =
			recorded(&[page_view(40, "/a", 1), page_view(40, "/b", 2)]).await;
		let archive = BlobStore::temp();
		AnalyticsRollupRun::new(store.clone(), Some(archive.clone()))
			.call()
			.await
			.unwrap()
			.retired
			.xpect_eq(2);
		store.record(page_view(40, "/late", 3)).await.unwrap();
		AnalyticsRollupRun::new(store.clone(), Some(archive))
			.with_full(true)
			.call()
			.await
			.unwrap()
			.scanned
			.xpect_eq(3);
		store.summary(false).await.unwrap().page_views.xpect_eq(3);
	}

	/// A page view of `path` at noon on `date`, in session `session`.
	fn page_view_on(date: &str, path: &str, session: u128) -> AnalyticsEvent {
		page_view(0, path, session).with_timestamp(
			Date::parse(date).unwrap().timestamp()
				+ Duration::from_secs(12 * 3600),
		)
	}

	/// Store `rollup` as version 1 wrote it: its counts pair lists, its scope
	/// tagged and its id another.
	async fn put_version_1(store: &AnalyticsStore, rollup: AnalyticsRollup) {
		let id = Uuid::new_v5(
			&Uuid::NAMESPACE_OID,
			format!("1:{}:{}", rollup.date, rollup.scope.key()).as_bytes(),
		);
		let scope = match &rollup.scope {
			AnalyticsScope::Site => Value::from("Site"),
			AnalyticsScope::Path(path) => {
				Value::Map(Map::new([("Path", path.as_str())]))
			}
		};
		let mut row = rollup.clone().into_row().unwrap().into_map();
		for field in [
			"by_country",
			"by_referrer",
			"by_client_kind",
			"by_status_class",
			"broken_links",
		] {
			let pairs = row
				.get(field)
				.unwrap()
				.as_map()
				.unwrap()
				.iter()
				.map(|(key, count)| {
					Value::List(vec![Value::from(key.as_str()), count.clone()])
				})
				.collect();
			row.insert(field, Value::List(pairs));
		}
		row.insert("id", id.to_string());
		row.insert("version", 1u32);
		row.insert("scope", scope);
		let table = store.rollups();
		let stored =
			StoredRow::new(format!("{}:{id}", rollup.date), Row::new(row))
				.unwrap();
		table
			.store()
			.put(table.spec().clone(), stored, Precondition::Any)
			.await
			.unwrap();
	}

	/// A full run over a store version 1 left rebuilds every day from its
	/// archive at version 2 and retires every version 1 aggregate, which
	/// every other reader refuses by name until it does.
	#[cfg(feature = "sqlite")]
	#[beet_core::test]
	async fn full_retires_an_earlier_version() {
		let store = recorded(&[
			page_view_on("2026-08-01", "/a", 1),
			page_view_on("2026-08-01", "/b", 2),
			page_view_on("2026-08-02", "/a", 3),
		])
		.await;
		let archive = BlobStore::temp();
		AnalyticsRollupRun::new(store.clone(), Some(archive.clone()))
			.call()
			.await
			.unwrap()
			.retired
			.xpect_eq(3);
		// the store as version 1 left it
		let rollups = store.rollups().get_all().await.unwrap();
		for rollup in &rollups {
			store.rollups().remove(rollup.key()).await.unwrap();
			put_version_1(&store, rollup.clone()).await;
		}
		store
			.summary(false)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("is version 1")
			.xpect_contains("`rollup --full`");

		let report = AnalyticsRollupRun::new(store.clone(), Some(archive))
			.with_full(true)
			.call()
			.await
			.unwrap();
		report.superseded.xpect_eq(rollups.len() as u32);
		report
			.to_string()
			.xpect_contains("5 rows, 5 of an earlier version retired");
		store.superseded_rollups().await.unwrap().xpect_empty();
		store.rollups().get_all().await.unwrap().xpect_eq(rollups);
		store.summary(false).await.unwrap().page_views.xpect_eq(3);
		store
			.rollups()
			.scan_stored(Scan::default())
			.await
			.unwrap()
			.into_iter()
			.map(|row| format!("{} {}", row.key(), row.cid()))
			.collect::<Vec<_>>()
			.join("\n")
			.xpect_snapshot();
	}

	/// A full run that would retire a version 1 aggregate whose day has no
	/// events or archive left to rebuild it from refuses before writing
	/// anything, naming the day.
	#[beet_core::test]
	async fn full_refuses_a_day_it_cannot_rebuild() {
		let store = recorded(&[page_view_on("2026-08-02", "/a", 1)]).await;
		for rollup in
			AnalyticsRollup::from_events(&[page_view_on("2026-08-01", "/a", 2)])
		{
			put_version_1(&store, rollup).await;
		}
		let before = store.rollups().list().await.unwrap();
		AnalyticsRollupRun::new(store.clone(), None)
			.with_full(true)
			.call()
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains(
				"1 days hold analytics aggregates of an earlier version",
			)
			.xpect_contains("lose them: 2026-08-01");
		store.rollups().list().await.unwrap().xpect_eq(before);
	}

	/// A day whose run died before its site-wide row is not complete: the
	/// summary reads its raw events, and the next run redoes it.
	#[beet_core::test]
	async fn redoes_a_day_cut_short() {
		let events = [
			page_view(2, "/a", 1),
			page_view(1, "/a", 2),
			page_view(1, "/b", 3),
		];
		let store = recorded(&events).await;
		for row in
			AnalyticsRollup::from_events(&events)
				.into_iter()
				.filter(|row| {
					row.date == events[0].date()
						|| row.scope == AnalyticsScope::Path("/a".into())
				}) {
			store.rollups().put(row).await.unwrap();
		}
		store.summary(false).await.unwrap().page_views.xpect_eq(3);
		AnalyticsRollupRun::new(store.clone(), None)
			.call()
			.await
			.unwrap()
			.dates
			.xpect_eq(vec![events[1].date()]);
		let summary = store.summary(false).await.unwrap();
		summary.page_views.xpect_eq(3);
		summary.visits.xpect_eq(3);
	}

	/// The collections a package keeping the analytics tables declares.
	#[cfg(feature = "sqlite")]
	fn analytics_collections() -> Collections {
		Collections(vec![
			AnalyticsEvent::collection().unwrap(),
			AnalyticsRollup::collection().unwrap(),
		])
	}

	/// A run over `tables` as the action at `path`, checked against
	/// `collections`, archiving into a bucket of its own.
	#[cfg(feature = "sqlite")]
	async fn granted_run(
		tables: &InMemoryTableStore,
		path: &str,
		collections: Collections,
	) -> Result<AnalyticsRollupReport> {
		let scope = PartitionScope::new(tables.clone(), None).with_grants(
			Caller::Action(FwdPath::new(path).unwrap()),
			collections,
		);
		AnalyticsRollupRun::new(
			AnalyticsStore::new(scope.direct().clone()),
			Some(BlobStore::temp()),
		)
		.call()
		.await
	}

	/// The rollup holds what the analytics collections grant it at its path
	/// and nothing else: another action reads no event, a collection naming
	/// no grant of its own refuses its write, and a table no collection
	/// declares is refused, while granted it reads, creates and retires.
	#[cfg(feature = "sqlite")]
	#[beet_core::test]
	async fn the_rollup_holds_its_grant_alone() {
		let tables = InMemoryTableStore::new();
		recorded_in(TableStore::new(tables.clone()), &[page_view(40, "/a", 1)])
			.await;
		let refusal = |err: BevyError| GrantRefusal::of(&err).unwrap().clone();

		let refused = refusal(
			granted_run(&tables, "rollup", analytics_collections())
				.await
				.unwrap_err(),
		);
		refused.verb.xpect_eq(RecordVerb::Read);
		refused.caller.xpect_eq(Caller::Action(fwd_path!("rollup")));

		let mut ungranted = analytics_collections();
		ungranted.0[1] = AnalyticsRollup::collection()
			.unwrap()
			.with_grant(RecordVerb::Create, [Grantee::Nobody]);
		let refused = refusal(
			granted_run(&tables, AnalyticsRollupJob::PATH, ungranted)
				.await
				.unwrap_err(),
		);
		refused.verb.xpect_eq(RecordVerb::Create);
		refused
			.collection
			.as_str()
			.xpect_eq("org.beet.net.analyticsRollup");

		granted_run(
			&tables,
			AnalyticsRollupJob::PATH,
			Collections(vec![AnalyticsEvent::collection().unwrap()]),
		)
		.await
		.unwrap_err()
		.to_string()
		.xpect_contains("`org.beet.net.analyticsRollup` is none of them");

		let report = granted_run(
			&tables,
			AnalyticsRollupJob::PATH,
			analytics_collections(),
		)
		.await
		.unwrap();
		report.rollups.xpect_eq(2);
		report.retired.xpect_eq(1);
	}

	/// A full run beneath its package retires the aggregates of an earlier
	/// version, which the aggregates' collection grants it, and is refused
	/// the removal without that grant.
	#[cfg(feature = "sqlite")]
	#[beet_core::test]
	async fn the_rollup_retires_under_its_grant() {
		let full_run = async |collections: Collections| {
			let tables = InMemoryTableStore::new();
			let event = page_view_on("2026-08-02", "/a", 1);
			let store =
				recorded_in(TableStore::new(tables.clone()), &[event.clone()])
					.await;
			for rollup in AnalyticsRollup::from_events(&[event]) {
				put_version_1(&store, rollup).await;
			}
			let scope = PartitionScope::new(tables, None).with_grants(
				Caller::Action(fwd_path!("analytics/rollup")),
				collections,
			);
			AnalyticsRollupRun::new(
				AnalyticsStore::new(scope.direct().clone()),
				Some(BlobStore::temp()),
			)
			.with_full(true)
			.call()
			.await
		};
		full_run(analytics_collections())
			.await
			.unwrap()
			.superseded
			.xpect_eq(2);

		let mut ungranted = analytics_collections();
		ungranted.0[1] = AnalyticsRollup::collection()
			.unwrap()
			.with_grant(RecordVerb::Delete, [Grantee::Nobody]);
		GrantRefusal::of(&full_run(ungranted).await.unwrap_err())
			.unwrap()
			.verb
			.xpect_eq(RecordVerb::Delete);
	}

	/// The job reads the partition its scope hands it and archives to its
	/// field's bucket, and refuses a request carrying no scope, naming the
	/// declaration.
	#[cfg(feature = "sqlite")]
	#[beet_core::test]
	async fn job_runs_in_its_scope() {
		let mut world =
			(AsyncPlugin, StorePlugin, analytics_plugin).into_world();
		let archive = world.spawn(InMemoryBlobStore::new()).flush();
		let tables = InMemoryTableStore::new();
		let store = AnalyticsStore::new(TableStore::new(tables.clone()));
		store.record(page_view(40, "/a", 1)).await.unwrap();
		let job = world
			.spawn(AnalyticsRollupJob {
				archive: Some(archive),
			})
			.flush();
		let mut request = Request::post("analytics/rollup");
		request.extensions.insert(PartitionScope::new(tables, None));
		world
			.entity_mut(job)
			.call::<Request, Response>(request)
			.await
			.unwrap()
			.unwrap_str()
			.await
			.xpect_contains("1 days from 1 raw events")
			.xpect_contains("archived:   1 days, 1 events");
		world
			.entity_mut(job)
			.call::<Request, Response>(Request::post("analytics/rollup"))
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("`PartitionScope`")
			.xpect_contains("`TableStore::call`");
	}
}
