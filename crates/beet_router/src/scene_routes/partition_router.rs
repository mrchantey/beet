//! A table store's partition actions: the url space they are authored in,
//! and the call running one where its partition is hosted.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// The partition actions of the table store declared on its parent: a
/// [`Router`] whose routes run where the store's partitions are hosted, one
/// request at a time with that partition's wire, each reading its partition
/// through its [`PartitionScope`]. A url space of its own that no served
/// router reaches, so a visitor never calls an action directly: a caller
/// sends one through the store ([`TableStore::call`]), or from a route with
/// [`PartitionCall`]. The net crate's README, "Tables", has the rules an
/// action keeps.
///
/// Where the store hosts its partitions in this process (a
/// [`DurableObjectStore`] natively, or in the [`DurableObjectWorld`] a
/// Worker's objects run their actions in), the router fills the
/// [`PartitionHandlerCell`] landing beside it with an exchange into itself,
/// whichever of the two lands first. A store that hosts nothing refuses every
/// call with `TableError::Unsupported`, and a path none of the router's
/// routes matches is refused naming the route to declare.
///
/// Everything at or beneath it is a partition action's ([`PartitionActions`]),
/// so its package tables refuse rather than call the host running it, which
/// would wait on it. Its url space is lenient, as a site's is: a request
/// keeps every param it carries, an action reading those it declares, so one
/// forwarded from a link (`?utm_source=..`) reaches the action. A strict
/// caller, a command line, has its [`PartitionCall`] refuse a misspelt one
/// before it forwards.
///
/// ```html
/// <DurableObjectStore binding="TABLES" {PackageTableStore}>
/// 	<PartitionRouter>
/// 		<Route path="analytics/rollup" {AnalyticsRollupJob{archive: $entity:archive}}/>
/// 	</PartitionRouter>
/// </DurableObjectStore>
/// ```
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
#[require(Router, PartitionActions)]
#[component(on_add = PartitionRouter::on_add)]
pub struct PartitionRouter;

impl TypeInstaller for PartitionRouter {
	fn install(app: &mut App) {
		app.register_type::<Self>()
			.register_type::<PartitionActions>()
			.register_type::<PartitionCall>()
			.add_observer(Self::on_insert_cell);
		#[cfg(any(test, feature = "testing"))]
		partition_test::install(app);
	}
}

impl PartitionRouter {
	/// Fill the cell of the store declared on the parent, if it has landed.
	fn on_add(mut world: DeferredWorld, cx: HookContext) {
		let Some(store) = world.get::<ChildOf>(cx.entity).map(ChildOf::parent)
		else {
			return;
		};
		if let Some(cell) = world.get::<PartitionHandlerCell>(store).cloned() {
			Self::install(&mut world, cx.entity, &cell);
		}
	}

	/// Fill a landed cell from the router declared beneath its store.
	fn on_insert_cell(
		ev: On<Insert<PartitionHandlerCell>>,
		mut world: DeferredWorld,
	) {
		let store = ev.event_target();
		let Some(cell) = world.get::<PartitionHandlerCell>(store).cloned()
		else {
			return;
		};
		let routers = world
			.get::<Children>(store)
			.map(|children| {
				children
					.iter()
					.filter(|child| world.entity(*child).contains::<Self>())
					.collect::<Vec<_>>()
			})
			.unwrap_or_default();
		for router in routers {
			Self::install(&mut world, router, &cell);
		}
	}

	/// Set `cell` to run each action through `router`, raising a second
	/// router's refusal.
	fn install(
		world: &mut DeferredWorld,
		router: Entity,
		cell: &PartitionHandlerCell,
	) {
		let result = match world.get_resource::<AsyncWorld>() {
			Some(async_world) => {
				cell.set(Self::handler(async_world.entity(router)))
			}
			None => Err(bevyhow!(
				"a `<PartitionRouter>` runs its actions through the async \
				 world: add the `AsyncPlugin`"
			)),
		};
		if let Err(err) = result {
			world.commands().handle_command_error::<Self>(err);
		}
	}

