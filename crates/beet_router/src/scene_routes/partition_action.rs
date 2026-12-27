//! A route run inside its package's tables ([`PartitionAction`]): the
//! middleware sending its request there, and the handler a host runs it
//! with.
use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
#[cfg(feature = "scene")]
use beet_scene::prelude::*;

/// Middleware on each [`PartitionAction`] route, inserted as the marker
/// lands: a request arriving with no [`PartitionScope`] is sent through the
/// package's tables ([`TableStore::call`]) to where they host their
/// partition, which answers it by exchanging it back into the package's
/// routes with its scope ([`PartitionActionHandler`]), and one arriving with
/// a scope runs the action in place.
///
/// The request keeps its method, path, params, headers and body, so the
/// action reads every param its own route declares and its url space checks
/// them before anything is sent. A store that hosts nothing refuses with
/// `TableError::Unsupported`, naming the declaration that hosts one.
///
/// In place, beneath a linked package, the action is a grantee: its scope
/// reads and writes as `action:<its path>` through the collections the
/// package declares ([`PartitionScope::with_grants`]), so it reaches only
/// what they grant it. Beneath none, no collection is declared and it runs
/// as the process's own.
///
/// An action of [`PartitionAction::Callback`] is sent to the partition of each
/// account a vendor posted something for ([`ServeBackground`]).
///
/// An action of [`PartitionAction::Account`] is sent instead to the partition
/// of the account its caller proves it is, as [`ServeRecords`] is proved one,
/// and holds every verb on the records that account keeps with the package's
/// runtime, reaching nothing else.
#[action]
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component)]
#[component(on_add = MiddlewareList::<Request, Response>::on_add::<Self>)]
pub async fn PartitionActionMiddleware(
	cx: ActionContext<(Request, Next<Request, Response>)>,
) -> Result<Response> {
	let route = cx.caller.clone();
	let (request, next) = cx.take();
	PartitionActionMiddleware::run(route, request, next).await
}

/// Runs each [`PartitionAction`] a host in this process is sent, its
/// [`PartitionScope`] among the request's extensions: filled into every
/// [`PartitionHandlerCell`] as it lands, it exchanges the request into the
/// url space of the package holding a partition action at its path, and
/// answers a path no partition action holds `404`, so a host's wire never
/// reaches any other route.
pub struct PartitionActionHandler;

impl TypeInstaller for PartitionActionMiddleware {
	fn install(app: &mut App) {
		app.register_type::<Self>()
			.register_type::<PartitionAction>()
			.add_observer(Self::on_add_action)
			.add_observer(PartitionActionHandler::on_insert_cell);
		#[cfg(any(test, feature = "testing"))]
		partition_test::install(app);
		#[cfg(all(any(test, feature = "testing"), feature = "background"))]
		callback_test::install(app);
	}
}

impl PartitionActionMiddleware {
	/// Wrap each route marked an action in this middleware.
	fn on_add_action(ev: On<Add<PartitionAction>>, mut commands: Commands) {
		commands.entity(ev.event_target()).try_insert(Self);
	}

