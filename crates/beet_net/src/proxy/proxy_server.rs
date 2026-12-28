//! [`ProxyServer`], a [`ForwardProxy`] on an entity.
use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use bevy::platform::sync::Arc;

static PROXY_SERVER: BackendSlot<ServerFn> =
	BackendSlot::new("forward proxy backend");

/// Registers [`ProxyServer`], its admission and its credential relation.
#[derive(Default)]
pub struct ProxyServerPlugin;

impl Plugin for ProxyServerPlugin {
	fn build(&self, app: &mut App) {
		app.install_types::<AsyncPlugin>()
			.register_type::<ProxyServer>()
			.register_type::<AdmitBy>()
			.register_type::<ProxyCredentialRef>()
			.register_type::<ProxyCredentialRefs>();
	}
}

/// A [`ForwardProxy`] served from its entity, booting through the same
/// fan-out as [`HttpServer`]: one facet on the entity's
/// [`RunningSet`](beet_action::prelude::RunningSet), started when `--server`
/// selects `"proxy"` and stopped when the entity's [`Running<Response>`] is
/// removed. A proxy dispatches nothing, so it needs no child.
///
/// It admits by its [`admit_by`](Self::admit_by): a credential, a secret read
/// once at start through the entity's [`ProxyCredentialRef`], or its listener,
/// which must then be a unix socket. A proxy without what its admission
/// needs fails to start rather than serving open. Each tunnel is put to its
/// [`decider`](Self::decider), else to the [`AllowedHosts`] declared on the
/// entity and beneath it ([`AllowedHostsQuery`]), and a proxy with neither
/// fails to start too. The backend is the entity's own
/// ([`ProxyServer::backend`]), else the one installed with
/// [`ProxyServer::set_backend`] (a bare target's, which listens on one
/// network stack and dials on another), else the `tcp` feature's, `async-io`
/// sockets on one host. The backend inserts [`Listening`] once bound.
#[derive(Clone, Component, Reflect)]
#[reflect(Component, Default)]
#[component(on_add = hook_ext::component_hook(ProxyServer::add_facet))]
pub struct ProxyServer {
	/// The port to listen on, `None` for one the OS assigns.
	pub port: Option<u16>,
	/// The IPv4 interface to listen on, loopback by default; a box serving
	/// one network names that network's address.
	pub host: [u8; 4],
	/// A unix socket's path to listen on in place of
	/// [`port`](Self::port) and [`host`](Self::host).
	pub unix_socket: Option<SmolStr>,
	/// How a client is admitted.
	pub admit_by: AdmitBy,
	/// Whether a bare `beet` (no `--server`) boots this proxy.
	pub default_boot: bool,
	/// The protection space the credential was hashed in.
	pub realm: SmolStr,
	/// Whether a target may be on a private network, which the proxy
	/// refuses by default.
	pub allow_private_targets: bool,
	/// The most tunnels open at once.
	pub max_tunnels: usize,
	/// Whether a tunnel may open, in place of the declared [`AllowedHosts`].
	/// Not markup-declarable, since it is code.
	#[reflect(ignore)]
	pub decider: Option<SharedDecider>,
	/// This proxy's own backend, outranking the process-global
	/// [`ProxyServer::set_backend`] install. Not markup-declarable, since it
	/// holds a closure.
	#[reflect(ignore)]
	pub backend: Option<ServerBackend>,
}

/// Hand-written because the backend is a closure: it prints as whether one is
/// declared.
impl core::fmt::Debug for ProxyServer {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.debug_struct("ProxyServer")
			.field("port", &self.port)
			.field("host", &self.host)
			.field("unix_socket", &self.unix_socket)
			.field("admit_by", &self.admit_by)
			.field("default_boot", &self.default_boot)
			.field("realm", &self.realm)
			.field("allow_private_targets", &self.allow_private_targets)
			.field("max_tunnels", &self.max_tunnels)
			.field("decider", &self.decider)
			.field("backend", &self.backend.is_some())
			.finish()
	}
}

