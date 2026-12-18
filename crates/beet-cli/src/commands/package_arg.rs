//! Resolving and loading the package a command names, shared by the
//! [`Check`] and [`ExportPdf`] commands.
//!
//! A package is named by its folder, holding an entry document
//! ([`entry_build::ENTRY_NAMES`], eg `main.bsx`), or by the entry file
//! itself, and compiled, its entry activated as the root. The entry declares
//! its own servers and routes; these helpers only resolve and load it.

use beet::prelude::*;

/// The package store selector every package-loading command shares (`check`,
/// `export-pdf`), naming the backend the package loads through.
///
/// A command loads a package into *this* process rather than launching one,
/// so it takes its own `--package-store` (documented in its `--help`) rather
/// than the launch's `--package`, which the launch consumes as its own
/// package store and never hands a route.
#[derive(Reflect)]
pub(crate) struct PackageParams {
	/// The store the package loads through, eg
	/// `--package-store=s3://my-bucket`, or a compiled package,
	/// `--package-store=at://<did>/<name>`. Defaults to the filesystem,
	/// rooted at the package's directory.
	package_store: Option<StoreUri>,
}

impl PackageParams {
	/// Load the package at `package_path` onto the caller's world through its
	/// [`BlobStore`], returning its root entity. Resolution is the binary's own
	/// [`entry_build::resolve_entry_path`] (`--package-store` picks the
	/// backend), and the load is the binary's own [`entry_build::load_entry`],
	/// which compiles the package and activates its entry from its records, so
	/// the same path serves `beet --entry=..` and these commands. A
	/// `--package-store=at://..` loads a package someone compiled.
	///
	/// The commands render the entry rather than serve it, so the build
	/// holds the root [`Inert`] and the entry's `CallOnReady`
	/// verb stays dormant.
	///
	/// The wait on the entry's load sets is bounded by
	/// [`ONE_SHOT_SETTLE_DEADLINE`]: a one-shot command produces a result and
	/// exits, so a dependency that never resolves must fail it rather than
	/// hang it.
	pub async fn load(
		&self,
		caller: &AsyncEntity,
		package_path: &str,
	) -> Result<Entity> {
		let resolved = match &self.package_store {
			Some(StoreUri::Atproto(_)) => {
				entry_build::resolve_entry(
					self.package_store.as_ref(),
					None,
					None,
				)
				.await?
			}
			store => {
				entry_build::resolve_entry_path(
					store.as_ref(),
					None,
					package_path,
				)
				.await?
			}
		};
		Self::load_resolved(&caller.world(), &resolved).await
	}

	/// Load `resolved` onto `world` inert, as [`load`](Self::load) does once
	/// it has resolved the package, returning its root.
	pub(crate) async fn load_resolved(
		world: &AsyncWorld,
		resolved: &ResolvedEntry,
	) -> Result<Entity> {
		let root =
			entry_build::load_entry(world, resolved, BlobCache::local(), Inert)
				.await?;
		// a document the entry uses loads its set as the tree builds; wait for
		// every one so the whole tree exists before the caller renders or
		// exports the package.
		TemplatePending::settle_before(world, ONE_SHOT_SETTLE_DEADLINE).await?;
		Ok(root)
	}
}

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

/// How long a one-shot command (`check`, `export-pdf`) waits on the
/// package's dependencies before failing.
///
/// Generous, since it covers every load set an entry fetches on a cold cache;
/// it exists to turn a genuinely stuck
/// dependency into a named error rather than a hung command, not to police build
/// speed.
const ONE_SHOT_SETTLE_DEADLINE: Duration = Duration::from_secs(60);