	/// Send `request` to where the tables of `route`'s package host their
	/// partition, else run it in place where it carries its scope.
	async fn run(
		route: AsyncEntity,
		request: Request,
		next: Next<Request, Response>,
	) -> Result<Response> {
		let action = route.get_cloned::<PartitionAction>().await?;
		if let Ok(scope) = PartitionScope::of(&request) {
			#[cfg(feature = "background")]
			let whole = scope.clone();
			let request = match action {
				// an account may have named any of its own to run there, whose
				// wakes come along as its records move
				PartitionAction::Package if scope.is_account() => bevybail!(
					"`{}` runs in its package's own partition, and was sent to \
					 an account's",
					request.path_string()
				),
				PartitionAction::Package => {
					Self::granted(&route, scope, request).await?
				}
				_ => match Self::in_account(&route, action, scope, request)
					.await?
				{
					Ok(request) => request,
					Err(answer) => return answer.xok(),
				},
			};
			#[cfg(feature = "background")]
			let background = BackgroundAccount::of(&request).ok();
			#[cfg(all(feature = "json", feature = "scene"))]
			let turn = request.extensions.get::<KeptTurn>().cloned();
			let answer = next.call(request).await;
			#[cfg(all(feature = "json", feature = "scene"))]
			if let (Some(turn), Ok(answer)) = (turn, &answer) {
				turn.answered(Self::length(answer.body())).await?;
			}
			#[cfg(feature = "background")]
			if let Some(background) = background {
				background.finish(&whole).await?;
			}
			return answer;
		}
		// the action's own entity refuses its tables, so resolve them above it
		let parent =
			route
				.get::<ChildOf, _>(ChildOf::parent)
				.await
				.map_err(|_| {
					bevyhow!(
						"`{}` runs inside its package's tables and sits beneath \
					 no package to find them in",
						request.path_string()
					)
				})?;
		let parent = route.world().entity(parent);
		match action {
			PartitionAction::Package => {
				PackageTableStore::resolve(&parent)
					.await?
					.call(request)
					.await
			}
			PartitionAction::Account => {
				Self::call_as_account(&parent, request)
					.await
					.xmap(Self::answer_account)
					.await
			}
			PartitionAction::Callback => {
				cfg_if! {
					if #[cfg(all(feature = "background", feature = "scene"))] {
						ServedBackground::deliver(&route, &parent, request)
							.await
					} else {
						bevybail!(
							"a vendor is answered for a user whose devices are \
							 off, which needs the `background` feature"
						)
					}
				}
			}
			PartitionAction::Runtime => {
				Err(HttpError::from_status(StatusCode::NOT_FOUND).into())
			}
		}
	}
}

