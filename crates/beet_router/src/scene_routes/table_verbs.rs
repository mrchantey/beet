//! The verbs moving a partition between table stores and proving it moved:
//! `tables/copy`, `tables/verify`, `tables/export` and `store-verify`, each
//! taking its stores as params.
use beet_core::prelude::*;
use beet_net::prelude::*;

/// Copies a partition's rows from one table store to another
/// ([`TableCopy`]), every table it holds or those `--table` names, skipping
/// what the destination already holds, so it reruns and resumes freely.
/// Each side is a store uri or, absent, the package's tables, local or
/// deployed by `--service-access`.
///
/// ```sh
/// beet --entry=site --service-access=remote tables/copy --from=dynamo://beetmania--prod--events
/// beet tables/copy --from=sqlite:old.db --to=sqlite:new.db --since=2026-12-01
/// ```
#[action(route = "tables/copy")]
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
pub async fn CopyTables(
	/// The table store read from, ie `dynamo://beetmania--prod--events`,
	/// else the package's tables.
	#[param]
	from: Option<StoreUri>,
	/// The table store written to, else the package's tables.
	#[param]
	to: Option<StoreUri>,
	/// The partition copied, the declaration's own when absent.
	#[param]
	partition: Option<String>,
	/// A table copied, every table the source lists when none. Repeatable.
	#[param]
	table: Vec<String>,
	/// Copy only the TID-keyed rows minted from this UTC day, ie
	/// `2026-12-01`, for a second pass after a first.
	#[param]
	since: Option<Date>,
	/// Resume after `<table>/<key>`, where an interrupted copy stopped.
	#[param]
	resume: Option<String>,
	cx: ActionContext<Request>,
) -> Result<Response> {
	let (source, dest) =
		TableVerbs::stores(&cx.caller, from, to, partition.as_deref()).await?;
	let copy =
		TableCopy::new(source, dest).with_tables(TableVerbs::specs(&table));
	let copy = match since {
		Some(since) => copy.with_since(since),
		None => copy,
	};
	match resume {
		Some(resume) => copy.with_resume(TableCursor::parse(&resume)?),
		None => copy,
	}
	.run()
	.await?
	.xref()
	.xmap(Response::with_json)
}

/// Compares a partition of two table stores row for row ([`TableVerify`]),
/// answering the [`TableVerifyReport`] as json, `409` when they disagree, so
/// a gate reads the exit and the artifact both. Each side is a store uri or,
/// absent, the package's tables.
///
/// ```sh
/// beet --entry=site --service-access=remote tables/verify --from=dynamo://beetmania--prod--events > verify.json
/// ```
#[action(route = "tables/verify")]
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
pub async fn VerifyTables(
	/// The table store compared against, else the package's tables.
	#[param]
	from: Option<StoreUri>,
	/// The table store checked, else the package's tables.
	#[param]
	to: Option<StoreUri>,
	/// The partition compared, the declaration's own when absent.
	#[param]
	partition: Option<String>,
	/// A table compared, every table either side lists when none.
	/// Repeatable.
	#[param]
	table: Vec<String>,
	cx: ActionContext<Request>,
) -> Result<Response> {
	let (source, dest) =
		TableVerbs::stores(&cx.caller, from, to, partition.as_deref()).await?;
	let report = TableVerify::new(source, dest)
		.with_tables(TableVerbs::specs(&table))
		.run()
		.await?;
	TableVerbs::gate(report.agrees(), &report)
}

/// Writes a partition of a table store whole to one SQLite file in a blob
/// store (`TableExport`, with `sqlite`), the one portable artifact it is
/// exported as, answering the `TableExportReport` as json.
///
/// ```sh
/// beet tables/export --from=sqlite:data.db --dest=fs:exports --path=data.db
/// ```
#[action(route = "tables/export")]
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
pub async fn ExportTables(
	/// The table store exported, else the package's tables.
	#[param]
	from: Option<StoreUri>,
	/// The partition exported, the declaration's own when absent.
	#[param]
	partition: Option<String>,
	/// A table exported, every table the source lists when none.
	/// Repeatable.
	#[param]
	table: Vec<String>,
	/// The blob store the file is written to, ie `fs:exports`.
	#[param]
	dest: StoreUri,
	/// The file's path in `dest`, ie `beetmania.db`.
	#[param]
	path: String,
	cx: ActionContext<Request>,
) -> Result<Response> {
	let source =
		TableVerbs::store(&cx.caller, from, partition.as_deref()).await?;
	cfg_if! {
		if #[cfg(feature = "sqlite")] {
			TableExport::new(source)
				.with_tables(TableVerbs::specs(&table))
				.run(&BlobStore::from_uri(&dest)?, &FwdPath::new(path)?)
				.await?
				.xref()
				.xmap(Response::with_json)
		} else {
			let _ = (source, table, dest, path);
			bevybail!(
				"`tables/export` writes a SQLite file, which this build has no \
				 backend for (enable the `sqlite` feature)"
			)
		}
	}
}

