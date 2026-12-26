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
#[action]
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
#[action]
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
#[action]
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
#[action(exchange)]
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

/// Runs the table conformance suite through a Worker's signed
/// `{ServeTables}` mount in a partition of its own, removed after, then sends
/// the mount an unsigned read and write, each refused `401`: check g's object
/// path. The mount is `--mount`, else the one the package's tables declare for
/// the launch's stage, and each request is signed with the package's runtime
/// key as the launch resolves it: under remote access the stack's secret
/// store, so the key never leaves the process, and locally the launch's own
/// `BEET_RUNTIME_KEY`, the one a local `wrangler dev` was given. Answers each
/// check passed, a failing case failing the verb naming it.
///
/// ```sh
/// beet --entry=site --stage=dev --service-access=remote tables/conformance
/// beet tables/conformance --mount=http://127.0.0.1:8787/_tables
/// ```
///
/// Each run leaves an empty object in the namespace, the partition's, so it
/// refuses the `prod` stage.
#[cfg(feature = "testing")]
#[action]
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
pub async fn TableConformance(
	/// The `{ServeTables}` run through, ie `http://127.0.0.1:8787/_tables`,
	/// else the package's tables' mount at the launch's stage.
	#[param]
	mount: Option<Url>,
	cx: ActionContext<Request>,
) -> Result<Response> {
	let mount = TableConformance::mount(&cx.caller, mount).await?;
	let keyring = TableConformance::keyring(&cx.caller).await?;
	let client = TableWireClient::connect(TableWireTransport::http(
		mount.to_string(),
		RuntimeKeyClient::new(keyring),
	)?)
	.await?;
	let partition = format!("conformance-{}", Tid::now());
	let store = TableStore::new(client).partition(&partition)?;
	let mut passed = Vec::new();
	// the suite's matchers panic on a failing case
	async_ext::catch_panic(async move {
		table_test::run(store).await;
		Ok(())
	})
	.await?;
	passed.push(format!("the conformance suite, in partition `{partition}`"));
	let url = format!("{mount}/{partition}/tables");
	for request in [Request::get(&url), Request::put(&url).with_body("{}")] {
		let method = request.method().to_string().to_uppercase();
		let status = request.send().await?.status();
		if status != StatusCode::UNAUTHORIZED {
			bevybail!(
				"an unsigned {method} of {url} answered {status}, not 401"
			);
		}
		passed.push(format!("an unsigned {method} refused 401"));
	}
	Response::ok_text(passed.join("\n")).xok()
}

#[cfg(feature = "testing")]
impl TableConformance {
	/// The key the run signs with: under remote access the package's, read
	/// from its stack's secret store once it lands, and locally the
	/// package's where it declares one, else the launch's own ring
	/// (`BEET_RUNTIME_KEY`), so the workspace's entry, declaring none, runs
	/// beside a `local` Worker holding the site's compile lock.
	async fn keyring(caller: &AsyncEntity) -> Result<RuntimeKeyring> {
		if BootstrapConfig::get().service_access == ServiceAccess::Remote {
			return RuntimeKey::resolve(caller).await;
		}
		match caller
			.with_state::<RuntimeKeyQuery, _>(|entity, query| {
				query.find(entity)
			})
			.await?
		{
			Ok(Some(keyring)) => keyring,
			_ => RuntimeKeyring::local(RuntimeKey::LABEL, RuntimeKey::ENV),
		}
		.xok()
	}

	/// `mount`, else the one the package's tables declare for the launch's
	/// stage, reached signed only under remote access, which holds the
	/// stage's key. Refused at `prod`, whose namespace would keep the suite's
	/// object.
	async fn mount(caller: &AsyncEntity, mount: Option<Url>) -> Result<Url> {
		let config = BootstrapConfig::get();
		let stage = config.stage.clone();
		if stage == StageName::PROD {
			bevybail!(
				"`tables/conformance` leaves its partition's object in the \
				 namespace, so it never runs at `prod`: check g there is a \
				 signed read and an unsigned refusal"
			);
		}
		if let Some(mount) = mount {
			return mount.xok();
		}
		if config.service_access != ServiceAccess::Remote {
			bevybail!(
				"`tables/conformance` runs through a Worker's mount: pass \
				 `--service-access=remote` for the stage's, signed with its \
				 key, or `--mount` for a local Worker's"
			);
		}
		caller
			.with_world(move |world, entity| -> Result<Url> {
				let declaration = world
					.with_state::<PackageTableStoreQuery, _>(|query| {
						query.declaration(entity)
					})?;
				world
					.get::<DurableObjectStore>(declaration)
					.and_then(|store| store.mount_at(&stage).cloned())
					.ok_or_else(|| {
						bevyhow!(
							"the package's tables are no `DurableObjectStore` \
							 mounted at the stage `{stage}`: pass `--mount`"
						)
					})
			})
			.await?
	}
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