#[cfg(all(feature = "json", feature = "scene"))]
impl PartitionActionMiddleware {
	/// The xrpc method at the path of `segments`, `xrpc/<nsid>`, which is what
	/// an account's proof of who it is names.
	fn method<'a>(segments: impl IntoIterator<Item = &'a str>) -> Option<Nsid> {
		let mut segments = segments.into_iter();
		let mount = segments.next()?;
		let method = segments.next()?;
		(mount == RecordsClient::PATH.trim_start_matches('/')
			&& segments.next().is_none())
		.then(|| Nsid::parse(method).ok())
		.flatten()
	}

	/// The xrpc method a route at `path` answers, `None` where it answers
	/// none.
	#[cfg(feature = "atproto")]
	pub(crate) fn method_of(path: &PathPattern) -> Option<Nsid> {
		path.is_static()
			.then(|| Self::method(path.iter().map(PathPatternSegment::as_str)))
			.flatten()
	}

	/// `answer` of an action called as an account, told as xrpc tells one.
	async fn answer_account(answer: Result<Response>) -> Result<Response> {
		HttpError::answer_xrpc(answer).await.xok()
	}

	/// Send `request` to the partition the account it proves has of the tables
	/// `parent`'s package keeps its users' records in, any proof left behind.
	async fn call_as_account(
		parent: &AsyncEntity,
		request: Request,
	) -> Result<Response> {
		SameOrigin::check(request.parts())?;
		let method = Self::method(request.path().iter().map(SmolStr::as_str))
			.ok_or_else(|| {
			bevyhow!(
				"`{}` runs as the account calling it, so its route is an \
					 xrpc method's, `xrpc/<nsid>`",
				request.path_string()
			)
		})?;
		let mut request = match ProveCaller::prove(parent, request).await? {
			Ok(request) => request,
			Err(refusal) => return refusal.xok(),
		};
		let did = match ProveCaller::account_of(&request, &method) {
			Ok(did) => did,
			Err(refusal) => return refusal.xok(),
		};
		request.headers_mut().remove::<header::Authorization>();
		if let Some(host) = AccountHost::of(parent).await?
			&& !host.line(&did).await?.is_some_and(|line| line.is_kept())
		{
			// it has no partition, nor is one made by its call
			return Err(HostRefusal::Unasked.into());
		}
		let package = PackageCollections::of(parent).await?.package;
		RuntimeTableStore::resolve(parent)
			.await?
			.partition(RuntimeTableStore::partition_id(&did, &package)?)?
			.call(request)
			.await
	}

	/// `request` of `action` as it runs in the account's partition `scope` is,
	/// over the records it keeps with the package unless the work is the
	/// runtime's own, or what to answer where it does not: one woken, or
	/// posted by a vendor, runs only for an account that let the package work
	/// while its devices are off.
	async fn in_account(
		route: &AsyncEntity,
		action: PartitionAction,
		scope: PartitionScope,
		request: Request,
	) -> Result<Result<Request, Response>> {
		// before anything is written of it: a copy for its account, a count of
		// its runs
		let turn = match Self::turn(route, action, &scope, &request).await? {
			Ok(turn) => turn,
			Err(answer) => return Ok(Err(answer)),
		};
		cfg_if! {
			if #[cfg(feature = "background")] {
				let mut request =
					match ServedBackground::admit(route, action, &scope, request)
						.await?
					{
						Ok(request) => request,
						Err(answer) => return Ok(Err(answer)),
					};
				let is_let = BackgroundAccount::of(&request).is_ok();
			} else {
				if action != PartitionAction::Account
					|| request.extensions.get::<Wake>().is_some()
				{
					return Err(BackgroundUnagreed.into());
				}
				let mut request = request;
				let is_let = false;
			}
		}
		if action == PartitionAction::Runtime {
			// not of the account's asking, so never counted as such
			if let Some(turn) = turn {
				request.extensions.insert(turn);
			}
			return Ok(Ok(request));
		}
		let scope = match is_let {
			true => scope,
			false => scope.without_wakes(),
		};
		if let Some(turn) = turn {
			// known whole, so that what is brought is what is counted
			let body = core::mem::take(&mut request.body)
				.into_bytes_within(RuntimePart::MAX_BODY)
				.await?;
			let turn = turn.count(body.len()).await?;
			request.body = body.into();
			if let Some(refusal) = turn.refusal() {
				// others took what was left of it meanwhile
				return Self::refused(&scope, action, &request, refusal)
					.await
					.map(Err);
			}
			request.extensions.insert(turn);
		}
		Self::account_records(route, scope, request).await.map(Ok)
	}

	/// The turn `request` of `action` has in the account's partition `scope`
	/// is, `None` where its host does as much as anybody asks ([`HostTerms`]),
	/// or what to answer where it has none.
	async fn turn(
		route: &AsyncEntity,
		action: PartitionAction,
		scope: &PartitionScope,
		request: &Request,
	) -> Result<Result<Option<KeptTurn>, Response>> {
		let Some(terms) = HostTerms::of(route).await? else {
			return Ok(Ok(None));
		};
		let is_woken = request.extensions.get::<Wake>().is_some();
		let work = match (action, is_woken) {
			(_, true) => KeptWork::Run,
			(PartitionAction::Callback, false) => KeptWork::Message,
			(_, false) => KeptWork::Call,
		};
		let turn = terms.turn(scope.direct(), work).await?;
		match turn.refusal() {
			// what the runtime does for its own part, ie the copy an account
			// leaves by, goes on until the account ends
			Some(HostRefusal::Suspended(_) | HostRefusal::Spent { .. })
				if action == PartitionAction::Runtime =>
			{
				Ok(Ok(Some(turn)))
			}
			Some(refusal) => Self::refused(scope, action, request, refusal)
				.await
				.map(Err),
			None => Ok(Ok(Some(turn))),
		}
	}

	/// What `request` of `action` is answered where the account's host does
	/// nothing new for it, for `refusal`.
	///
	/// ## Errors
	/// Errors with that where its own device asked.
	async fn refused(
		scope: &PartitionScope,
		action: PartitionAction,
		request: &Request,
		refusal: &HostRefusal,
	) -> Result<Response> {
		let is_unasked = matches!(refusal, HostRefusal::Unasked);
		match (action, request.extensions.get::<Wake>()) {
			(_, Some(wake)) => {
				// its time comes again, by when it may be let, but never for
				// one no longer kept
				if !is_unasked {
					let due = Timestamp::now() + Self::ASK_AGAIN;
					scope
						.store()
						.table::<Wake>()
						.put(Wake {
							due,
							..wake.clone()
						})
						.await?;
				}
				Response::ok().xok()
			}
			// its vendor is told apart, whose address every account shares
			#[cfg(feature = "background")]
			(PartitionAction::Callback, None) => {
				let mut refused = Response::status_text(
					refusal.status(),
					refusal.to_string(),
				);
				refused.parts.headers.set_raw(
					match is_unasked {
						true => BackgroundAccount::NOT_LET,
						false => BackgroundAccount::NOT_NOW,
					},
					"true",
				);
				refused.xok()
			}
			_ => Err(refusal.clone().into()),
		}
	}

	/// How long until a timer is tried again that came while its account's
	/// host does nothing new for it.
	const ASK_AGAIN: Duration = Duration::from_hours(1);

	/// The bytes of the answer `body`, none where it is a stream, whose length
	/// nobody knows before it ends.
	fn length(body: &Body) -> usize {
		match body {
			Body::Bytes(bytes) => bytes.len(),
			_ => 0,
		}
	}

	/// `request` carrying `scope` over the records its account keeps with the
	/// package linked above `route`.
	///
	/// ## Errors
	/// Errors where `scope` is no account's partition, ie the action was sent
	/// to the package's own.
	async fn account_records(
		route: &AsyncEntity,
		scope: PartitionScope,
		mut request: Request,
	) -> Result<Request> {
		let Some(id) = scope.id() else {
			bevybail!(
				"`{}` runs in the partition of the account calling it, and was \
				 sent to its package's own",
				request.path_string()
			);
		};
		RuntimeTableStore::account_of(id)?;
		let collections = route
			.with_state::<LinkedPackageQuery, _>(|entity, linked| {
				linked.get(entity).and_then(|linked| {
					linked.package().body().try_get::<Collections>()
				})
			})
			.await??
			.unwrap_or_default();
		let account_bytes = match request.extensions.get::<KeptTurn>() {
			Some(turn) => turn.records_bytes(),
			None => RuntimeTableStore::of(route).await?.account_bytes,
		};
		// one whose records went elsewhere is told so, not shown what it left
		RuntimeRecords::new(scope.direct().clone(), &collections)
			.assert_open()
			.await?;
		request
			.extensions
			.insert(scope.with_account_records(&collections, account_bytes));
		request.xok()
	}
}