	/// The handler exchanging each action's request into `router`, a path it
	/// has no route for refused naming the route to declare.
	fn handler(router: AsyncEntity) -> PartitionHandler {
		PartitionHandler::new(move |request: Request| {
			let router = router.clone();
			async move {
				router
					.run_async_local_then(async move |router| {
						let path = request.path().clone();
						let routed = router
							.world()
							.with_state::<Query<&RouteTree>, _>({
								let path = path.clone();
								let router = router.id();
								move |trees| {
									trees.get(router).is_ok_and(|tree| {
										tree.find(&path).is_some()
									})
								}
							})
							.await;
						match routed {
							true => router.exchange(request).await,
							false => Self::no_route(&path),
						}
						.xok()
					})
					.await
			}
		})
	}

	/// The refusal of an action at `path` the router has no route for.
	fn no_route(path: &[SmolStr]) -> Response {
		let path = path.join("/");
		Response::status_text(
			StatusCode::NOT_FOUND,
			format!(
				"no partition action at `{path}`: declare `<Route \
				 path=\"{path}\" {{..}}/>` in the `<PartitionRouter>` beneath \
				 the table store's declaration"
			),
		)
	}
}

/// Runs the partition action at `path` where its partition is hosted,
/// answering what the action answers: the request is forwarded to the
/// `<PartitionRouter>` beneath the package's tables ([`PackageTableStore`]),
/// or beneath the table store `store` names, its method, headers and body
/// untouched and its params those its own route does not declare. It takes
/// any param, so `--help` marks it as forwarding, and in a strict url space
/// ([`RejectUnknownParams`]) refuses one the action's route does not take, as
/// the caller's world declares it, before forwarding.
///
/// ```html
/// <Route path="rollup" {PartitionCall{path: "analytics/rollup"}}/>
/// ```
///
/// ## Errors
/// Errors when called from within a partition action, which would wait on
/// itself or on a partition waiting on it, and as the store refuses: a store
/// that hosts nothing with `TableError::Unsupported`, a host with no
/// `<PartitionRouter>` or a router without the path naming what to declare.
#[action]
#[derive(Debug, Default, Clone, Component, Reflect, MapEntities)]
#[reflect(Component, Default, MapEntities)]
pub async fn PartitionCall(
	/// The action's path in the partition router, ie `analytics/rollup`.
	#[field(required)]
	path: String,
	/// The table store declaration whose partitions run the action, the
	/// package's tables when absent.
	#[field]
	#[entities]
	store: Option<Entity>,
	any: AnyParams,
	cx: ActionContext<Request>,
) -> Result<Response> {
	if PartitionScope::of(&cx.input).is_ok() {
		bevybail!(
			"`PartitionCall` to `{path}` from within a partition action, \
			 which would wait on itself or on a partition waiting on it: run \
			 the work in that action instead"
		);
	}
	let declaration = store;
	let store = match store {
		Some(store) => {
			TableStore::declared(&cx.world(), store, "`PartitionCall`").await?
		}
		None => PackageTableStore::resolve(&cx.caller).await?,
	};
	let pattern = cx
		.caller
		.with_state::<ParamsQuery, _>(|entity, query| query.of(entity))
		.await??;
	let path = path
		.split('/')
		.filter(|segment| !segment.is_empty())
		.map(SmolStr::from)
		.collect::<Vec<_>>();
	let mut request = cx.input;
	*request.url_mut().params_mut() = any.undeclared(&pattern);
	request.url_mut().set_path(path.clone());
	let parts = request.request_parts().clone();
	if let Some(refusal) = cx
		.caller
		.with_state::<PartitionCallQuery, _>(move |caller, query| {
			query.refusal(caller, declaration, &path, &parts)
		})
		.await?
	{
		return refusal.xmap(Response::from).xok();
	}
	store.call(request).await
}

/// What a [`PartitionCall`] checks before it forwards: the action's route as
/// the caller's world declares it, in the `<PartitionRouter>` beneath the
/// store's declaration.
#[derive(SystemParam)]
struct PartitionCallQuery<'w, 's> {
	packages: PackageTableStoreQuery<'w, 's>,
	routers: AncestorQuery<'w, 's, (), With<Router>>,
	strict: RejectUnknownParamsQuery<'w, 's>,
	children: Query<'w, 's, &'static Children>,
	partition_routers: Query<'w, 's, &'static RouteTree, With<PartitionRouter>>,
}

