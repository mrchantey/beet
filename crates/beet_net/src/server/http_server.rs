//! HTTP server component for handling incoming requests.
use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use bevy::platform::sync::Arc;
use core::net::SocketAddr;

static HTTP_SERVER: BackendSlot<ServerFn> =
	BackendSlot::new("HTTP server backend");

/// The address a server backend bound, a TCP port or a unix socket,
/// inserted on the server entity the instant its listener opens and gone with
/// the entity. The bound address as data: a `port: 0` config resolves here to
/// the OS-assigned port, so a harness reads the url off the entity rather than
/// being told it.
#[derive(Debug, Clone, Deref, Component, Reflect)]
#[reflect(Component)]
pub struct Listening(pub StreamAddr);

impl Listening {
	/// Record a bound listener on its server entity: insert this component and,
	/// when the server is canonical and on a port, claim the process
	/// [`CanonicalPort`] (the real port even for `port: 0`), a homepage on this
	/// machine ([`RuntimeConfig::homepage`]) then at that port: what a call is
	/// signed for is the host it names. An entity with no [`HttpServer`] (eg a
	/// bare test router) still claims it, matching the `canonical` default of
	/// `true`.
	pub async fn register(entity: &AsyncEntity, addr: StreamAddr) -> Result {
		if let Some(port) = addr.socket_addr().map(|addr| addr.port())
			&& entity
				.get::<HttpServer, bool>(|server| server.canonical)
				.await
				.unwrap_or(true)
		{
			CanonicalPort::set(port);
			entity
				.world()
				.with(move |world: &mut World| {
					Self::follow_homepage(world, port)
				})
				.await;
		}
		entity.insert(Self(addr)).await
	}

	/// Move the runtime's homepage to `port` where it is on this machine.
	fn follow_homepage(world: &mut World, port: u16) {
		if let Some(mut config) = world.get_resource_mut::<RuntimeConfig>()
			&& let Some(homepage) = &config.homepage
			&& homepage.is_loopback()
			&& homepage.port_or_default() != Some(port)
			&& let Some(host) = homepage.host()
		{
			let moved =
				homepage.clone().with_authority(format!("{host}:{port}"));
			config.homepage = Some(moved);
		}
	}

	/// The url this machine reaches it by: the address it is bound to, or
	/// `http://127.0.0.1:{port}` for a `0.0.0.0` bind, which answers there too.
	/// A `Tls` listener serves plaintext to a loopback address alone, so one
	/// bound to another only redirects from this to its `https` url.
	/// `None` for a unix socket, which no url reaches.
	pub fn local_url(&self) -> Option<String> {
		self.0
			.socket_addr()
			.map(|addr| match addr.ip().is_unspecified() {
				true => format!("http://127.0.0.1:{}", addr.port()),
				false => format!("http://{addr}"),
			})
	}
}

/// HTTP server that listens for incoming requests, dispatching each through its
/// host's `Request -> Response` action via `entity.exchange`.
///
/// A long-running server, adding one facet to its entity's
/// [`RunningSet`](beet_action::prelude::RunningSet) with its dispatch host as a
/// child. Calling that entity starts this facet when `--server` selects
/// `"http"`, running its own backend, else the process's
/// ([`HttpServer::try_install_default_backend`]), and reading `--port` /
/// `--host` from the start request. It never resolves the parked call, so the entity's
/// [`Running<Response>`] keep-alive claim persists the process; when that
/// `Running` is removed (a reload or shutdown) the facet's shutdown signal fires
/// and the listener closes. A markup-spawned `<HttpServer port=0><Router>..
/// </Router></HttpServer>` boots exactly the same way.
///
/// The backend is the entity's own ([`HttpServer::backend`]), else the one
/// installed via [`HttpServer::set_backend`] (eg no_std embedded), else the one
/// this build's features select:
/// - `lambda`: AWS Lambda runtime, inside a Lambda task
/// - `hyper`: full-featured Hyper HTTP server
/// - `server`: lightweight mini HTTP server using `async-io` TCP
///
/// # Example
///
/// ```ignore
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// let mut world = World::new();
/// world.spawn((
///     HttpServer::default(),
///     CallOnReady::on_spawn(),
///     children![exchange_ext::handler(|req| req.mirror())],
/// ));
/// ```
#[derive(Clone, Component, Reflect)]
#[reflect(Component, Default)]
#[component(on_add = hook_ext::component_hook(HttpServer::add_facet))]
#[require(ExchangeStats, ServerLimits)]
pub struct HttpServer {
	/// The port the server listens on. `None` means the OS will assign
	/// an available port (equivalent to binding to port `0`).
	/// This is ignored by lambda_server.
	pub port: Option<u16>,
	/// The host address to bind to. Defaults to `[127, 0, 0, 1]` (localhost).
	/// Use `[0, 0, 0, 0]` to listen on all interfaces (required for deployed servers).
	pub host: [u8; 4],
	/// A unix socket's path to listen on in place of [`port`](Self::port) and
	/// [`host`](Self::host), so only who can open its file connects, and each
	/// request knows the socket it arrived on ([`ListenerAddr`]). Ignored by
	/// lambda_server.
	pub unix_socket: Option<SmolStr>,
	/// Whether this is *the* canonical server: on bind it registers its real
	/// local port as the process [`CanonicalPort`], so an authority-less
	/// [`Request::send`] (and `beet_ui`'s terminal image fetch) loops back to it.
	/// Defaults to `true`; clear it on a secondary listener that should not claim
	/// the loopback port.
	pub canonical: bool,
	/// Whether a bare `beet` (no `--server`) boots this server. `true` by default,
	/// so an entry declaring a single [`HttpServer`] needs no flag; clear it on a
	/// server that should boot only when `--server=http` names it explicitly.
	pub default_boot: bool,
	/// This server's own backend, outranking the process-global
	/// [`HttpServer::set_backend`] install. `None` (the default) falls back to it.
	///
	/// Not markup-declarable (it holds a closure), so it is set by whoever spawns
	/// the entity: a second server in one process, or a test standing a listener
	/// in without racing the first-install-wins global.
	#[reflect(ignore)]
	pub backend: Option<ServerBackend>,
}