#[cfg(not(all(feature = "json", feature = "scene")))]
impl PartitionActionMiddleware {
	/// The refusal of a build linking no package to find an account's records
	/// by, or proving no account.
	const NO_PACKAGE: &'static str = "an action run as the account calling it \
	                                  needs the `scene` feature, which links \
	                                  the package keeping its records, and \
	                                  `json`, which proves the account";

	async fn call_as_account(
		_parent: &AsyncEntity,
		_request: Request,
	) -> Result<Response> {
		bevybail!("{}", Self::NO_PACKAGE)
	}

	async fn answer_account(answer: Result<Response>) -> Result<Response> {
		answer
	}

	async fn in_account(
		_route: &AsyncEntity,
		_action: PartitionAction,
		_scope: PartitionScope,
		_request: Request,
	) -> Result<Result<Request, Response>> {
		bevybail!("{}", Self::NO_PACKAGE)
	}
}

impl PartitionActionMiddleware {
	/// `request` carrying `scope` checked as the action at its path against
	/// the collections of the package linked above `route`, as it came
	/// where none is.
	async fn granted(
		route: &AsyncEntity,
		scope: PartitionScope,
		request: Request,
	) -> Result<Request> {
		cfg_if! {
			if #[cfg(feature = "scene")] {
				let collections = route
					.with_state::<LinkedPackageQuery, _>(|entity, linked| {
						linked.get(entity).ok().map(|linked| {
							linked.package().body().try_get::<Collections>()
						})
					})
					.await?;
				let Some(collections) = collections else {
					return request.xok();
				};
				let caller =
					Caller::Action(FwdPath::new(request.path().join("/"))?);
				let mut request = request;
				request.extensions.insert(
					scope.with_grants(caller, collections?.unwrap_or_default()),
				);
				request.xok()
			} else {
				let _ = (route, scope);
				request.xok()
			}
		}
	}
}