impl Default for ProxyServer {
	/// [`DEFAULT_PROXY_PORT`] on loopback, with [`ForwardProxy`]'s defaults.
	fn default() -> Self {
		Self {
			port: Some(DEFAULT_PROXY_PORT),
			host: [127, 0, 0, 1],
			unix_socket: None,
			admit_by: AdmitBy::Credential,
			default_boot: true,
			realm: "proxy".into(),
			allow_private_targets: false,
			max_tunnels: 16,
			decider: None,
			backend: None,
		}
	}
}

/// How a [`ProxyServer`] admits a client, the declarable half of
/// [`ProxyAdmission`].
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Reflect)]
#[reflect(Default)]
pub enum AdmitBy {
	/// By the Digest credential its [`ProxyCredentialRef`] names.
	#[default]
	Credential,
	/// By arriving on its listener, which must be a
	/// [`unix_socket`](ProxyServer::unix_socket) only its client can open.
	Listener,
}

impl ProxyServer {
	/// Install the backend every [`ProxyServer`] without one of its own
	/// starts with, ie a bare target's.
	///
	/// ## Errors
	///
	/// Errors when one is already installed, or a first start installed the
	/// default.
	pub fn set_backend(server: ServerFn) -> Result {
		PROXY_SERVER.install(server)
	}