impl PartitionCallQuery<'_, '_> {
	/// The `400` refusing a param the action at `path` does not take, when
	/// `caller`'s own url space is strict ([`RejectUnknownParams`]), so a
	/// command line refuses a misspelt flag while a link's `?utm_source`
	/// reaches the action. `None` where the caller's url space is lenient,
	/// or its world declares no such route beneath `declaration` (the
	/// package's tables when absent), leaving the host to answer.
	fn refusal(
		&self,
		caller: Entity,
		declaration: Option<Entity>,
		path: &[SmolStr],
		parts: &RequestParts,
	) -> Option<HttpError> {
		if !self
			.routers
			.get_entity(caller)
			.is_ok_and(|router| self.strict.governs(router))
		{
			return None;
		}
		let declaration = declaration
			.map_or_else(|| self.packages.declaration(caller), Ok)
			.ok()?;
		let node = self
			.children
			.get(declaration)
			.into_iter()
			.flatten()
			.filter_map(|child| self.partition_routers.get(*child).ok())
			.find_map(|tree| tree.find(path))?;
		let refusal = node.params.refusal(parts, ParamsValidation::Strict)?;
		HttpError::bad_request(format!(
			"{refusal}\nchecked against the partition action `{}`, the \
			 `<Route path=\"{0}\">` in the `<PartitionRouter>` beneath the \
			 table store's declaration\n",
			path.join("/")
		))
		.xsome()
	}
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	/// The environment record the http mount reads its key from, apart from
	/// any other test's.
	#[cfg(feature = "json")]
	const KEY_ENV: &str = "BEET_TEST_PARTITION_ROUTER_KEY";

	/// The caller's router, each route a [`PartitionCall`] to the action of
	/// its own path, and `missing` to one the partition router lacks.
	fn caller_routes() -> impl Bundle {
		let call = |path: &str| {
			route::new(path, PartitionCall {
				path: Some(path.into()),
				..default()
			})
		};
		(Router, children![
			call("count"),
			call("nested/own"),
			call("nested/other"),
			call("nested/call"),
			call("missing"),
			call("analytics/rollup"),
		])
	}

	/// The callers' world and router, and the store their package tables
	/// reach.
	struct Callers {
		world: World,
		router: Entity,
		/// Whether the host's failures reach the caller redacted, as a
		/// release build answers a remote caller, the report logged there.
		redacted: bool,
	}

	impl Callers {
		/// A world whose package's tables are `tables`, and whose router
		/// calls into them.
		fn new(tables: impl Bundle) -> Self { Self::build(|_| tables) }

		/// A world whose package's tables are what `tables` spawns into it,
		/// and whose router calls into them.
		fn build<B: Bundle>(tables: impl FnOnce(&mut World) -> B) -> Self {
			let mut world = (AsyncPlugin, RouterPlugin).into_world();
			let root = world.spawn(PackageStore::root(BlobStore::temp())).id();
			let tables = tables(&mut world);
			world.spawn((ChildOf(root), tables, PackageTableStore));
			let router = world.spawn((ChildOf(root), caller_routes())).flush();
			Self {
				world,
				router,
				redacted: false,
			}
		}

		/// These callers, the host's failures reaching them redacted.
		fn redacted(mut self) -> Self {
			self.redacted = true;
			self
		}

		/// Assert a failure's text names `expected`, unless redacted.
		fn xpect_failure(
			&self,
			(status, text): (StatusCode, String),
			expected: &str,
		) {
			status.is_success().xpect_false();
			match self.redacted {
				true => {
					text.xpect_eq("Internal Server Error");
				}
				false => {
					text.xpect_contains(expected);
				}
			}
		}

		/// The native host: a `DurableObjectStore` under a temp dir, its
		/// partition router beneath it.
		fn native(dir: &TempDir) -> Self {
			Self::new((
				DurableObjectStore::new("TABLES").with_dir(dir.path().clone()),
				children![(
					PartitionRouter,
					partition_test::partition_routes()
				)],
			))
		}