impl PartitionActionHandler {
	/// Fill a landed cell with the handler running the actions of its
	/// declaration's package.
	fn on_insert_cell(
		ev: On<Insert<PartitionHandlerCell>>,
		cells: Query<&PartitionHandlerCell>,
		async_world: Option<Res<AsyncWorld>>,
		mut commands: Commands,
	) {
		let declaration = ev.event_target();
		let Ok(cell) = cells.get(declaration) else {
			return;
		};
		let result = match async_world {
			Some(async_world) => {
				cell.set(Self::handler(async_world.entity(declaration)))
			}
			None => Err(bevyhow!(
				"a table store hosting its partitions runs their actions \
				 through the async world: add the `AsyncPlugin`"
			)),
		};
		if let Err(err) = result {
			commands.handle_command_error::<PartitionActionHandler>(err);
		}
	}

	/// The handler exchanging each action's request into the url space
	/// holding a partition action at its path.
	fn handler(declaration: AsyncEntity) -> PartitionHandler {
		PartitionHandler::new(move |request: Request| {
			let declaration = declaration.clone();
			async move {
				declaration
					.run_async_local_then(async move |declaration| {
						let path = request.path().clone();
						let found = declaration
							.world()
							.with_state::<PartitionActionQuery, _>({
								let path = path.clone();
								move |query| query.router(&path)
							})
							.await;
						match found {
							Ok(router) => {
								declaration
									.world()
									.entity(router)
									.exchange(request)
									.await
							}
							Err(refusal) => refusal,
						}
						.xok()
					})
					.await
			}
		})
	}
}