	/// The installed backend, else the one this build selects, installed now:
	/// `async-io` sockets with the `tcp` feature.
	///
	/// ## Errors
	///
	/// Errors when none is installed and no backend is compiled in.
	pub fn try_install_default_backend() -> Result<ServerFn> {
		PROXY_SERVER
			.get_or_install(|| {
				cfg_if! {
					if #[cfg(all(feature = "byte_stream", not(target_arch = "wasm32")))] {
						let serve: ServerFn = |entity, shutdown| {
							Box::pin(ProxyServer::start_async_io(entity, shutdown))
						};
						serve.xok()
					} else {
						bevybail!(
							"this build has no proxy backend (the tcp \
							 feature, natively): enable it, or install one with \
							 `ProxyServer::set_backend`"
						)
					}
				}
			})
			.copied()
	}

	/// Listen on `port`, loopback unless [`with_host`](Self::with_host) says.
	pub fn new(port: u16) -> Self {
		Self {
			port: Some(port),
			..default()
		}
	}

	/// Listen on `host`, an IPv4 interface.
	pub fn with_host(mut self, host: [u8; 4]) -> Self {
		self.host = host;
		self
	}

	/// Listen on the unix socket at `path` in place of a port.
	pub fn with_unix_socket(mut self, path: impl Into<SmolStr>) -> Self {
		self.unix_socket = Some(path.into());
		self
	}

	/// Admit each client by `admit_by`.
	pub fn with_admit_by(mut self, admit_by: AdmitBy) -> Self {
		self.admit_by = admit_by;
		self
	}

	/// Ask `decider` whether each tunnel may open, in place of the declared
	/// [`AllowedHosts`].
	pub fn with_decider(mut self, decider: impl TunnelDecider) -> Self {
		self.decider = Some(SharedDecider::new(decider));
		self
	}

	/// Serve through `backend` rather than the process-global install.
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

	/// The address to listen on: the [`unix_socket`](Self::unix_socket) if
	/// declared, else [`port`](Self::port) on [`host`](Self::host).
	pub fn listen_addr(&self) -> StreamAddr {
		match &self.unix_socket {
			Some(path) => StreamAddr::unix(path.clone()),
			None => (self.host, self.port.unwrap_or(0)).into(),
		}
	}

	/// The [`ForwardProxy`] `entity`'s [`ProxyServer`] declares, admitting as
	/// its [`admit_by`](Self::admit_by) says: what a backend serves.
	///
	/// ## Errors
	///
	/// Errors when the entity has no [`ProxyServer`], or it admits by a
	/// credential and has no [`ProxyCredentialRef`] or its secret is absent or
	/// not a [`DigestCredential`], or it admits by its listener and listens on
	/// a port, which any local process reaches, or it has no decider and no
	/// [`AllowedHosts`] is declared on it or beneath it.
	pub async fn forward_proxy(entity: &AsyncEntity) -> Result<ForwardProxy> {
		let server = entity.get::<ProxyServer, _>(Clone::clone).await?;
		let admission = match server.admit_by {
			AdmitBy::Credential => {
				Self::credential(entity).await?.xmap(ProxyAdmission::Digest)
			}
			AdmitBy::Listener if server.unix_socket.is_some() => {
				ProxyAdmission::Listener
			}
			AdmitBy::Listener => bevybail!(
				"proxy {} admits by its listener, which must be a unix \
				 socket only its client opens, not a port",
				entity.id()
			),
		};
		let decider = match server.decider {
			Some(decider) => decider,
			None => entity
				.with_state::<AllowedHostsQuery, _>(|entity, hosts| {
					hosts.reached_by(entity)
				})
				.await?
				.map(SharedDecider::new)
				.ok_or_else(|| {
					bevyhow!(
						"proxy {} declares no `AllowedHosts`: a proxy never \
						 serves without being told what it reaches",
						entity.id()
					)
				})?,
		};
		ForwardProxy::new(admission, decider)?
			.with_realm(server.realm)
			.with_allow_private_targets(server.allow_private_targets)
			.with_max_tunnels(server.max_tunnels)
			.xok()
	}

	/// The credential read through `entity`'s [`ProxyCredentialRef`].
	async fn credential(entity: &AsyncEntity) -> Result<DigestCredential> {
		let source = entity
			.get::<ProxyCredentialRef, _>(|credential| credential.source())
			.await
			.map_err(|_| {
				bevyhow!(
					"proxy {} has no `ProxyCredentialRef`: a proxy never \
					 serves without a credential",
					entity.id()
				)
			})?;
		let secret = StoredSecret::resolve(entity.world(), source)
			.await?
			.required(
				"store the proxy's digest credential, the hex of \
				 H(username:realm:password)",
			);
		let value = secret.get().await?.ok_or_else(|| {
			bevyhow!("no proxy credential in {}", secret.describe())
		})?;
		DigestCredential::parse(value.expose()).map_err(|err| {
			bevyhow!(
				"malformed proxy credential in {}: {err}",
				secret.describe()
			)
		})
	}

	/// This proxy's [`RunningSet`](beet_action::prelude::RunningSet) facet:
	/// serve when `--server` selects `"proxy"`, until the shutdown signal.
	fn add_facet(&self) -> impl FnOnce(&mut EntityCommands) + use<> {
		let default_boot = self.default_boot;
		let backend = self.backend.clone();
		move |entity: &mut EntityCommands| {
			RunningSet::<Request, Response>::add(
				entity,
				"proxy",
				move |request: &Request| {
					ServerFilter::selects(
						request.params(),
						"proxy",
						default_boot,
					)
				},
				move |entity, _request, shutdown| {
					let backend = backend.clone();
					Box::pin(async move {
						if !entity.is_alive().await {
							return Ok(());
						}
						match backend {
							Some(backend) => backend(entity, shutdown).await,
							None => {
								ProxyServer::try_install_default_backend()?(
									entity, shutdown,
								)
								.await
							}
						}
					})
				},
			);
		}
	}

	/// The native backend: listen with `async-io` on the declared port or unix
	/// socket and dial with the system resolver, until `shutdown` resolves.
	#[cfg(all(feature = "byte_stream", not(target_arch = "wasm32")))]
	async fn start_async_io(
		entity: AsyncEntity,
		shutdown: OnceValueRx<()>,
	) -> Result {
		let proxy = Self::forward_proxy(&entity).await?;
		let addr = entity
			.get::<ProxyServer, _>(ProxyServer::listen_addr)
			.await?;
		let listener = AsyncIoListener::bind(addr)?;
		let addr = listener.local_addr()?;
		entity.insert(Listening(addr.clone())).await?;
		info!("proxy listening on {addr}");
		futures_lite::future::or(
			proxy.serve(&listener, &AsyncIoDialer),
			async {
				shutdown.wait().await;
				Ok(())
			},
		)
		.await
	}
}