impl Default for HttpServer {
	/// Reads the process [`BootstrapConfig`] (`--port` / `BEET_PORT` and
	/// `--host` / `BEET_HOST`), falling back to [`DEFAULT_HTTP_PORT`] on
	/// localhost. Both sources are empty where there is no process environment
	/// or argv, so no feature gate is needed.
	fn default() -> Self {
		let config = BootstrapConfig::get();
		Self {
			port: Some(resolve_server_port(None)),
			host: config.host_octets().unwrap_or([127, 0, 0, 1]),
			unix_socket: None,
			canonical: true,
			default_boot: true,
			backend: None,
		}
	}
}

impl HttpServer {
	/// Install the backend every [`HttpServer`] without one of its own
	/// invokes on start, whatever server features are enabled, ie a no_std
	/// adapter's.
	///
	/// ## Errors
	///
	/// Errors when one is already installed, or a first start installed the
	/// default.
	pub fn set_backend(server: ServerFn) -> Result {
		HTTP_SERVER.install(server)
	}

	/// The installed backend, else the one this build selects, installed
	/// now: `lambda` inside a Lambda task, else `hyper`, else the mini
	/// server (`server`).
	///
	/// ## Errors
	///
	/// Errors when none is installed and no server feature is enabled.
	pub fn try_install_default_backend() -> Result<ServerFn> {
		HTTP_SERVER
			.get_or_install(|| {
				// the lambda backend serves only inside an actual Lambda task
				// (its runtime sets AWS_LAMBDA_FUNCTION_NAME); anywhere else a
				// lambda-featured binary (eg an --all-features install) falls
				// through to the standard backends below
				#[cfg(all(feature = "lambda", not(target_arch = "wasm32")))]
				if env_ext::var("AWS_LAMBDA_FUNCTION_NAME").is_ok() {
					let serve: ServerFn = |entity, shutdown| {
						Box::pin(HttpServer::start_lambda(entity, shutdown))
					};
					return serve.xok();
				}
				cfg_if! {
					if #[cfg(all(feature = "hyper", not(target_arch = "wasm32")))] {
						let serve: ServerFn = |entity, shutdown| {
							Box::pin(HttpServer::start_hyper(entity, shutdown))
						};
						serve.xok()
					} else if #[cfg(all(feature = "server", not(target_arch = "wasm32")))] {
						let serve: ServerFn = |entity, shutdown| {
							Box::pin(HttpServer::start_mini(entity, shutdown))
						};
						serve.xok()
					} else {
						bevybail!(
							"this build enables no server feature (server, \
							 hyper, lambda): enable one, or install one with \
							 `HttpServer::set_backend`"
						)
					}
				}
			})
			.copied()
	}

	/// Creates a new server configured to listen on the specified port.
	pub fn new(port: u16) -> Self {
		Self {
			port: Some(port),
			..Default::default()
		}
	}
	/// Creates a new server configured to listen on all interfaces
	/// (i.e., host address `[0, 0, 0, 0]`) on the specified port.
	pub fn new_all_interfaces(port: u16) -> Self {
		Self {
			port: Some(port),
			host: [0, 0, 0, 0],
			..default()
		}
	}
	/// Serve through `backend` rather than the process-global install, so this
	/// one server owns how it listens.
	pub fn with_backend<Func>(mut self, backend: Func) -> Self
	where
		Func: 'static
			+ Send
			+ Sync
			+ Fn(
				AsyncEntity,
				OnceValueRx<()>,
			) -> LocalBoxedFuture<'static, Result>,
	{
		self.backend = Some(Arc::new(backend));
		self
	}
	/// Sets the host address to bind to.
	pub fn with_host(mut self, host: [u8; 4]) -> Self {
		self.host = host;
		self
	}

	/// Listen on the unix socket at `path` in place of a port.
	pub fn with_unix_socket(mut self, path: impl Into<SmolStr>) -> Self {
		self.unix_socket = Some(path.into());
		self
	}

	/// The loopback url of the *declared* port, `http://127.0.0.1:{port}`. A
	/// `port: 0` config has no url until it binds: read the entity's
	/// [`Listening`] for the OS-assigned one.
	pub fn local_url(&self) -> String {
		let port = self.port.unwrap_or(0);
		format!("http://127.0.0.1:{}", port)
	}

	/// The socket address to bind, from the component fields (`0` = OS-assigned,
	/// localhost the default host). The facet applies any `--port` / `--host`
	/// from the start request onto these fields before the backend reads them, so
	/// a `--port=8080` overrides a declared `port`.
	pub fn socket_addr(&self) -> SocketAddr {
		(self.host, self.port.unwrap_or(0)).into()
	}

	/// The address to listen on: the [`unix_socket`](Self::unix_socket) if
	/// declared, else [`socket_addr`](Self::socket_addr).
	pub fn listen_addr(&self) -> StreamAddr {
		match &self.unix_socket {
			Some(path) => StreamAddr::unix(path.clone()),
			None => self.socket_addr().into(),
		}
	}

	/// This server's [`RunningSet`](beet_action::prelude::RunningSet) facet: bind
	/// when `--server` selects `"http"`, hold the listener open until the shutdown
	/// signal, then drop it.
	fn add_facet(&self) -> impl FnOnce(&mut EntityCommands) + use<> {
		// selection and backend are read once here, when the server is declared,
		// so the facet decides without a world access.
		let default_boot = self.default_boot;
		let backend = self.backend.clone();
		move |entity: &mut EntityCommands| {
			PageServers::declare(entity, "http");
			RunningSet::<Request, Response>::add(
				entity,
				"http",
				move |request: &Request| {
					BootParams::selects(request, "http", default_boot)
				},
				move |entity, request, shutdown| {
					// the bind knobs are the request's; the future owns them, so
					// nothing borrows the input past this call.
					let params = ServerParams::from_request(request);
					let backend = backend.clone();
					Box::pin(serve_http(entity, backend, params, shutdown))
				},
			);
		}
	}
}