		/// A client of a `<ServeTables/>` on a local http server, the mount
		/// over a native host with its partition router, each request
		/// signed with the package's runtime key.
		#[cfg(feature = "json")]
		async fn http(dir: &TempDir) -> Self {
			let dir = dir.path().clone();
			let url = HttpServer::spawn_test_world(move |app, server| {
				app.add_plugins((MinimalPlugins, ServerPlugin, RouterPlugin))
					.spawn((PackageStore::root(BlobStore::temp()), children![
						RuntimeKey::default().with_env(KEY_ENV),
						(server, children![(
							Router,
							DurableObjectStore::new("TABLES").with_dir(dir),
							PackageTableStore,
							children![
								ServeTables {
									prefix: "tables".into()
								}
								.into_snippet_bundle(),
								(
									PartitionRouter,
									partition_test::partition_routes()
								),
							]
						)]),
					]));
			})
			.await;
			let client = TableWireClient::connect(
				TableWireTransport::http(
					format!("{url}/tables"),
					RuntimeKeyClient::new(RuntimeKeyring::local(
						RuntimeKey::LABEL,
						KEY_ENV,
					)),
				)
				.unwrap(),
			)
			.await
			.unwrap();
			Self::new(TableStore::new(client))
		}

		/// The caller's answer to a post to `path`, its status and text.
		async fn post(&mut self, path: &str) -> (StatusCode, String) {
			self.send(Request::post(path)).await
		}

		/// The caller's answer to `request`, its status and text.
		async fn send(&mut self, request: Request) -> (StatusCode, String) {
			let response =
				self.world.entity_mut(self.router).exchange(request).await;
			(response.status(), response.text().await.unwrap())
		}

		/// The answers to two posts to `path` at once, sorted, and the same
		/// sent straight to partition `lobby` through the package's tables.
		async fn twice(&mut self, path: &'static str) -> [Vec<String>; 2] {
			self.world
				.entity_mut(self.router)
				.run_async_then(async move |router| -> Result<_> {
					let answers = async |responses: Vec<Response>| {
						let mut answers = Vec::new();
						for response in responses {
							answers.push(response.text().await?);
						}
						answers.sort();
						answers.xok::<BevyError>()
					};
					let routed = async_ext::join_all([
						router.exchange(Request::post(path)),
						router.exchange(Request::post(path)),
					])
					.await;
					let lobby = PackageTableStore::resolve(&router)
						.await?
						.partition("lobby")?;
					let direct = async_ext::try_join_all([
						lobby.call(Request::post(path)),
						lobby.call(Request::post(path)),
					])
					.await?;
					[answers(routed).await?, answers(direct).await?].xok()
				})
				.await
				.unwrap()
		}
	}

	/// The case set every hosting store passes.
	async fn cases(mut callers: Callers) {
		// two actions reading then writing one counter lose nothing, with
		// no precondition or retry in the body
		let pair = vec!["1".to_string(), "2".to_string()];
		callers.twice("/count").await.xpect_eq([pair.clone(), pair]);
		callers
			.post("/count")
			.await
			.xpect_eq((StatusCode::OK, "3".to_string()));
		// a path the partition router lacks names the route to declare
		let (status, text) = callers.post("/missing").await;
		status.xpect_eq(StatusCode::NOT_FOUND);
		text.xpect_contains("declare `<Route path=\"missing\" {..}/>`")
			.xpect_contains("`<PartitionRouter>`");
		// an action reaching its own partition, or another's action, through
		// the store answers rather than waiting on itself
		for nested in ["/nested/own", "/nested/other"] {
			let failure = callers.post(nested).await;
			callers
				.xpect_failure(failure, "runs beneath a `<PartitionRouter>`");
		}
		let failure = callers.post("/nested/call").await;
		callers.xpect_failure(failure, "from within a partition action");
	}

	/// Natively, the declaration's own host runs its actions.
	#[beet_core::test(timeout_ms = 60_000)]
	async fn runs_in_a_native_host() {
		let dir = TempDir::new_ws().unwrap();
		cases(Callers::native(&dir)).await;
	}

	/// Through a signed `<ServeTables/>`, which forwards each action to its
	/// store's host.
	#[cfg(feature = "json")]
	#[beet_core::test(timeout_ms = 120_000)]
	async fn runs_through_a_mount() {
		let dir = TempDir::new_ws().unwrap();
		cases(Callers::http(&dir).await).await;
	}