/// The package's name as a command's default output names it: its
/// directory's last segment, or its entry file's directory's, ie `site` for
/// `site/main.bsx`.
pub(crate) fn package_name(package_path: &str) -> Result<String> {
	let path = AbsPath::new(package_path)?;
	let dir = match path.extension() {
		Some(_) => path.parent().ok_or_else(|| {
			bevyhow!("package `{path}` has no parent directory")
		})?,
		None => path,
	};
	dir.file_name()
		.ok_or_else(|| bevyhow!("package `{dir}` has no name"))?
		.to_string()
		.xok()
}

/// The `*package` path argument, joined back into a path. Errors with usage
/// if empty.
pub(crate) fn package_arg(parts: &RequestParts) -> Result<String> {
	path_arg(parts, "package", "package-folder")
}

/// The `*name` path argument, joined back into a path. Errors with usage,
/// naming it `usage`, if empty.
pub(crate) fn path_arg(
	parts: &RequestParts,
	name: &str,
	usage: &str,
) -> Result<String> {
	let path = parts.captures().joined(name).unwrap_or_default();
	if path.is_empty() {
		return Err(HttpError::bad_request(format!(
			"usage: beet <command> <{usage}>"
		))
		.into());
	}
	path.xok()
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

/// A world able to load and render a package for the `check` and
/// package-load tests. It mirrors the running runtime's widget surface:
/// [`BsxDefaultsPlugin`] registers the beet_ui widget templates (`<Button>`/`<Form>`/…)
/// and the default `bx:` event vocabulary, so a markup entry using live widgets renders
/// here as it would under `BeetPlugins`. It is added *before* [`RouterPlugin`] so its
/// inner `ScenePlugin` registers once (the router's charcell stack reaches it through the
/// idempotent `install_types`). [`RouterPlugin`] registers the markup-declarable
/// server *types* (`TuiServer`, `SshTuiServer`) by feature, so an entry's server
/// spread resolves without the ssh runtime systems (which need an input backend);
/// the inert build keeps the declared servers dormant anyway.
#[cfg(test)]
pub(crate) fn render_world() -> World {
	// pictures drawn as `image/png`, as the binary's `BeetPlugins` draws them
	#[cfg(feature = "vector")]
	return (AsyncPlugin, BsxDefaultsPlugin, RouterPlugin, VectorPlugin)
		.into_world();
	#[cfg(not(feature = "vector"))]
	return (AsyncPlugin, BsxDefaultsPlugin, RouterPlugin).into_world();
}

/// A small clean site in a temp dir: a router over its `routes/`, wrapped
/// in a layout from its `templates/`, and a page linking another. Written
/// rather than borrowed from `examples/`, whose sites declare derived
/// files a fresh checkout has not generated, for the `check` tests.
#[cfg(test)]
pub(crate) fn clean_site() -> TempDir {
	let dir = TempDir::new().unwrap();
	for (path, content) in [
		(
			"main.bsx",
			r#"<Router {Layout(Document("templates/Layout.bsx"))}>
	<RuntimeConfig title="Clean Site"/>
	<RoutesFolder src="routes"/>
</Router>"#,
		),
		(
			"templates/Layout.bsx",
			"<html lang=\"en\"><RouteHead/><body><main><slot/></main></body></html>",
		),
		(
			"routes/index.md",
			"+++\ntitle = \"Home\"\n+++\n\n# Home\n\nRead [the about page](/about).",
		),
		("routes/about.md", "+++\ntitle = \"About\"\n+++\n\n# About"),
	] {
		fs_ext::write(dir.path().join(path), content).unwrap();
	}
	dir
}

#[cfg(test)]
mod test {
	use super::*;

	fn entry_path() -> AbsPath {
		AbsPath::new_workspace_rel("examples/beetmania").unwrap()
	}

	/// The shared [`entry_build::resolve_entry_path`] serves the commands' positional: a dir resolves
	/// to its highest-priority [`entry_build::ENTRY_NAMES`] entry through the store, an entry
	/// file names itself, and a dir with no entry document errors with guidance.
	#[beet::test]
	async fn resolves_dir_and_entry_file() {
		// a dir resolves to its highest-priority `entry_build::ENTRY_NAMES` entry (`main.bsx` here)
		let dir =
			entry_build::resolve_entry_path(None, None, entry_path().as_str())
				.await
				.unwrap();
		dir.entry().unwrap().as_str().xpect_eq("main.bsx");
		// passing the entry file itself roots the store at its parent
		let file = entry_build::resolve_entry_path(
			None,
			None,
			entry_path().join("main.bsx").as_str(),
		)
		.await
		.unwrap();
		file.entry().unwrap().as_str().xpect_eq("main.bsx");
		file.package_store.watch_dir().xpect_eq(Some(entry_path()));
		// a non-`main.bsx` entry name is still discovered (the search spans entry_build::ENTRY_NAMES)
		let temp = TempDir::new().unwrap();
		fs_ext::write(temp.path().join("main.json"), "{}").unwrap();
		entry_build::resolve_entry_path(None, None, temp.path().as_str())
			.await
			.unwrap()
			.entry()
			.unwrap()
			.as_str()
			.xpect_eq("main.json");
		// a dir with no entry document errors with guidance
		let empty = TempDir::new().unwrap();
		entry_build::resolve_entry_path(None, None, empty.path().as_str())
			.await
			.err()
			.unwrap()
			.to_string()
			.xpect_contains("no entry document");
	}

	/// The example entry built through its resolved store and settled,
	/// answering the root and the site's router.
	async fn build_example(world: &mut World) -> (Entity, Entity) {
		let resolved =
			entry_build::resolve_entry_path(None, None, entry_path().as_str())
				.await
				.unwrap();
		let root = world
			.run_async_local_then(async move |world| {
				entry_build::load_entry(
					&world,
					&resolved,
					BlobCache::new(BlobStore::temp()),
					Inert,
				)
				.await
			})
			.await
			.unwrap();
		// every instance the entry makes settles, so the site's router serves pages
		AsyncRunner::settle_async_tasks(world).await;
		let router = world
			.run_system_cached_with::<_, Result<Entity>, _, _>(
				find_router,
				root,
			)
			.unwrap()
			.unwrap();
		(root, router)
	}

	/// The entry declares its own servers and routes: loading its entry document
	/// through the resolved store yields, beside its package declaration, a
	/// command dispatcher whose `serve` route carries a markup-declared
	/// `<HttpServer>` over the site's router, plus the routes it names,
	/// `<Status/>` among them, its pages cacheable at the edge.
	///
	/// The one case building the example: a build compiles its folder and
	/// retires the blobs its own record no longer names, which a concurrent
	/// one's world may still be reading.
	#[beet::test]
	async fn the_example_entry_serves_its_pages() {
		let mut world = render_world();
		let (root, router) = build_example(&mut world).await;
		// a child of the root dispatches commands, and the markup `<HttpServer>`
		// owns the `serve` route's boot, with the site's router as its child
		world
			.entity(root)
			.get::<Children>()
			.unwrap()
			.iter()
			.any(|child| world.entity(child).contains::<CliServer>())
			.xpect_true();
		let serve = world.entity(router).get::<ChildOf>().unwrap().parent();
		world.entity(serve).contains::<HttpServer>().xpect_true();
		// and `<Status/>` serves in the site's own url space
		RouteTree::of(&world, root)
			.unwrap()
			.find(&["status"])
			.xpect_some();
		// the deployed example sits behind an edge that caches what the
		// origin's `Cache-Control` allows, and a sync purges it: a page carries
		// the edge-cacheable html policy, never the edge's own default, which a
		// purge-free sync once left serving the old pages for hours
		world
			.entity_mut(router)
			.exchange(
				Request::get("/")
					.with_header::<header::Accept>(vec![MediaType::Html]),
			)
			.await
			.headers
			.get::<header::CacheControl>()
			.unwrap()
			.unwrap()
			.xpect_contains("s-maxage=");
	}
}
