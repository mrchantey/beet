//! The servers a command waits on: a loaded package's own, and the
//! process's canonical one.

use beet::prelude::*;

/// The http server a loaded package declares, booted on an ephemeral port
/// so a headless browser fetches its real, asset-resolved pages, as
/// `export-pdf` and `diff --png` do.
pub(crate) struct PackageServer {
	world: AsyncWorld,
	/// The package's root.
	root: Entity,
	/// Where the server answers, `http://127.0.0.1:<port>`.
	pub url: String,
}

impl PackageServer {
	/// How long a booted server has to bind.
	const BIND_DEADLINE: Duration = Duration::from_secs(5);

	/// Boot the server of the package loaded at `root`, the [`HttpServer`] at
	/// or above the router serving its pages, called directly with
	/// `--server=http --port=0` rather than through the entry, whose answer
	/// would end the process, and answered once its listener binds.
	///
	/// ## Errors
	/// Errors where the package has no router or no http server above it,
	/// or the server does not bind.
	pub async fn boot(world: &AsyncWorld, root: Entity) -> Result<Self> {
		let server = world
			.with(move |world: &mut World| -> Result<Entity> {
				let router = world
					.run_system_cached_with::<_, Result<Entity>, _, _>(
						find_router,
						root,
					)??;
				world.with_state::<AncestorQuery<&HttpServer>, _>(|servers| {
					servers.get_entity(router)
				})
			})
			.await?;
		// the call parks on the server's `Running` keep-alive, so it runs
		// detached, ended by `stop`
		world
			.run_async_local(move |world| async move {
				match world
					.entity(server)
					.call::<Request, Response>(Request::from_cli_str(
						"--server=http --port=0",
					))
					.await
				{
					Err(err) if !ControlFlowError::is_interrupted(&err) => {
						Err(err)
					}
					_ => Ok(()),
				}
			})
			.await;
		let url = Self::bound_url(world, root).await?;
		Self {
			world: world.clone(),
			root,
			url,
		}
		.xok()
	}

	/// The url of the listener bound under `root`, polled until it binds.
	async fn bound_url(world: &AsyncWorld, root: Entity) -> Result<String> {
		let started = Instant::now();
		loop {
			let bound = world
				.with(move |world: &mut World| {
					world.run_system_cached_with(Self::listening, root)
				})
				.await?;
			match bound {
				Ok(url) => return Ok(url),
				Err(err) if started.elapsed() >= Self::BIND_DEADLINE => {
					return Err(err);
				}
				Err(_) => time_ext::sleep(Duration::from_millis(25)).await,
			}
		}
	}

	/// The url of the listener bound under `root`.
	fn listening(
		In(root): In<Entity>,
		children: Query<&Children>,
		listening: Query<&Listening>,
	) -> Result<String> {
		children
			.iter_descendants(root)
			.find_map(|entity| listening.get(entity).ok()?.local_url())
			.ok_or_else(|| {
				bevyhow!("the package's http server has not bound a port")
			})
	}

	/// Stop the server: removing a parked `Running` fires its teardown
	/// observer, which drops the listener.
	pub async fn stop(self) {
		let root = self.root;
		self.world
			.with(move |world: &mut World| {
				world
					.entity_mut(root)
					.remove_recursive::<Children, Running<Response>>();
			})
			.await;
	}
}

/// Wait for the process [`CanonicalPort`] to register, ie the freshly booted
/// canonical http server's bound port, for the browser-hosted `run-wasm`; a
/// loaded package's own server is [`PackageServer`].
pub(crate) async fn wait_for_port() -> Result<u16> {
	poll_ext::poll_result_with(
		CanonicalPort::get,
		Duration::from_secs(5),
		Duration::from_millis(25),
	)
	.await
}