	/// In a Worker, each object's actions through a world of the Worker's
	/// own entry: the fixture under `wrangler dev`, the Worker started from
	/// the shell running this test (`partition_test::WORKER_ENTRY` has the
	/// steps). The case set through the signed mount, a release build
	/// redacting its refusals (each logged by the Worker), then a wire
	/// write sent to an object during an action, from inside the Worker,
	/// landing after it.
	#[beet_core::test(timeout_ms = 300_000)]
	#[ignore = "needs the fixture under `wrangler dev` on 127.0.0.1:8787"]
	async fn runs_in_an_object() {
		cases(
			Callers::new(TableStore::new(
				table_test::wrangler_dev("tables").await,
			))
			.redacted(),
		)
		.await;
		// a wire write sent during an action lands after it
		Request::post(table_test::wrangler_dev_url("interleave"))
			.send()
			.await
			.unwrap()
			.text()
			.await
			.unwrap()
			.xpect_eq("100");
	}

	/// The world a Worker's objects run their actions in, natively: the
	/// fixture's declaration lands as the host of its router's actions,
	/// each answered with the scope the object hands it, while its table
	/// store refuses naming the scope; another binding has no router.
	#[cfg(all(feature = "json", feature = "compile"))]
	#[beet_core::test]
	async fn runs_in_an_object_world() {
		let store = BlobStore::temp();
		store
			.insert(&fwd_path!("main.bsx"), partition_test::WORKER_ENTRY)
			.await
			.unwrap();
		let mut app = App::new();
		app.add_plugins((
			AsyncPlugin,
			RouterPlugin,
			FetchRuntimePlugin,
			DurableObjectWorld,
		));
		let mut fetch_world = FetchWorld::build(
			app,
			ResolvedEntry::source(store, fwd_path!("main.bsx")),
		)
		.await
		.unwrap();
		let world = fetch_world.world_mut();
		let scope = PartitionScope::new(
			InMemoryTableStore::new(),
			Some(PartitionId::parse("lobby").unwrap()),
		);
		let mut call = async |binding: &str, path: &str| {
			let mut request = Request::post(path);
			request.extensions.insert(scope.clone());
			request
				.extensions
				.insert(DurableObjectAddress::new(binding, None));
			let response =
				DurableObjectWorld::call(world, request).await.unwrap();
			(response.status(), response.text().await.unwrap())
		};
		call("TABLES", "/count")
			.await
			.xpect_eq((StatusCode::OK, "1".to_string()));
		call("TABLES", "/count")
			.await
			.xpect_eq((StatusCode::OK, "2".to_string()));
		call("TABLES", "/missing")
			.await
			.0
			.xpect_eq(StatusCode::NOT_FOUND);
		call("TABLES", "/nested/own")
			.await
			.1
			.xpect_contains("runs beneath a `<PartitionRouter>`");
		call("TABLES", "/nested/call")
			.await
			.1
			.xpect_contains("from within a partition action");
		let (status, text) = call("OTHER", "/count").await;
		status.xpect_eq(StatusCode::NOT_IMPLEMENTED);
		text.xpect_contains("`DurableObjectStore` `OTHER`")
			.xpect_contains("declare a `<PartitionRouter>`");
		// the declaration's own table store never reaches an object
		world
			.with_state::<Query<&TableStore, With<DurableObjectStore>>, _>(
				|stores| stores.single().unwrap().clone(),
			)
			.table::<table_test::NamedRow>()
			.get("count")
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("`PartitionScope`");
	}

	/// A store that hosts nothing refuses every call naming the declaration
	/// that hosts one, the package's tables or a store named by field.
	#[beet_core::test]
	async fn refuses_unhosted() {
		let mut callers =
			Callers::new(TableStore::new(InMemoryTableStore::new()));
		let (status, text) = callers.post("/count").await;
		status.is_success().xpect_false();
		text.xpect_contains("does not support partition actions")
			.xpect_contains("`<DurableObjectStore/>`");
		let store = callers
			.world
			.spawn(TableStore::new(InMemoryTableStore::new()))
			.id();
		callers
			.world
			.spawn((
				ChildOf(callers.router),
				route::new("named", PartitionCall {
					path: Some("count".into()),
					store: Some(store),
				}),
			))
			.flush();
		callers
			.post("/named")
			.await
			.1
			.xpect_contains("`<DurableObjectStore/>`");
	}

	/// A host whose declaration has no partition router answers naming it.
	#[beet_core::test]
	async fn refuses_without_a_router() {
		let dir = TempDir::new_ws().unwrap();
		let (status, text) = Callers::new(
			DurableObjectStore::new("TABLES").with_dir(dir.path().clone()),
		)
		.post("/count")
		.await;
		status.xpect_eq(StatusCode::NOT_IMPLEMENTED);
		text.xpect_contains("declare a `<PartitionRouter>`");
	}