/// Compares the objects of two blob stores by size and digest
/// ([`BlobVerify`]), the check of a `store-sync` that must have landed byte
/// for byte, answering the [`BlobVerifyReport`] as json, `409` when they
/// disagree.
///
/// ```sh
/// beet store-verify --src=s3://beetmania--prod--archive --dest=r2://archive --include='analytics/events/*'
/// ```
#[action(route = "store-verify")]
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
pub async fn VerifyStores(
	/// The store compared against.
	#[param]
	src: StoreUri,
	/// The store checked.
	#[param]
	dest: StoreUri,
	/// A glob of the paths compared, every path when none. Repeatable.
	#[param]
	include: Vec<String>,
) -> Result<Response> {
	let filter = include.iter().fold(GlobFilter::default(), |filter, glob| {
		filter.with_include(glob)
	});
	let report = BlobVerify::new(
		BlobStore::from_uri(&src)?,
		BlobStore::from_uri(&dest)?,
	)
	.with_filter(filter)
	.run()
	.await?;
	TableVerbs::gate(report.agrees(), &report)
}

/// What the table verbs share.
struct TableVerbs;

impl TableVerbs {
	/// The two stores of a copy or a comparison, partition `partition` of
	/// each, refusing two package tables, which are one store.
	async fn stores(
		caller: &AsyncEntity,
		from: Option<StoreUri>,
		to: Option<StoreUri>,
		partition: Option<&str>,
	) -> Result<(TableStore, TableStore)> {
		if from.is_none() && to.is_none() {
			bevybail!(
				"both sides would be the package's tables: pass `--from` or \
				 `--to` a store uri, ie `--from=dynamo://<table>`"
			);
		}
		(
			Self::store(caller, from, partition).await?,
			Self::store(caller, to, partition).await?,
		)
			.xok()
	}

	/// The table store `uri` names, else the package tables of `caller`,
	/// its partition `partition` where one is named.
	async fn store(
		caller: &AsyncEntity,
		uri: Option<StoreUri>,
		partition: Option<&str>,
	) -> Result<TableStore> {
		let store = match uri {
			Some(uri) => TableStore::from_uri(&uri)?,
			None => PackageTableStore::resolve(caller).await?,
		};
		match partition {
			Some(partition) => store.partition(partition),
			None => store.xok(),
		}
	}

	/// The tables `names` names, carrying no index.
	fn specs(names: &[String]) -> Vec<TableSpec> {
		names
			.iter()
			.map(|name| TableSpec::new(name.as_str()))
			.collect()
	}

	/// `report` as json, `409` where the two sides disagree.
	fn gate(agrees: bool, report: &impl serde::Serialize) -> Result<Response> {
		let response = Response::with_json(report)?;
		match agrees {
			true => response,
			false => response.with_status(StatusCode::CONFLICT),
		}
		.xok()
	}
}

// native only: its SQLite stores come from the native dev-dependency's
// `beet_net/sqlite`
#[cfg(all(test, not(target_arch = "wasm32")))]
mod test {
	use crate::prelude::*;
	use beet_action::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	/// Dispatch `args` into a router mounting the verbs.
	async fn exchange(args: String) -> Response {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let host = world
			.spawn((Router, children![
				CopyTables,
				VerifyTables,
				ExportTables,
				VerifyStores
			]))
			.id();
		world
			.entity_mut(host)
			.call::<Request, Response>(Request::from_cli_args(CliArgs::parse(
				&args,
			)))
			.await
			.unwrap()
	}

	/// A copy by uri verified agreeing, then a row changed verified
	/// disagreeing with `409`, and an export written.
	#[beet_core::test(timeout_ms = 60_000)]
	async fn copies_verifies_and_exports() {
		let dir = TempDir::new_ws().unwrap();
		let uri = |name: &str| format!("sqlite:{}", dir.path().join(name));
		let pair = format!("--from={} --to={}", uri("a.db"), uri("b.db"));
		let rows =
			TableStore::from_uri(&StoreUri::parse(&uri("a.db")).unwrap())
				.unwrap()
				.table::<table_test::NamedRow>();
		rows.put(table_test::NamedRow::new("k", 1)).await.unwrap();
		exchange(format!("tables/copy {pair}"))
			.await
			.status()
			.xpect_eq(StatusCode::OK);
		exchange(format!("tables/verify {pair}"))
			.await
			.status()
			.xpect_eq(StatusCode::OK);
		rows.put(table_test::NamedRow::new("k", 2)).await.unwrap();
		exchange(format!("tables/verify {pair}"))
			.await
			.status()
			.xpect_eq(StatusCode::CONFLICT);
		// a build with no SQLite refuses naming the feature
		exchange(format!(
			"tables/export --from={} --dest=fs:{} --path=export.db",
			uri("a.db"),
			dir.path()
		))
		.await
		.status()
		.is_success()
		.xpect_eq(cfg!(feature = "sqlite"));
		exchange("tables/copy".into())
			.await
			.status()
			.is_success()
			.xpect_false();
	}
}