/// Finds the url space holding the [`PartitionAction`] a host is sent.
#[derive(SystemParam)]
struct PartitionActionQuery<'w, 's> {
	trees: Query<'w, 's, (Entity, &'static RouteTree)>,
	actions: Query<'w, 's, (), With<PartitionAction>>,
}

impl PartitionActionQuery<'_, '_> {
	/// The router whose url space holds a partition action at `path`,
	/// refused `404` where none does, and where two url spaces do.
	fn router(&self, path: &[SmolStr]) -> Result<Entity, Response> {
		let held = self
			.trees
			.iter()
			.filter(|(_, tree)| {
				tree.find(path)
					.is_some_and(|node| self.actions.contains(node.entity))
			})
			.map(|(router, _)| router)
			.collect::<Vec<_>>();
		let path = path.join("/");
		match held.as_slice() {
			[router] => Ok(*router),
			[] => Err(Response::status_text(
				StatusCode::NOT_FOUND,
				format!(
					"no action run inside the package's tables is at \
					 `{path}`: declare its route, ie `<Route path=\"{path}\" \
					 {{AnalyticsRollupJob{{..}}}}/>`"
				),
			)),
			many => Err(Response::status_text(
				StatusCode::CONFLICT,
				format!(
					"{} url spaces hold an action run inside the package's \
					 tables at `{path}`: move all but one",
					many.len()
				),
			)),
		}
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
	const KEY_ENV: &str = "BEET_TEST_PARTITION_ACTION_KEY";

	/// The callers' world and router, each route an action run inside the
	/// tables their package designates.
	struct Callers {
		world: World,
		router: Entity,
		/// Whether the host's failures reach the caller redacted, as a
		/// release build answers a remote caller, the report logged there.
		redacted: bool,
	}

	impl Callers {
		/// A world whose package's tables are `tables`, and whose router
		/// holds the test actions.
		fn new(tables: impl Bundle) -> Self {
			Self::build(
				|_| tables,
				(Router, partition_test::partition_routes()),
			)
		}

		/// A world whose package's tables are what `tables` spawns into it,
		/// and whose router is `router`.
		fn build<B: Bundle>(
			tables: impl FnOnce(&mut World) -> B,
			router: impl Bundle,
		) -> Self {
			let mut world = (AsyncPlugin, RouterPlugin).into_world();
			let root = world.spawn(PackageStore::root(BlobStore::temp())).id();
			let tables = tables(&mut world);
			world.spawn((ChildOf(root), tables, PackageTableStore));
			let router = world.spawn((ChildOf(root), router)).flush();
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

		/// The native host: a `DurableObjectStore` under a temp dir.
		fn native(dir: &TempDir) -> Self {
			Self::new(
				DurableObjectStore::new("TABLES").with_dir(dir.path().clone()),
			)
		}

		/// A client of a `{ServeTables}` on a local http server, the mount
		/// over a native host beside the same actions, each request signed
		/// with the package's runtime key.
		#[cfg(feature = "json")]
		async fn http(dir: &TempDir) -> Self {
			let dir = dir.path().clone();
			let url = HttpServer::spawn_test_world(move |app, server| {
				app.add_plugins((ServerPlugin, RouterPlugin)).spawn((
					PackageStore::root(BlobStore::temp()),
					children![
						RuntimeKey::default().with_env(KEY_ENV),
						(server, children![(
							Router,
							DurableObjectStore::new("TABLES").with_dir(dir),
							PackageTableStore,
							children![
								route::new("tables", ServeTables),
								(Router, partition_test::partition_routes()),
							]
						)]),
					],
				));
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

		/// The answer to `request` sent straight through the package's
		/// tables, its status and text.
		async fn call(&mut self, request: Request) -> (StatusCode, String) {
			self.world
				.entity_mut(self.router)
				.run_async_then(async move |router| -> Result<_> {
					let response = PackageTableStore::resolve(&router)
						.await?
						.call(request)
						.await?;
					(response.status(), response.text().await?).xok()
				})
				.await
				.unwrap()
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
		// a path no action holds is refused naming the route to declare,
		// so a host's wire reaches no other route
		let (status, text) = callers.call(Request::post("/missing")).await;
		status.xpect_eq(StatusCode::NOT_FOUND);
		text.xpect_contains("declare its route");
		// an action reaching its own partition, or another's action, through
		// the store answers rather than waiting on itself
		for nested in ["/nested/own", "/nested/other"] {
			let failure = callers.post(nested).await;
			callers.xpect_failure(failure, "runs inside its package's tables");
		}
		// an action's writes are one transaction: its own reads and scans
		// see them, and a failure lands none of them
		callers
			.post("/writes?fail")
			.await
			.0
			.is_success()
			.xpect_false();
		callers
			.post("/count")
			.await
			.xpect_eq((StatusCode::OK, "4".to_string()));
		callers
			.post("/writes")
			.await
			.xpect_eq((StatusCode::OK, "1 false 1".to_string()));
		callers
			.post("/count")
			.await
			.xpect_eq((StatusCode::OK, "1".to_string()));
	}

	/// Natively, the declaration's own host runs its actions.
	#[beet_core::test(timeout_ms = 60_000)]
	async fn runs_in_a_native_host() {
		let dir = TempDir::new_ws().unwrap();
		cases(Callers::native(&dir)).await;
	}

	/// Through a signed `{ServeTables}`, which forwards each action to its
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
	/// fixture's declaration lands as the host of its package's actions,
	/// each answered with the scope the object hands it, while its table
	/// store refuses naming the scope; another binding has no handler.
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
			// the object commits what the action answered with
			if response.status().is_success() {
				scope.commit().await.unwrap();
			}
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
		call("TABLES", "/interleave")
			.await
			.0
			.xpect_eq(StatusCode::NOT_FOUND);
		call("TABLES", "/nested/own")
			.await
			.1
			.xpect_contains("runs inside its package's tables");
		let (status, text) = call("OTHER", "/count").await;
		status.xpect_eq(StatusCode::NOT_IMPLEMENTED);
		text.xpect_contains("`DurableObjectStore` `OTHER`");
		// the declaration's own table store never reaches an object
		world
			.with_state::<Query<&TableStore, With<DurableObjectStore>>, _>(
				|stores| stores.single().unwrap().clone(),
			)
			.table::<partition_test::PartitionTestRow>()
			.get("count")
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("`PartitionScope`");
	}

	/// A store that hosts nothing refuses every action naming the
	/// declaration that hosts one.
	#[beet_core::test]
	async fn refuses_unhosted() {
		let (status, text) =
			Callers::new(TableStore::new(InMemoryTableStore::new()))
				.post("/count")
				.await;
		status.is_success().xpect_false();
		text.xpect_contains("does not support partition actions")
			.xpect_contains("`<DurableObjectStore/>`");
	}

	/// Two url spaces holding an action at one path are refused, naming
	/// how many.
	#[beet_core::test]
	async fn refuses_an_action_two_url_spaces_hold() {
		let dir = TempDir::new_ws().unwrap();
		let mut callers = Callers::native(&dir);
		callers
			.world
			.spawn((
				ChildOf(callers.router),
				route::new("again", ()),
				children![(Router, partition_test::partition_routes())],
			))
			.flush();
		let (status, text) = callers.call(Request::post("/count")).await;
		status.xpect_eq(StatusCode::CONFLICT);
		text.xpect_contains("2 url spaces");
	}

	/// The analytics rollup as an action of a native host: its tables the
	/// host's own partition, its archive a bucket of its own, and the same
	/// events recorded in a plain store for a run outside any host to
	/// compare against.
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
			let mut callers = Callers::build(
				|_| DurableObjectStore::new("TABLES").with_dir(dir),
				Router,
			);
			let world = &mut callers.world;
			let archive = world.spawn(InMemoryBlobStore::new()).flush();
			world
				.spawn((
					ChildOf(callers.router),
					route::new("analytics/rollup", AnalyticsRollupJob {
						archive: Some(archive),
					}),
				))
				.flush();
			let archive =
				world.entity(archive).get::<BlobStore>().unwrap().clone();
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

	/// The rollup runs in its host's partition, its aggregates identical to
	/// a run outside any host, its cold day archived, and a rerun finding
	/// nothing due.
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

	/// The rollup's own url space checks its params: a strict one, as a
	/// CLI calls it, refuses a param the job does not take before anything
	/// runs, and a lenient one, as a site calls it, sends it beside the
	/// params the job reads.
	#[cfg(feature = "json")]
	#[beet_core::test(timeout_ms = 60_000)]
	async fn checks_params_as_its_url_space_does() {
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
		text.xpect_contains("keep-dayz").xpect_contains("keep-days");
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

	/// Answers the params its request holds, inside its tables.
	#[action]
	#[derive(Default, Clone, Component, Reflect)]
	#[reflect(Component)]
	#[require(PartitionAction)]
	async fn EchoParams(any: AnyParams) -> Result<Response> {
		any.to_argv().join(" ").xmap(Response::ok_text).xok()
	}

	/// An action reads a param no route on its way declares, ie a link's
	/// `?utm_source`, through a lenient url space.
	#[beet_core::test(timeout_ms = 60_000)]
	async fn sends_undeclared_params() {
		let dir = TempDir::new_ws().unwrap();
		let mut callers = Callers::build(
			|_| DurableObjectStore::new("TABLES").with_dir(dir.path().clone()),
			(Router, children![route::exchange("echo", EchoParams)]),
		);
		callers
			.post("/echo?utm_source=feed")
			.await
			.xpect_eq((StatusCode::OK, "--utm_source=feed".to_string()));
	}

	/// Beneath a linked package a partition action is a grantee: the
	/// rollup's own declaration hoists the analytics collections onto its
	/// package, the rollup holds what they grant at `analytics/rollup`, a
	/// copy authored anywhere else is refused the events, and a visitor's
	/// write to them through the records route is refused too.
	#[cfg(all(feature = "json", feature = "compile", feature = "sqlite"))]
	#[beet_core::test(timeout_ms = 60_000)]
	async fn a_linked_package_grants_its_actions() {
		use beet_scene::prelude::*;
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let router = test_package::load_own_files(&mut world, &[(
			"main.bsx",
			r#"<Router>
	<InMemoryTableStore {PackageTableStore}/>
	<InMemoryBlobStore name="analytics-archive" bx:ref="archive"/>
	<ServeRecords/>
	<Route path="analytics/rollup" {AnalyticsRollupJob{archive: $entity:archive}}/>
	<Route path="rollup" {AnalyticsRollupJob{archive: $entity:archive}}/>
</Router>"#,
		)])
		.await;
		let collections = world.with_state::<LinkedPackageQuery, _>(|linked| {
			linked
				.get(router)
				.unwrap()
				.package()
				.body()
				.try_get::<Collections>()
				.unwrap()
				.unwrap()
		});
		for decl in
			[AnalyticsEvent::collection(), AnalyticsRollup::collection()]
		{
			let decl = decl.unwrap();
			collections.get(&decl.name).xpect_eq(Some(&decl));
		}

		let tables = InMemoryTableStore::new();
		AnalyticsStore::new(TableStore::new(tables.clone()))
			.record(
				AnalyticsEvent::new("/a", AnalyticsEventData::Scroll {
					max_percent: 10,
				})
				.with_timestamp(Timestamp::now() - Duration::from_secs(86_400)),
			)
			.await
			.unwrap();
		let mut send = async |request: Request| {
			let response = world.entity_mut(router).exchange(request).await;
			(response.status(), response.text().await.unwrap())
		};
		let scoped = |path: &str| {
			let mut request = Request::post(path);
			request
				.extensions
				.insert(PartitionScope::new(tables.clone(), None));
			request
		};
		let (status, text) = send(scoped("rollup")).await;
		status.is_success().xpect_false();
		text.xpect_contains("the action `rollup`");
		send(scoped("analytics/rollup"))
			.await
			.1
			.xpect_contains("1 days from 1 raw events");

		let mut forged = Request::post(
			format!("{}/{}", RecordsClient::PATH, RecordsClient::CHANGE_RECORD)
				.as_str(),
		)
		.with_param("collection", "org.beet.net.analyticsEvent")
		.with_param("rkey", "3lf2a7kq3xc2a")
		.with_body(
			MediaType::Json
				.serialize(&RecordChange::new(vec![RecordOp::Create {
					value: value!({ "path": "/forged" }),
				}]))
				.unwrap(),
		)
		.with_content_type(MediaType::Json);
		forged.extensions.insert(Caller::Account(
			Did::parse("did:web:beetlover.beet.org").unwrap(),
		));
		let (status, text) = send(forged).await;
		status.xpect_eq(StatusCode::FORBIDDEN);
		text.xpect_contains("create");
	}
}
