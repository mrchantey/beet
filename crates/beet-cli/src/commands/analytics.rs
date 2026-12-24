use beet::prelude::*;

/// Summarize collected analytics: what kinds of clients connected, the pages they
/// viewed, and for how long.
///
/// Reads its package's tables ([`PackageTableStore`]), the ones every
/// [`AnalyticsConfig`] of the package writes to: a document loads whole in
/// every binary, so the designated declaration under the `<Stack>` has
/// already resolved the stage and service access of the launch when this
/// route dispatches. The one declaration answers writer and reader, and
/// `--service-access=remote` turns the same report onto the cloud store. A
/// store uri names one directly, for a report with no package in reach.
///
/// Two tables form one report: the daily [`AnalyticsRollup`] rows carry the
/// history, and the raw `org.beet.net.analyticsEvent` rows the days after the last of
/// them. A day is read from exactly one.
///
/// ```sh
/// beet --entry=site analytics summary                          # the site's declared store
/// beet --entry=site --service-access=remote analytics summary  # the same declaration, deployed
/// beet analytics summary --store=sqlite:target/stores/analytics.db
/// beet analytics summary --store=dynamo://beet-site--prod--analytics
/// ```
#[action]
#[derive(Component, Reflect)]
#[reflect(Component)]
pub async fn AnalyticsReport(
	/// The analytics table store, ie `sqlite:target/stores/analytics.db` or
	/// `dynamo://beetmania--prod--analytics` (a blob uri is the json tables in
	/// it), for a report over a store no entry declares. Absent, the report
	/// reads its package's tables, local or remote by `--service-access`.
	#[param]
	store: Option<StoreUri>,
	/// Report only the raw events, skipping the aggregates the long history
	/// lives in.
	#[param]
	raw_only: bool,
	cx: ActionContext<Request>,
) -> Result<Response> {
	// a store never written to (no analytics collected yet) summarizes as
	// empty rather than an error, so the command works on a fresh site
	AnalyticsReport::resolve(&cx.caller, store.as_ref())
		.await?
		.summary(raw_only)
		.await?
		.to_string()
		.xmap(Response::ok_text)
		.xok()
}

impl AnalyticsReport {
	/// The analytics tables `store` names, else the package tables of
	/// `caller`.
	async fn resolve(
		caller: &AsyncEntity,
		store: Option<&StoreUri>,
	) -> Result<AnalyticsStore> {
		match store {
			Some(uri) => TableStore::from_uri(uri)?,
			None => {
				PackageTableStore::resolve(caller).await.map_err(|err| {
					bevyhow!(
						"no analytics store: pass `--store=<uri>` for one no entry \
					 declares, or run with an entry whose package designates \
					 its tables. {err}"
					)
				})?
			}
		}
		.xmap(AnalyticsStore::new)
		.xok()
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// Dispatch the report into `world` with `args`.
	async fn exchange(world: &mut World, args: &str) -> Response {
		let host = world
			.spawn((Router, children![route::new(
				"analytics/summary",
				AnalyticsReport
			)]))
			.id();
		world
			.entity_mut(host)
			.call::<Request, Response>(
				Request::from_cli_args(CliArgs::parse(args))
					.with_header::<header::Accept>(vec![MediaType::Text]),
			)
			.await
			.unwrap()
	}

	/// Run the report in a fresh world, asserting success.
	async fn report(args: &str) -> String {
		let response =
			exchange(&mut crate::commands::render_world(), args).await;
		response.status().is_success().xpect_true();
		response.unwrap_str().await
	}

	/// A package designating a fresh temp store its tables, the report
	/// inside it, as a served entry spawns it.
	async fn package_exchange(temp: &TempDir, args: &str) -> Response {
		let mut world = crate::commands::render_world();
		let root = world.spawn(PackageStore::root(BlobStore::temp())).id();
		world.spawn((
			ChildOf(root),
			FsStore::new(AbsPath::new(temp.path()).unwrap()),
			JsonTableStore::default(),
			PackageTableStore,
		));
		let host = world
			.spawn((ChildOf(root), Router, children![route::new(
				"analytics/summary",
				AnalyticsReport
			)]))
			.id();
		world
			.entity_mut(host)
			.call::<Request, Response>(
				Request::from_cli_args(CliArgs::parse(args))
					.with_header::<header::Accept>(vec![MediaType::Text]),
			)
			.await
			.unwrap()
	}

	/// With no `--store`, the report reads its package's tables.
	#[beet::test]
	async fn reads_the_package_tables() {
		let temp = TempDir::new().unwrap();
		package_exchange(&temp, "analytics summary")
			.await
			.unwrap_str()
			.await
			.as_str()
			.xpect_contains("0 events");
	}

	/// No package and no `--store` is guidance, not a panic.
	#[beet::test]
	async fn no_package_needs_a_store() {
		exchange(&mut crate::commands::render_world(), "analytics summary")
			.await
			.into_result()
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("--store")
			.xpect_contains("belongs to no package");
	}

	/// One report over the two tables of one store: the aggregates answer
	/// the rolled up days, the raw events the days after them.
	#[beet::test]
	async fn reads_rollups_and_events() {
		let temp = TempDir::new().unwrap();
		let dir = AbsPath::new(temp.path()).unwrap();
		let store = AnalyticsStore::new(
			TableStore::from_uri(
				&StoreUri::parse(&format!("fs:{dir}")).unwrap(),
			)
			.unwrap(),
		);
		let view = |path: &str, days: u64| {
			AnalyticsEvent::new(path, AnalyticsEventData::PageView {
				duration_ms: 1_000,
				referrer: None,
				title: None,
				client: default(),
			})
			.with_timestamp(
				Timestamp::now() - Duration::from_secs(days * 86_400),
			)
		};
		store.record(view("/recent", 0)).await.unwrap();
		for row in AnalyticsRollup::from_events(&[view("/old", 2)]) {
			store.rollups().put(row).await.unwrap();
		}
		report(&format!("analytics summary --store=fs:{dir}"))
			.await
			.as_str()
			.xpect_contains("2 events: 2 page views");
	}
}