/// Overlay the start request's bind knobs onto the declared config, then invoke
/// this server's backend, handing it the `shutdown` receiver so it stops
/// accepting and releases its listener when the host's [`Running<Response>`] is
/// removed.
///
/// Skips a host already despawned (eg a serialization spawn). Errors propagate to
/// the driver, so a listener that never opens (a port already bound) fails the
/// parked call rather than raising into the world's error handler.
async fn serve_http(
	entity: AsyncEntity,
	backend: Option<ServerBackend>,
	params: Result<ServerParams>,
	shutdown: OnceValueRx<()>,
) -> Result {
	if !entity.is_alive().await {
		return Ok(());
	}
	let params = params?;
	let host = params.host_octets()?;
	// TLS rides `std`, which a bare-metal server has none of
	#[cfg(feature = "std")]
	Tls::overlay(&entity, &params).await?;
	entity
		.get_mut::<HttpServer, _>(move |mut server| {
			if let Some(port) = params.port {
				server.port = Some(port);
			}
			if let Some(host) = host {
				server.host = host;
			}
		})
		.await?;
	// the entity's own backend outranks the process-global install, so a second
	// server (or a test) serves its own way without racing that install.
	match backend {
		Some(backend) => backend(entity, shutdown).await,
		None => {
			HttpServer::try_install_default_backend()?(entity, shutdown).await
		}
	}
}

/// std-only constructors and the on-hardware integration test suite.
#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
mod std_impl {
	use super::*;
	use std::future::Future;

	impl HttpServer {
		/// Logs where `server` listens, and where it listens for the whole
		/// network, the address another device opens.
		pub(crate) fn log_listening(
			server: &str,
			scheme: &str,
			addr: &StreamAddr,
		) {
			match addr.network_addr() {
				Some(network) => info!(
					"{server} listening on {scheme}://{addr}, open to every \
					 device on this network at {scheme}://{network}"
				),
				None => info!("{server} listening on {scheme}://{addr}"),
			}
		}

		/// An OS-assigned free port (bind, read, drop), for a server that must
		/// be told its port up front: a markup entry under test whose
		/// `<HttpServer port=..>` rebinds on a live-reload rebuild, where a
		/// `port=0` would move the origin out from under the browser. Racy in
		/// principle (another process may take it before the bind), fine for a
		/// runner that owns the machine's test run; prefer [`Self::bind_loopback`]'s
		/// pre-bound listener where the caller can hand one over, and a plain
		/// `port: 0` read back through [`Listening`] where the port never
		/// rebinds.
		pub fn free_port() -> Result<u16> {
			std::net::TcpListener::bind("127.0.0.1:0")?
				.local_addr()?
				.port()
				.xok()
		}