/// The secret a [`ProxyServer`] reads its [`DigestCredential`] from, the hex
/// of `H(username:realm:password)`: the source half of the
/// [`ProxyCredentialRefs`] relationship, on the proxy's entity, targeting a
/// declaration that lands a [`StoredSecret`], ie
/// `{ProxyCredentialRef($entity:proxy_credential)}` beside the secret's
/// declaration.
#[derive(Debug, Clone, PartialEq, Eq, Reflect, Component)]
#[reflect(Component, Relationship)]
#[relationship(relationship_target = ProxyCredentialRefs)]
pub struct ProxyCredentialRef(#[entities] pub Entity);

impl ProxyCredentialRef {
	/// The declaration this proxy reads its credential from.
	pub fn source(&self) -> Entity { self.0 }
}

/// Every proxy reading its credential from a declaration: the target half of
/// the [`ProxyCredentialRef`] relationship.
#[derive(Debug, Default, Reflect, Component)]
#[reflect(Component)]
#[relationship_target(relationship = ProxyCredentialRef)]
pub struct ProxyCredentialRefs(Vec<Entity>);

#[cfg(all(test, feature = "byte_stream", not(target_arch = "wasm32")))]
mod test {
	use super::super::forward_proxy::test::echo;
	use super::super::forward_proxy::test::loopback;
	use super::*;
	use futures_lite::future;

	/// An app holding a proxy allowing `port`, its credential in a memory
	/// store when `credential` is given.
	fn proxy_app(
		port: u16,
		credential: Option<&DigestCredential>,
	) -> (App, Entity) {
		let mut app = App::new();
		app.add_plugins((MinimalPlugins, ProxyServerPlugin));
		let mut proxy = app.world_mut().spawn(ProxyServer {
			port: Some(0),
			decider: Some(SharedDecider::new(loopback(port))),
			// the test's target is on loopback
			allow_private_targets: true,
			..default()
		});
		if let Some(credential) = credential {
			let secret = SecretRef::new("proxy-credential");
			let store = MemorySecretStore::default()
				.with_value(&secret, &credential.to_hex().into());
			let source = proxy.world_scope(|world| {
				world
					.spawn(StoredSecret::new(SecretStore::new(store), secret))
					.id()
			});
			proxy.insert(ProxyCredentialRef(source));
		}
		let entity = proxy.id();
		(app, entity)
	}

	/// The proxy without its decider, so what is declared decides.
	fn undecided(app: &mut App, entity: Entity) -> EntityWorldMut<'_> {
		let mut proxy = app.world_mut().entity_mut(entity);
		proxy.get_mut::<ProxyServer>().unwrap().decider = None;
		proxy
	}

	/// Start the proxy's facet, recording how its call ends.
	fn boot(
		app: &mut App,
		entity: Entity,
	) -> Store<Option<Result<(), String>>> {
		let outcome = Store::default();
		app.world_mut().entity_mut(entity).run_async_local(
			move |host| async move {
				let result =
					host.call::<Request, Response>(Request::get("/")).await;
				outcome.set(Some(
					result.map(|_| ()).map_err(|err| err.to_string()),
				));
				Ok(())
			},
		);
		outcome
	}

	#[beet_core::test]
	async fn serves_from_its_entity() {
		let target = AsyncIoListener::bind_loopback().unwrap();
		let port = target.local_addr().unwrap().socket_addr().unwrap().port();
		let credential = DigestCredential::new("kiosk", "proxy", "hunter2");
		let (mut app, entity) = proxy_app(port, Some(&credential));
		boot(&mut app, entity);
		app_ext::update_until(&mut app, |world| {
			world.entity(entity).contains::<Listening>()
		})
		.await
		.xpect_true();
		let addr = app
			.world()
			.entity(entity)
			.get::<Listening>()
			.unwrap()
			.socket_addr()
			.unwrap();
		let echoed = Store::<Option<Vec<u8>>>::default();
		let client = async {
			let dialer = ProxyDialer::new(
				AsyncIoDialer,
				ConnectTarget::parse(&addr.to_string()).unwrap(),
				"kiosk",
				"hunter2".into(),
			);
			let mut stream = dialer.dial("127.0.0.1", port).await.unwrap();
			stream.write_all(b"hello").await.unwrap();
			stream.shutdown_write().await.unwrap();
			echoed.set(Some(stream.read_to_end().await.unwrap()));
		};
		future::or(
			future::zip(
				client,
				app_ext::update_until_timeout(
					&mut app,
					|_| echoed.get().is_some(),
					Duration::from_secs(10),
				),
			),
			async {
				echo(&target).await;
				unreachable!("serving never ends")
			},
		)
		.await;
		echoed.get().xpect_eq(Some(b"hello".to_vec()));
	}

	/// The hosts declared beneath the proxy decide each tunnel, so a target
	/// they do not name is refused.
	#[beet_core::test]
	async fn refuses_a_host_its_entity_does_not_declare() {
		let target = AsyncIoListener::bind_loopback().unwrap();
		let port = target.local_addr().unwrap().socket_addr().unwrap().port();
		let credential = DigestCredential::new("kiosk", "proxy", "hunter2");
		let (mut app, entity) = proxy_app(port, Some(&credential));
		undecided(&mut app, entity).with_child(AllowedHosts::new([
			AllowedHost::new(&format!("example.org:{port}")),
		]));
		boot(&mut app, entity);
		app_ext::update_until(&mut app, |world| {
			world.entity(entity).contains::<Listening>()
		})
		.await
		.xpect_true();
		let addr = app
			.world()
			.entity(entity)
			.get::<Listening>()
			.unwrap()
			.socket_addr()
			.unwrap();
		let refused = Store::<Option<bool>>::default();
		let client = async {
			let dialer = ProxyDialer::new(
				AsyncIoDialer,
				ConnectTarget::parse(&addr.to_string()).unwrap(),
				"kiosk",
				"hunter2".into(),
			);
			refused.set(Some(dialer.dial("127.0.0.1", port).await.is_err()));
		};
		future::zip(
			client,
			app_ext::update_until_timeout(
				&mut app,
				|_| refused.get().is_some(),
				Duration::from_secs(10),
			),
		)
		.await;
		refused.get().xpect_eq(Some(true));
	}

	#[beet_core::test]
	async fn never_serves_without_a_credential() {
		let (mut app, entity) = proxy_app(443, None);
		let outcome = boot(&mut app, entity);
		app_ext::update_until(&mut app, |_| outcome.get().is_some())
			.await
			.xpect_true();
		outcome
			.get()
			.unwrap()
			.unwrap_err()
			.xpect_contains("never serves without a credential");
	}

	/// A proxy told neither a decider nor any host refuses to start, never
	/// reaching every host.
	#[beet_core::test]
	async fn never_serves_undeclared_hosts() {
		let credential = DigestCredential::new("kiosk", "proxy", "hunter2");
		let (mut app, entity) = proxy_app(443, Some(&credential));
		undecided(&mut app, entity);
		let outcome = boot(&mut app, entity);
		app_ext::update_until(&mut app, |_| outcome.get().is_some())
			.await
			.xpect_true();
		outcome
			.get()
			.unwrap()
			.unwrap_err()
			.xpect_contains("declares no `AllowedHosts`");
	}

	/// A proxy admitting by its listener refuses to start on a port, which
	/// any local process reaches.
	#[beet_core::test]
	async fn listener_admission_needs_a_unix_socket() {
		let (mut app, entity) = proxy_app(443, None);
		app.world_mut()
			.entity_mut(entity)
			.get_mut::<ProxyServer>()
			.unwrap()
			.admit_by = AdmitBy::Listener;
		let outcome = boot(&mut app, entity);
		app_ext::update_until(&mut app, |_| outcome.get().is_some())
			.await
			.xpect_true();
		outcome
			.get()
			.unwrap()
			.unwrap_err()
			.xpect_contains("must be a unix socket");
	}
}