	/// A router fills its store's cell whichever lands first, the store's
	/// host or the router.
	#[beet_core::test]
	fn installs_in_either_order() {
		let dir = TempDir::new_ws().unwrap();
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let store = world
			.spawn(
				DurableObjectStore::new("TABLES").with_dir(dir.path().clone()),
			)
			.flush();
		let cell = world
			.entity(store)
			.get::<PartitionHandlerCell>()
			.unwrap()
			.clone();
		cell.get().is_none().xpect_true();
		world.spawn((ChildOf(store), PartitionRouter));
		cell.get().is_some().xpect_true();
	}

	/// A second partition router beneath one store is refused.
	#[beet_core::test]
	#[should_panic = "already run the actions of a `<PartitionRouter>`"]
	fn refuses_a_second_router() {
		let dir = TempDir::new_ws().unwrap();
		(AsyncPlugin, RouterPlugin).into_world().spawn((
			DurableObjectStore::new("TABLES").with_dir(dir.path().clone()),
			children![PartitionRouter, PartitionRouter],
		));
	}

	/// The analytics rollup as a partition action of a native host: its
	/// tables the host's own partition, its archive a bucket of its own,
	/// and the same events recorded in a plain store for a run outside any
	/// host to compare against.
	#[cfg(feature = "json")]
	struct Rollup {
		callers: Callers,
		/// The host's partition, reached through its wire.
		hosted: AnalyticsStore,
		/// The same events, rolled up directly.
		reference: AnalyticsStore,
		archive: BlobStore,
	}

	#[cfg(feature = "json")]
	impl Rollup {
		/// A host under `dir` holding a page view of `/cold` 40 days ago,
		/// `/warm` yesterday and `/today` today.
		async fn new(dir: &TempDir) -> Self {
			let dir = dir.path().clone();
			let mut archive = None;
			let mut callers = Callers::build(|world| {
				let entity = world.spawn(InMemoryBlobStore::new()).flush();
				archive = Some(entity);
				(DurableObjectStore::new("TABLES").with_dir(dir), children![
					(PartitionRouter, children![route::new(
						"analytics/rollup",
						AnalyticsRollupJob {
							archive: Some(entity),
						}
					)])
				])
			});
			let world = &mut callers.world;
			let archive = world
				.entity(archive.unwrap())
				.get::<BlobStore>()
				.unwrap()
				.clone();
			let hosted = world
				.query_filtered::<&TableStore, With<DurableObjectStore>>()
				.single(world)
				.unwrap()
				.clone()
				.xmap(AnalyticsStore::new);
			let reference =
				AnalyticsStore::new(TableStore::new(InMemoryTableStore::new()));
			for (days, path, session) in
				[(40, "/cold", 1), (1, "/warm", 2), (0, "/today", 3)]
			{
				let event = analytics_test::page_view(days, path, session);
				hosted.record(event.clone()).await.unwrap();
				reference.record(event).await.unwrap();
			}
			Self {
				callers,
				hosted,
				reference,
				archive,
			}
		}

		/// Every aggregate `store` holds, in key order.
		async fn rollups(store: &AnalyticsStore) -> Vec<AnalyticsRollup> {
			let mut rows = store.rollups().get_all().await.unwrap();
			rows.sort_by_key(|row| row.key());
			rows
		}
	}

	/// The rollup runs in its host's partition through a `PartitionCall`,
	/// its aggregates identical to a run outside any host, its cold day
	/// archived, and a rerun finding nothing due.
	#[cfg(feature = "json")]
	#[beet_core::test(timeout_ms = 60_000)]
	async fn rolls_up_in_its_partition() {
		let dir = TempDir::new_ws().unwrap();
		let mut rollup = Rollup::new(&dir).await;
		let (status, text) = rollup.callers.post("/analytics/rollup").await;
		status.xpect_eq(StatusCode::OK);
		text.xpect_contains("2 days from 2 raw events")
			.xpect_contains("archived:   1 days, 1 events");
		AnalyticsRollupRun::new(
			rollup.reference.clone(),
			Some(BlobStore::temp()),
		)
		.call()
		.await
		.unwrap();
		Rollup::rollups(&rollup.hosted)
			.await
			.xpect_eq(Rollup::rollups(&rollup.reference).await);
		let cold = Date::today().add_days(-40);
		rollup
			.archive
			.exists(&AnalyticsRollupRun::archive_path(cold))
			.await
			.unwrap()
			.xpect_true();
		rollup.hosted.day(cold).await.unwrap().xpect_empty();
		rollup
			.callers
			.post("/analytics/rollup")
			.await
			.1
			.xpect_contains("0 days from 0 raw events")
			.xpect_contains("archived:   0 days, 0 events");
	}