		/// Serve `handler` from a mini server on a thread of its own, answering
		/// its url once it accepts connections: a test's stand-in for a
		/// remote service, ie a metadata endpoint, an AWS api, an OAuth
		/// provider. The server runs until the process exits.
		pub async fn spawn_test(handler: Action<Request, Response>) -> String {
			Self::spawn_test_world(|app, server| {
				app.add_plugins(ServerPlugin)
					.spawn((server, children![handler]));
			})
			.await
		}

		/// [`spawn_test`](Self::spawn_test) with the world built by `build`,
		/// handed the server and its listener to spawn wherever the test
		/// needs it, ie beneath a package root with a router beneath it.
		///
		/// Its thread outlives the test, so the world is given the runner that
		/// rests, [`WakeRunnerPlugin::minimal`], where bevy's own takes a core
		/// from every test after it.
		pub async fn spawn_test_world(
			build: impl 'static + Send + FnOnce(&mut App, (Self, OnSpawn)),
		) -> String {
			let (server, on_spawn) = Self::bind_loopback(Self::start_mini_on);
			let url = server.local_url();
			let port = server.port.unwrap_or_default();
			std::thread::spawn(move || {
				let mut app = App::new();
				app.add_plugins(WakeRunnerPlugin::minimal());
				build(&mut app, (server, on_spawn));
				app.run();
			});
			// listening once a connect is accepted
			for _ in 0..200 {
				if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
					break;
				}
				time_ext::sleep_millis(10).await;
			}
			url
		}

		/// A server bound to an OS-assigned port on `127.0.0.1`, reachable
		/// from this machine alone: a local helper (a browser harness, an
		/// OAuth redirect receiver) or a test.
		///
		/// The port is bound here and the listener handed straight to
		/// `run_server`, so there is no race for it. The returned
		/// [`OnSpawn`] runs the listener; include it in the spawn bundle. The
		/// server runs until its entity despawns.
		pub fn bind_loopback<Func, Fut>(
			run_server: Func,
		) -> (HttpServer, OnSpawn)
		where
			Func: 'static
				+ Send
				+ Sync
				+ FnOnce(AsyncEntity, AsyncIoListener, OnceValueRx<()>) -> Fut,
			Fut: 'static + Send + Sync + Future<Output = Result>,
		{
			Self::bind_loopback_at(0, run_server)
				.expect("failed to bind an OS-assigned loopback port")
		}

		/// [`Self::bind_loopback`] at a fixed `port`, `0` letting the OS
		/// assign one: a redirect receiver for a provider that only accepts
		/// the exact uri registered with it. Errors when the port is taken.
		pub fn bind_loopback_at<Func, Fut>(
			port: u16,
			run_server: Func,
		) -> Result<(HttpServer, OnSpawn)>
		where
			Func: 'static
				+ Send
				+ Sync
				+ FnOnce(AsyncEntity, AsyncIoListener, OnceValueRx<()>) -> Fut,
			Fut: 'static + Send + Sync + Future<Output = Result>,
		{
			let listener = std::net::TcpListener::bind(("127.0.0.1", port))
				.map_err(|err| bevyhow!("binding 127.0.0.1:{port}: {err}"))?;
			let port = listener.local_addr()?.port();
			let listener =
				AsyncIoListener::from(async_io::Async::new(listener)?);
			// the shutdown sender is dropped, so the receiver never resolves
			// and the server runs until its entity despawns
			let (_signal, shutdown) = OnceValue::<()>::oneshot();
			(
				Self {
					port: Some(port),
					..default()
				},
				OnSpawn::new_async(move |entity| {
					run_server(entity, listener, shutdown)
				}),
			)
				.xok()
		}
	}
}

// Facet-machinery tests over a per-entity stub backend (no real listener),
// driving to a bounded log rather than settling a parked server. The
// real-listener cases (eg `shutdown_ends_accept_loop`) bind real TCP and stay
// native; everything else runs on wasm too, where the stub pins the facet
// machinery itself.
#[cfg(test)]
pub(crate) mod tests {
	use super::*;

	/// A server whose backend records its observable ends in `log`: `"start"`
	/// in place of binding a port, `"stop"` once its shutdown signal resolves,
	/// and `"drop"` when the facet future itself is dropped, which is how a
	/// despawn ends it (cancelling the run before the signal is ever awaited).
	///
	/// Per-entity rather than the process-global install, so concurrently-driven
	/// cases never observe each other's servers.
	pub(crate) fn stub_server(
		port: u16,
		log: Store<Vec<&'static str>>,
	) -> HttpServer {
		HttpServer::new(port).with_backend(move |_entity, shutdown| {
			let log = log.clone();
			Box::pin(async move {
				let _dropped = DropLog(log.clone());
				log.push("start");
				shutdown.wait().await;
				log.push("stop");
				Ok(())
			})
		})
	}