	/// `report` as json, `409` where the two sides disagree, the report the
	/// program's [`Answer`] either way, so a gate keeps it from stdout.
	fn gate(agrees: bool, report: &impl serde::Serialize) -> Result<Response> {
		let response = Response::with_json(report)?;
		match agrees {
			true => response,
			false => response.with_answer_status(StatusCode::CONFLICT),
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
		exchange_in(
			children![
				route::new("tables/copy", CopyTables),
				route::new("tables/verify", VerifyTables),
				route::new("tables/export", ExportTables),
				route::new("store-verify", VerifyStores)
			],
			&args,
		)
		.await
	}

	/// Dispatch `args` into a router mounting `verbs`.
	async fn exchange_in(verbs: impl Bundle, args: &str) -> Response {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let host = world.spawn((Router, verbs)).id();
		world
			.entity_mut(host)
			.call::<Request, Response>(Request::from_cli_args(CliArgs::parse(
				args,
			)))
			.await
			.unwrap()
	}

	/// Reaching its tables locally, the conformance run refuses naming the
	/// flag that reaches a deployed mount, before it writes anything.
	#[cfg(feature = "testing")]
	#[beet_core::test]
	async fn conformance_runs_only_through_a_deployed_mount() {
		exchange_in(
			children![route::new("tables/conformance", TableConformance)],
			"tables/conformance",
		)
		.await
		.text()
		.await
		.unwrap()
		.xpect_contains("pass `--service-access=remote`")
		.xpect_contains("or `--mount`");
	}

	/// Through a signed `{ServeTables}` over a native host, the suite passes
	/// in a partition of its own and both unsigned requests are refused, the
	/// verb signing with the package key its launch holds.
	#[cfg(feature = "testing")]
	#[beet_core::test(timeout_ms = 120_000)]
	async fn conformance_passes_through_a_signed_mount() {
		// apart from any other test's key
		const KEY_ENV: &str = "BEET_TEST_TABLE_CONFORMANCE_KEY";
		let dir = TempDir::new_ws().unwrap();
		let path = dir.path().clone();
		let url = HttpServer::spawn_test_world(move |app, server| {
			app.add_plugins((
				WakeRunnerPlugin::minimal(),
				ServerPlugin,
				RouterPlugin,
			))
			.spawn((PackageStore::root(BlobStore::temp()), children![
				RuntimeKey::default().with_env(KEY_ENV),
				(server, children![(
					Router,
					DurableObjectStore::new("TABLES").with_dir(path),
					PackageTableStore,
					children![route::new("tables", ServeTables)]
				)]),
			]));
		})
		.await;
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let root = world.spawn(PackageStore::root(BlobStore::temp())).id();
		world.spawn((ChildOf(root), RuntimeKey::default().with_env(KEY_ENV)));
		let router = world
			.spawn((ChildOf(root), Router, children![route::new(
				"tables/conformance",
				TableConformance
			)]))
			.id();
		let response = world
			.entity_mut(router)
			.call::<Request, Response>(Request::from_cli_args(CliArgs::parse(
				&format!("tables/conformance --mount={url}/tables"),
			)))
			.await
			.unwrap();
		response.status().xpect_eq(StatusCode::OK);
		response
			.text()
			.await
			.unwrap()
			.xpect_contains("the conformance suite, in partition `conformance-")
			.xpect_contains("an unsigned GET refused 401")
			.xpect_contains("an unsigned PUT refused 401");
	}

	/// A copy by uri verified agreeing, then a row changed verified
	/// disagreeing with `409`, the report its answer still, and an export
	/// written.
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
		let disagreeing = exchange(format!("tables/verify {pair}")).await;
		disagreeing.status().xpect_eq(StatusCode::CONFLICT);
		disagreeing.parts.is_answer().xpect_true();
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