	/// Two runs at once over one host write each aggregate once and each
	/// archive once: the second waits for the first, then finds nothing
	/// due.
	#[cfg(feature = "json")]
	#[beet_core::test(timeout_ms = 60_000)]
	async fn runs_one_rollup_at_a_time() {
		let dir = TempDir::new_ws().unwrap();
		let mut rollup = Rollup::new(&dir).await;
		let mut answers = rollup
			.callers
			.world
			.entity_mut(rollup.callers.router)
			.run_async_then(async move |router| -> Result<Vec<String>> {
				let mut answers = Vec::new();
				for response in async_ext::join_all([
					router.exchange(Request::post("/analytics/rollup")),
					router.exchange(Request::post("/analytics/rollup")),
				])
				.await
				{
					answers.push(response.into_result().await?.text().await?);
				}
				answers.xok()
			})
			.await
			.unwrap();
		answers.sort();
		answers[0]
			.as_str()
			.xpect_contains("0 days from 0 raw events")
			.xpect_contains("archived:   0 days, 0 events");
		answers[1]
			.as_str()
			.xpect_contains("2 days from 2 raw events")
			.xpect_contains("archived:   1 days, 1 events");
	}

	/// A caller's url space decides how its params are checked: a strict
	/// one, as a CLI calls it, refuses a param the job does not take before
	/// anything runs, and a lenient one, as a site calls it, forwards it
	/// beside the params the job reads.
	#[cfg(feature = "json")]
	#[beet_core::test(timeout_ms = 60_000)]
	async fn checks_params_as_its_caller_does() {
		let dir = TempDir::new_ws().unwrap();
		let mut rollup = Rollup::new(&dir).await;
		let router = rollup.callers.router;
		rollup
			.callers
			.world
			.entity_mut(router)
			.insert(RejectUnknownParams);
		let cli = |args: &str| Request::from_cli_args(CliArgs::parse(args));
		let (status, text) = rollup
			.callers
			.send(cli("analytics rollup --keep-dayz=0"))
			.await;
		status.xpect_eq(StatusCode::BAD_REQUEST);
		text.xpect_contains("keep-dayz")
			.xpect_contains("keep-days")
			.xpect_contains("partition action `analytics/rollup`");
		// refused before the call, the cold day still raw
		let cold = Date::today().add_days(-40);
		rollup
			.hosted
			.day(cold)
			.await
			.unwrap()
			.is_empty()
			.xpect_false();
		rollup
			.callers
			.world
			.entity_mut(router)
			.remove::<RejectUnknownParams>();
		let (status, text) = rollup
			.callers
			.post("/analytics/rollup?utm_source=feed&keep-days=0")
			.await;
		status.xpect_eq(StatusCode::OK);
		text.xpect_contains("archived:   2 days, 2 events");
	}

	/// Answers the params its request holds.
	#[action]
	#[derive(Default, Clone, Component, Reflect)]
	#[reflect(Component)]
	async fn EchoParams(any: AnyParams) -> Result<Response> {
		any.to_argv().join(" ").xmap(Response::ok_text).xok()
	}

	/// An action reads a param no route on its way declares, ie a link's
	/// `?utm_source`, through a lenient caller.
	#[beet_core::test(timeout_ms = 60_000)]
	async fn forwards_undeclared_params() {
		let dir = TempDir::new_ws().unwrap();
		let mut callers = Callers::new((
			DurableObjectStore::new("TABLES").with_dir(dir.path().clone()),
			children![(PartitionRouter, children![route::exchange(
				"echo", EchoParams
			)])],
		));
		callers
			.world
			.spawn((
				ChildOf(callers.router),
				route::new("echo", PartitionCall {
					path: Some("echo".into()),
					..default()
				}),
			))
			.flush();
		callers
			.post("/echo?utm_source=feed")
			.await
			.xpect_eq((StatusCode::OK, "--utm_source=feed".to_string()));
	}
}