	/// Logs `"drop"` when the facet future holding it is dropped.
	struct DropLog(Store<Vec<&'static str>>);

	impl Drop for DropLog {
		fn drop(&mut self) { self.0.push("drop"); }
	}

	fn app() -> App {
		let mut app = App::new();
		app.add_plugins((MinimalPlugins, ServerPlugin));
		app
	}

	/// Spawn a stub server and call it, returning the entity and its log.
	fn boot(
		app: &mut App,
		port: u16,
		request: Request,
	) -> (Entity, Store<Vec<&'static str>>) {
		let log = Store::<Vec<&'static str>>::default();
		let entity = app.world_mut().spawn(stub_server(port, log)).id();
		call_and_park(app, entity, request);
		(entity, log)
	}

	/// Drive until `log` holds `len` entries, failing fast rather than hanging.
	async fn until_logged(
		app: &mut App,
		log: Store<Vec<&'static str>>,
		len: usize,
	) -> bool {
		app_ext::update_until(app, |_| log.len() >= len).await
	}

	/// Drive a bounded number of frames and assert the stub never started.
	async fn never_started(app: &mut App, log: Store<Vec<&'static str>>) {
		for _ in 0..16 {
			app.update();
			AsyncRunner::tick(app.world()).await;
		}
		log.get().xpect_eq(Vec::<&'static str>::new());
	}

	/// Call `entity`'s `RunningSet` action and let the result go: a started server
	/// parks the call forever, and a start every facet declined fails it, so
	/// neither outcome is the assertion.
	pub(crate) fn call_and_park(
		app: &mut App,
		entity: Entity,
		request: Request,
	) {
		app.world_mut().entity_mut(entity).run_async_local(
			move |server| async move {
				server.call::<Request, Response>(request).await.ok();
				Ok(())
			},
		);
	}

	/// A bare start (no `--server`) selects the http facet: its backend runs and
	/// the host parks on its unresolved `Running<Response>`.
	#[beet_core::test]
	async fn boots_on_boot() {
		let mut app = app();
		let (entity, log) = boot(&mut app, 8080, Request::get("/"));
		until_logged(&mut app, log, 1).await.xpect_true();
		// a long-running server parks: the boot call's Running is unresolved.
		app.world()
			.entity(entity)
			.contains::<Running<Response>>()
			.xpect_true();
	}

	/// Removing the host's `Running<Response>` fires the facet's shutdown signal,
	/// which it tears down on before returning.
	#[beet_core::test]
	async fn teardown_on_running_removed() {
		let mut app = app();
		let (entity, log) = boot(&mut app, 0, Request::get("/"));
		until_logged(&mut app, log, 1).await.xpect_true();
		app.world_mut()
			.entity_mut(entity)
			.remove::<Running<Response>>();
		until_logged(&mut app, log, 3).await.xpect_true();
		log.get().xpect_eq(vec!["start", "stop", "drop"]);
	}

	/// A despawn is a teardown of a different kind: the run's task is entity
	/// scoped, so the facet future is dropped outright, its listener released by
	/// its destructors rather than by code after the signal.
	#[beet_core::test]
	async fn teardown_on_despawn() {
		let mut app = app();
		let (entity, log) = boot(&mut app, 0, Request::get("/"));
		until_logged(&mut app, log, 1).await.xpect_true();
		app.world_mut().entity_mut(entity).despawn();
		until_logged(&mut app, log, 2).await.xpect_true();
		log.get().xpect_eq(vec!["start", "drop"]);
	}

	/// A serve loop that never opens (a port already bound) fails the run it was
	/// started for, so the load call resolves with the error and the process exits
	/// rather than parking on a server that is not there.
	#[beet_core::test]
	async fn serve_failure_fails_the_call() {
		let caught = Store::<Option<String>>::default();
		let mut app = app();
		let entity = app
			.world_mut()
			.spawn(HttpServer::new(0).with_backend(|_entity, _shutdown| {
				Box::pin(async move {
					bevybail!(
						"Failed to bind stub server: Address already in use"
					)
				})
			}))
			.id();
		app.world_mut().entity_mut(entity).run_async_local(
			move |server| async move {
				if let Err(err) =
					server.call::<Request, Response>(Request::get("/")).await
				{
					caught.set(Some(err.to_string()));
				}
				Ok(())
			},
		);
		app_ext::update_until(&mut app, |_| caught.get().is_some())
			.await
			.xpect_true();
		caught
			.get()
			.unwrap()
			.xpect_contains("Address already in use");
	}

	/// Closing the shutdown channel ends the accept loop and drops the listener,
	/// freeing the port: the same race `start_http_server` runs around the backend.
	/// Proves the teardown closes a real listener, so the port reopens.
	#[cfg(all(feature = "server", not(target_arch = "wasm32")))]
	#[beet_core::test]
	async fn shutdown_ends_accept_loop() {
		// a real bound listener; the OS accepts into the backlog so a connect
		// succeeds while the loop runs.
		let listener = async_io::Async::<std::net::TcpListener>::bind(
			core::net::SocketAddr::from(([127, 0, 0, 1], 0)),
		)
		.unwrap();
		let port = listener.get_ref().local_addr().unwrap().port();
		let (signal, shutdown) = OnceValue::<()>::oneshot();
		// mirror `start_http_server`: the accept loop owns the listener, raced
		// against the shutdown receiver.
		let served =
			beet_core::exports::futures_lite::future::or::<Result<()>, _, _>(
				async move {
					loop {
						listener.accept().await.ok();
					}
					#[allow(unreachable_code)]
					Result::Ok(())
				},
				async move {
					shutdown.wait().await;
					Result::Ok(())
				},
			);
		// open while listening
		std::net::TcpStream::connect(("127.0.0.1", port)).xpect_ok();
		// signal the shutdown: the race resolves, dropping the loser (the loop) and
		// with it the listener.
		signal.signal(());
		served.await.unwrap();
		// the listener is gone, so the port binds afresh.
		std::net::TcpListener::bind(("127.0.0.1", port)).xpect_ok();
	}

	/// `--port` in the start request overrides the declared component port before
	/// the backend reads the bind address.
	#[beet_core::test]
	async fn resolves_port_from_params() {
		let mut app = app();
		let (entity, log) =
			boot(&mut app, 8080, Request::from_cli_str("--port=9090"));
		// the backend running means the facet already applied the `--port`.
		until_logged(&mut app, log, 1).await.xpect_true();
		app.world()
			.entity(entity)
			.get::<HttpServer>()
			.unwrap()
			.port
			.xpect_eq(Some(9090));
	}

	/// A start whose `--server` does not select `"http"` leaves the server
	/// untouched. The lone declining facet starts nothing, so the call itself
	/// fails (see `unselected_boot_exits`); the assertion here is only that the
	/// backend never ran.
	#[beet_core::test]
	async fn skips_on_filter_miss() {
		let mut app = app();
		let (_entity, log) =
			boot(&mut app, 0, Request::from_cli_str("--server=cli"));
		never_started(&mut app, log).await;
	}

	/// A server with `default_boot: false` stays dormant on a bare start (no
	/// `--server`), where the default `default_boot: true` (see `boots_on_boot`)
	/// would start it. As in `skips_on_filter_miss` the call itself fails, having
	/// started nothing.
	#[beet_core::test]
	async fn default_boot_false_skips_bare_boot() {
		let mut app = app();
		let log = Store::<Vec<&'static str>>::default();
		let entity = app
			.world_mut()
			.spawn(HttpServer {
				default_boot: false,
				..stub_server(0, log)
			})
			.id();
		call_and_park(&mut app, entity, Request::get("/"));
		// a bare start selects `default_boot` servers only; this one opts out.
		never_started(&mut app, log).await;
	}
}

// needs `bind_loopback` + `async_io` (server, native) and the ureq client.
#[cfg(test)]
#[cfg(all(feature = "ureq", feature = "server", not(target_arch = "wasm32")))]
pub(crate) mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use std::future::Future;

	/// A server is reached where it is bound, by loopback where that is
	/// everywhere.
	#[beet_core::test]
	fn is_reached_where_it_is_bound() {
		for (bound, url) in [
			([0, 0, 0, 0], "http://127.0.0.1:8337"),
			([127, 0, 0, 1], "http://127.0.0.1:8337"),
			([10, 77, 0, 1], "http://10.77.0.1:8337"),
		] {
			Listening((bound, 8337).into())
				.local_url()
				.unwrap()
				.xpect_eq(url);
		}
	}

	/// A homepage on this machine is wherever its server listens, and one
	/// elsewhere is its own.
	#[beet_core::test]
	fn a_loopback_homepage_is_where_it_listens() {
		let mut world = World::new();
		for (homepage, port, moved) in [
			("http://127.0.0.1:8080/", 9000, "http://127.0.0.1:9000/"),
			("http://localhost/", 9000, "http://localhost:9000/"),
			("https://garden.example/", 9000, "https://garden.example/"),
		] {
			world.insert_resource(RuntimeConfig {
				homepage: Some(Url::parse(homepage).unwrap()),
				..default()
			});
			Listening::follow_homepage(&mut world, port);
			let config = world.resource::<RuntimeConfig>();
			config.homepage.clone().unwrap().to_string().xpect_eq(moved);
		}
	}

	/// A server on a unix socket answers there, each request naming the
	/// socket it arrived on: shared by every backend listening through
	/// [`AsyncIoListener`].
	#[cfg(unix)]
	pub async fn test_unix_socket<Func, Fut>(run_server: Func)
	where
		Func: 'static
			+ Send
			+ Sync
			+ FnOnce(AsyncEntity, AsyncIoListener, OnceValueRx<()>) -> Fut,
		Fut: 'static + Send + Sync + Future<Output = Result>,
	{
		let dir = TempDir::new().unwrap();
		let socket = StreamAddr::unix(
			dir.as_ref().join("server.sock").to_string_lossy(),
		);
		let listener = AsyncIoListener::bind(socket.clone()).unwrap();
		let path = socket.unix_path().unwrap().to_string();
		std::thread::spawn(move || {
			// the sender is dropped, so the server runs until the process ends
			let (_signal, shutdown) = OnceValue::<()>::oneshot();
			App::new()
				.add_plugins((WakeRunnerPlugin::minimal(), ServerPlugin))
				.spawn((
					HttpServer::default().with_unix_socket(path),
					OnSpawn::new_async(move |entity| {
						run_server(entity, listener, shutdown)
					}),
					children![exchange_ext::handler(|cx| {
						let request = cx.take();
						Response::ok().with_body(
							ListenerAddr::of(&request)
								.map(ToString::to_string)
								.unwrap_or_default(),
						)
					})],
				))
				.run();
		});
		// the listener is bound, so a connect waits in its backlog
		let mut stream = AsyncIoStream::connect(socket.clone()).await.unwrap();
		stream
			.write_all(
				b"GET / HTTP/1.1\r\nhost: localhost\r\nconnection: close\r\n\r\n",
			)
			.await
			.unwrap();
		String::from_utf8(stream.read_to_end().await.unwrap())
			.unwrap()
			.xpect_contains("200 OK")
			.xpect_contains(&socket.to_string());
	}

	/// Shared test suite runner for HTTP server implementations.
	///
	/// Spawns a server with a mirror exchange handler, sends requests,
	/// and verifies responses round-trip correctly.
	pub async fn test_server<Func, Fut>(run_server: Func)
	where
		Func: 'static
			+ Send
			+ Sync
			+ FnOnce(AsyncEntity, AsyncIoListener, OnceValueRx<()>) -> Fut,
		Fut: 'static + Send + Sync + Future<Output = Result>,
	{
		let server = HttpServer::bind_loopback(run_server);
		let url = server.0.local_url();
		let _handle = std::thread::spawn(|| {
			let mut app = App::new();
			app.add_plugins((WakeRunnerPlugin::minimal(), ServerPlugin));
			// the server owns the boot, its dispatch host is the child
			app.world_mut()
				.spawn((server, children![exchange_ext::handler(
					move |req| Response::ok().with_body(req.take().body)
				)]));
			app.run();
		});
		time_ext::sleep_millis(100).await;

		// basic request-response roundtrip
		for _ in 0..3 {
			Request::post(&url)
				.send()
				.await
				.unwrap()
				.into_result()
				.await
				.xpect_ok();
		}

		// roundtrip with a text body
		let response = Request::post(&url)
			.with_body("hello")
			.send()
			.await
			.unwrap()
			.into_result()
			.await
			.unwrap();
		let body_text = response.text().await.unwrap();
		body_text.xpect_eq("hello");
	}

	/// Shared test suite of the bodies too large to hold: what a route may
	/// buffer is bounded and what it streams is not, and an answer says how
	/// long it is, so a client can tell a whole one.
	pub async fn test_large_bodies<Func, Fut>(run_server: Func)
	where
		Func: 'static
			+ Send
			+ Sync
			+ FnOnce(AsyncEntity, AsyncIoListener, OnceValueRx<()>) -> Fut,
		Fut: 'static + Send + Sync + Future<Output = Result>,
	{
		/// Over what either server buffers before its route is called.
		const LEN: usize = 3 * 1024 * 1024;
		const MAX: usize = 64 * 1024;
		/// A streamed file of [`LEN`] bytes, `sent` of them sent.
		fn file(range: Option<header::ByteRange>, sent: usize) -> Response {
			Response::ok().with_range_of(range, LEN as u64, |part| {
				let bytes =
					vec![b'a'; sent.min((part.end - part.start) as usize)]
						.xmap(bytes::Bytes::from);
				let chunks = (0..bytes.len())
					.step_by(MAX)
					.map(|start| {
						bytes.slice(start..(start + MAX).min(bytes.len())).xok()
					})
					.collect::<Vec<_>>();
				Body::stream(beet_core::exports::futures_lite::stream::iter(
					chunks,
				))
			})
		}
		async fn answer(mut request: Request) -> Result<Response> {
			match request.path_string().as_str() {
				// passed through, a chunk at a time
				"/count" => {
					let mut len = 0;
					while let Some(chunk) = request.body.next().await? {
						len += chunk.len();
					}
					Response::ok().with_body(len.to_string())
				}
				// held whole
				"/hold" => {
					let body = request.body.into_bytes().await?;
					Response::ok().with_body(body.len().to_string())
				}
				"/short" => file(None, MAX),
				_ => file(
					request.headers.get::<header::Range>().transpose()?,
					LEN,
				),
			}
			.xok()
		}

		let (server, on_spawn) = HttpServer::bind_loopback(run_server);
		let url = server.local_url();
		let addr = server.socket_addr();
		std::thread::spawn(move || {
			App::new()
				.add_plugins((WakeRunnerPlugin::minimal(), ServerPlugin))
				.spawn((
					server,
					on_spawn,
					ServerLimits {
						max_body_bytes: MAX,
						..default()
					},
					children![exchange_ext::handler_async(async |request| {
						answer(request).await.unwrap_or_else(Response::from)
					})],
				))
				.run();
		});
		let url_of = |path: &str| Url::coerce(&url).push(path);
		// what the server writes back to `request`, up to its closing
		let raw = async |request: String| {
			use futures_lite::AsyncReadExt;
			use futures_lite::AsyncWriteExt;
			let mut client =
				async_io::Async::<std::net::TcpStream>::connect(addr)
					.await
					.unwrap();
			client.write_all(request.as_bytes()).await.unwrap();
			let mut reply = Vec::new();
			let mut buffer = vec![0; MAX];
			while let Ok(len) = client.read(&mut buffer).await
				&& len > 0
			{
				reply.extend_from_slice(&buffer[..len]);
			}
			String::from_utf8(reply).unwrap()
		};
		let head = "host: localhost\r\nconnection: close\r\n";

		// 1. a route streaming its body takes one far over the limit
		Request::put(url_of("count"))
			.with_body(vec![0u8; LEN])
			.send()
			.await
			.unwrap()
			.unwrap_str()
			.await
			.xpect_eq(LEN.to_string());
		// 2. one holding it is refused, by the length declared before any of
		// it is sent, else by what arrives
		raw(format!(
			"PUT /hold HTTP/1.1\r\n{head}content-length: {LEN}\r\n\r\n"
		))
		.await
		.xpect_starts_with("HTTP/1.1 413");
		raw(format!(
			"PUT /hold HTTP/1.1\r\n{head}transfer-encoding: chunked\r\n\r\n\
			 {:x}\r\n{}\r\n0\r\n\r\n",
			MAX + 1,
			"a".repeat(MAX + 1)
		))
		.await
		.xpect_starts_with("HTTP/1.1 413");
		// and not where it fits
		Request::put(url_of("hold"))
			.with_body(vec![0u8; MAX])
			.send()
			.await
			.unwrap()
			.unwrap_str()
			.await
			.xpect_eq(MAX.to_string());
		// 3. a streamed answer names its length, as does a HEAD, alone
		let length = format!("content-length: {LEN}\r\n");
		let reply = raw(format!("GET /file HTTP/1.1\r\n{head}\r\n")).await;
		let (reply_head, body) = reply.split_once("\r\n\r\n").unwrap();
		format!("{reply_head}\r\n")
			.to_lowercase()
			.xpect_contains(&length)
			.xnot()
			.xpect_contains("transfer-encoding");
		body.len().xpect_eq(LEN);
		let reply = raw(format!("HEAD /file HTTP/1.1\r\n{head}\r\n")).await;
		reply.to_lowercase().xpect_contains(&length);
		reply.xpect_ends_with("\r\n\r\n");
		// 4. a range is as long as it is
		let reply = raw(format!(
			"GET /file HTTP/1.1\r\n{head}range: bytes=5-9\r\n\r\n"
		))
		.await;
		reply.xref().xpect_starts_with("HTTP/1.1 206");
		reply
			.to_lowercase()
			.xpect_contains("content-length: 5\r\n")
			.xpect_contains(&format!("content-range: bytes 5-9/{LEN}\r\n"))
			.xpect_ends_with("\r\n\r\naaaaa");
		// 5. and one cut short is no answer
		match Request::get(url_of("short")).send().await {
			Ok(response) => response.bytes().await.map(|_| ()),
			Err(err) => Err(err),
		}
		.unwrap_err();
	}

	/// A real running mini server stops when its shutdown signal fires: it serves
	/// before, and after the signal the port is closed (a connect is refused). The
	/// end-to-end proof that the teardown shutdown tears down a live listener,
	/// joining the mechanism (`shutdown_ends_accept_loop`) and the wiring
	/// (`teardown_on_running_removed`).
	#[beet_core::test]
	async fn stops_real_server() {
		let listener = AsyncIoListener::bind_loopback().unwrap();
		let port = listener.local_addr().unwrap().socket_addr().unwrap().port();
		let url = format!("http://127.0.0.1:{port}");
		// keep the sender in the test so we can stop the server ourselves.
		let (signal, shutdown) = OnceValue::<()>::oneshot();
		let _handle = std::thread::spawn(move || {
			let mut app = App::new();
			app.add_plugins((WakeRunnerPlugin::minimal(), ServerPlugin));
			app.world_mut().spawn((
				HttpServer {
					port: Some(port),
					..default()
				},
				OnSpawn::new_async(move |entity| {
					HttpServer::start_mini_on(entity, listener, shutdown)
				}),
				// the server's dispatch host, a child
				children![exchange_ext::handler(
					|_| Response::ok().with_body("up")
				)],
			));
			app.run();
		});
		time_ext::sleep_millis(150).await;
		// serving before the stop
		Request::get(&url)
			.send()
			.await
			.unwrap()
			.into_result()
			.await
			.xpect_ok();
		// fire the shutdown: the mini server's race resolves and drops its listener.
		signal.signal(());
		time_ext::sleep_millis(150).await;
		// the port is closed, so a fresh connect is refused.
		Request::get(&url).send().await.xpect_err();
	}
}
