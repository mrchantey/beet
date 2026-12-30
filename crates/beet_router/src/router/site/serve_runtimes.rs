//! `<ServeRuntimes>`: the runtimes a package declares, served at `/runtime`.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_scene::prelude::*;

/// Serves the runtimes the package linked above it ships at `/runtime`,
/// each at its build's place in the package, `runtime/<name>/<platform>/`,
/// and the one its entry runs on from a dependency at the same path: a
/// page's loader boots `/runtime/beet-ui/browser/main.wasm` beside its glue
/// `main.js` ([`Wasm`]). `/runtime` itself answers the manifest, the
/// package's [`ExportRuntimes`], as json. A path under no runtime the
/// package serves is a `404`, so a build sitting in `runtime/` is served only
/// once declared.
///
/// A runtime's files are read from the package's records like any other
/// file ([`LinkedPackage::store`]), each hashed against the cid its record
/// names, so a build altered since the package compiled is refused rather
/// than served, and one not built when it compiled is a `404` naming the
/// verb that builds it. A [`ServiceWorker`]'s script is answered here too,
/// beside the runtime it boots (`/runtime/beet-sw/browser/worker.js`).
///
/// ## Builds
/// A file requested with `?build=<cid>`, as the loaders name a build, is that
/// build or a `404`, never the package's own under another's name: a page or a
/// service worker a browser kept from an earlier release boots the runtime it
/// was made for, read from the package's repo for as long as that holds the
/// release. Such an answer is cached for good, and a `404` by nobody, since a
/// rollback brings the build back; a request naming none is cached as `cache`
/// says.
///
/// ```bsx
/// <Package name="ui" version="0.1.0">
/// 	<Runtime name="beet-ui" platform="browser" features=["web_ui"]/>
/// </Package>
/// <Router>
/// 	<ServeRuntimes/>
/// </Router>
/// ```
#[template]
pub fn ServeRuntimes(
	/// Browser cache TTL for the served builds, as [`ServeBlobs`] takes it.
	cache: Option<Duration>,
) -> impl Bundle {
	(
		PathPartial::new(Runtime::FOLDER),
		ServeRuntimesHandler,
		OnSpawn::new(move |entity: &mut EntityWorldMut| {
			if let Some(browser_max_age) = cache {
				entity.insert(CacheHeaders {
					browser_max_age,
					..CacheHeaders::assets()
				});
			}
		}),
	)
}

/// The handler behind [`ServeRuntimes`]: the manifest at its root, a
/// [`ServiceWorker`]'s script, or a runtime's file read from the records of
/// the package shipping it.
#[action(exchange)]
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component)]
pub(crate) async fn ServeRuntimesHandler(
	/// The file beneath the folder, the manifest when absent.
	#[param(path, rest)]
	store_path: Option<FwdPath>,
	/// The cid of the file wanted, an earlier release's included, the
	/// package's own where absent.
	#[param]
	build: Option<SmolStr>,
	cx: ActionContext<RequestParts>,
) -> Result<Response> {
	let read = BlobRead::of(&cx.input);
	let path = store_path.unwrap_or_default();
	let (linked, workers, repo) = cx
		.caller
		.with_state::<(
			LinkedPackageQuery,
			Query<&ServiceWorker>,
			AncestorQuery<&PackageRepo>,
		), _>(|entity, (linked, workers, repos)| {
			(
				linked.get(entity),
				workers.iter().cloned().collect::<Vec<_>>(),
				repos.get(entity).ok().cloned(),
			)
		})
		.await?;
	let linked = linked?;
	if path.as_str().is_empty() {
		return manifest(
			&linked
				.package()
				.body()
				.try_get::<ExportRuntimes>()?
				.unwrap_or_default(),
		);
	}
	// the runtime the path is under, and the package shipping it
	let path = FwdPath::new(format!("{}/{path}", Runtime::FOLDER))?;
	let not_found = || -> BevyError {
		HttpError::new(
			StatusCode::NOT_FOUND,
			format!(
				"no runtime declared at `/{path}`: a `<Runtime name platform/>` \
				 under the entry's `<Package>` declares one"
			),
		)
		.into()
	};
	let mut segments = path.as_str().split('/').skip(1);
	let (Some(name), Some(platform)) = (segments.next(), segments.next())
	else {
		return Err(not_found());
	};
	let (Ok(name), Ok(platform)) =
		(RuntimeName::parse(name), platform.parse::<Platform>())
	else {
		return Err(not_found());
	};
	let Some((shipper, runtime)) = linked.runtime(&name, platform)? else {
		return Err(not_found());
	};
	if path.parent().as_ref() != Some(&runtime.folder()) {
		return Err(not_found());
	}
	let store = shipper.store();
	if let Some(worker) = workers.iter().find(|worker| {
		runtime.platform == Platform::Browser
			&& worker.runtime == runtime.name
			&& path == worker.script_path()
	}) {
		return worker
			.respond(shipper.package().files(), repo.as_ref())
			.await;
	}
	let held = shipper.package().files().blob(&path);
	let immutable = |response: Response| {
		response
			.with_header("cache-control", "public, max-age=31536000, immutable")
	};
	match (build, held) {
		(None, Some(_)) => serve_blob(&store, &path, read).await,
		(Some(build), Some(blob)) if blob.cid.as_str() == build => {
			serve_blob(&store, &path, read).await?.xmap(immutable).xok()
		}
		(Some(build), _) => {
			match earlier_build(&shipper, &path, &build, read).await? {
				Some(response) => immutable(response).xok(),
				None => HttpError::new(
					StatusCode::NOT_FOUND,
					format!(
						"no build `{build}` of `/{path}`: `{}` serves another, \
						 and its repo holds that one no longer",
						shipper.package().package().name
					),
				)
				.into_response()
				.xmap(CacheHeaders::never)
				.xok(),
			}
		}
		(None, None) => Err(HttpError::new(
			StatusCode::NOT_FOUND,
			format!(
				"`{}` was not built when `{}` compiled: `beet \
				 build-runtimes` builds it, then compile again",
				runtime.name,
				shipper.package().package().name
			),
		)
		.into()),
	}
}

/// The file at `path` as an earlier release of `shipper` shipped it, checked
/// against the cid `build`, `None` where its repo holds no release that did:
/// any other blob of the repo is no runtime, whatever asks for it as one.
async fn earlier_build(
	shipper: &LinkedPackage,
	path: &FwdPath,
	build: &str,
	read: BlobRead,
) -> Result<Option<Response>> {
	let Ok(cid) = Cid::parse(build) else {
		return Ok(None);
	};
	let loader = shipper.loader();
	let name = &shipper.package().package().name;
	if !loader.released_file(name, path, &cid).await? {
		return Ok(None);
	}
	loader
		.pds()
		.open_blob(&cid)
		.await?
		.map(|blob| {
			read.respond_blob(blob, MediaType::from_path(path.as_str()))
		})
		.xok()
}

/// Every runtime the package ships, as json: its manifest of what it runs
/// as, and where.
#[cfg(feature = "json")]
fn manifest(runtimes: &ExportRuntimes) -> Result<Response> {
	Response::with_json(&runtimes.0)
}

/// The manifest answers json, so a build without it refuses one.
#[cfg(not(feature = "json"))]
fn manifest(_runtimes: &ExportRuntimes) -> Result<Response> {
	bevybail!(
		"the runtimes' manifest answers json, which this build leaves out (the \
		 `json` feature)"
	)
}

#[cfg(all(test, feature = "compile"))]
pub(crate) mod test {
	use crate::launch::entry_build::resolve_entry;
	use crate::launch::entry_build::test_package;
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	/// The entry declaring `beet-ui` and `beet-sw` for the browser, its
	/// worker booting `beet-sw`.
	const MAIN: &str = r#"<Package name="ui" version="0.1.0">
		<Runtime name="beet-ui" platform="browser" features=["web_ui"]/>
		<Runtime name="beet-sw" platform="browser" features=["web_sw"]/>
	</Package>
	<Router>
		<ServeRuntimes/>
		<ServiceWorker runtime="beet-sw" package="/package" entry="main.bsx"/>
	</Router>"#;

	/// A router serving the runtimes of a package holding `files` beside its
	/// entry ([`MAIN`]), compiled and loaded as a launch loads it, and the
	/// store it was compiled from.
	pub(crate) async fn served_runtimes(
		files: &[(&str, &str)],
	) -> (World, Entity, BlobStore) {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let store =
			test_package::store(&[files, &[("main.bsx", MAIN)]].concat()).await;
		let root = test_package::load(&mut world, &store).await;
		let router = world
			.run_system_cached_with::<_, Result<Entity>, _, _>(
				find_router,
				root,
			)
			.unwrap()
			.unwrap();
		(world, router, store)
	}

	/// A declared runtime's files are served at their path, the manifest
	/// lists every runtime declared, and a build no runtime declares is not
	/// served.
	#[beet_core::test]
	async fn serves_only_declared_runtimes() {
		let (mut world, router, _) = served_runtimes(&[
			("runtime/beet-ui/browser/main.wasm", "ui bytes"),
			("runtime/beet-min/browser/main.wasm", "min bytes"),
		])
		.await;
		world
			.entity_mut(router)
			.exchange_str(Request::get("/runtime/beet-ui/browser/main.wasm"))
			.await
			.xpect_eq("ui bytes");
		world
			.entity_mut(router)
			.exchange_str(Request::get("/runtime"))
			.await
			.xpect_contains("\"name\":\"beet-ui\"")
			.xpect_contains("\"platform\":\"browser\"")
			.xpect_contains("\"name\":\"beet-sw\"");
		world
			.entity_mut(router)
			.exchange(Request::get("/runtime/beet-min/browser/main.wasm"))
			.await
			.status()
			.xpect_eq(StatusCode::NOT_FOUND);
	}

	/// A runtime declared and not built when its package compiled answers a
	/// `404` naming the verb that builds it.
	#[beet_core::test]
	async fn names_the_build_of_an_unbuilt_runtime() {
		let (mut world, router, _) = served_runtimes(&[]).await;
		let response = world
			.entity_mut(router)
			.exchange(Request::get("/runtime/beet-ui/browser/main.wasm"))
			.await;
		response.status().xpect_eq(StatusCode::NOT_FOUND);
		response
			.text()
			.await
			.unwrap()
			.xpect_contains("build-runtimes");
	}

	/// A build named by its cid is answered as itself or not at all: the
	/// release served answers its own, an earlier release's as long as the repo
	/// holds it, each kept for good, and a `404` that no cache keeps for any
	/// other.
	///
	/// REGRESSION: any name was answered with the package's own bytes, kept for
	/// good, so a service worker from before a release was handed a wasm its
	/// glue could not start, and its user a page that did not load.
	#[beet_core::test]
	async fn a_named_build_is_that_build() {
		let source = StoreUri::parse("memory://named-builds").unwrap();
		let wasm = "runtime/beet-ui/browser/main.wasm";
		let store = test_package::published(&source, "ui", &[
			("main.bsx", MAIN),
			(wasm, "first"),
		])
		.await;
		test_package::publish(&store, "ui", &[(wasm, "second")]).await;
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let resolved = resolve_entry(
			Some(
				&StoreUri::parse(
					"at://did:web:localhost/ui?pds=memory://named-builds/.beet/pds",
				)
				.unwrap(),
			),
			None,
			None,
		)
		.await
		.unwrap();
		let root =
			test_package::load_resolved(&mut world, resolved, Inert).await;
		let router = world
			.run_system_cached_with::<_, Result<Entity>, _, _>(
				find_router,
				root,
			)
			.unwrap()
			.unwrap();
		let mut get = async |build: &str| {
			let response = world
				.entity_mut(router)
				.exchange(Request::get(format!("/{wasm}?build={build}")))
				.await;
			let kept = response.headers.get_raw("cache-control").unwrap()[0]
				.to_string();
			let kind = response.headers.get_raw("content-type").unwrap()[0]
				.to_string();
			(
				response.status(),
				kind,
				kept,
				response.bytes_vec().await.unwrap(),
			)
		};
		for text in ["first", "second"] {
			let (status, kind, kept, bytes) =
				get(Cid::raw(text.as_bytes()).as_str()).await;
			status.xpect_eq(StatusCode::OK);
			kind.xpect_eq("application/wasm");
			kept.xpect_contains("immutable");
			bytes.xpect_eq(text.as_bytes().to_vec());
		}
		// a blob the repo holds under another path is no build of this one
		let entry = Cid::raw(MAIN.as_bytes());
		for missing in
			[Cid::raw(b"never built").as_str(), entry.as_str(), "no-cid"]
		{
			let (status, _, kept, _) = get(missing).await;
			status.xpect_eq(StatusCode::NOT_FOUND);
			kept.xpect_contains("no-store");
		}
	}

	/// A build altered in the package's repo after it compiled is refused,
	/// its bytes never served: a runtime file is read as any file of the
	/// package, hashed against the cid its record names.
	#[beet_core::test]
	async fn refuses_an_altered_build() {
		let (mut world, router, store) = served_runtimes(&[(
			"runtime/beet-ui/browser/main.wasm",
			"ui bytes",
		)])
		.await;
		let cid = Cid::raw(b"ui bytes");
		let blob = store
			.list()
			.await
			.unwrap()
			.into_iter()
			.find(|path| path.as_str().ends_with(cid.as_str()))
			.unwrap();
		store.insert(&blob, "tampered").await.unwrap();
		let response = world
			.entity_mut(router)
			.exchange(Request::get("/runtime/beet-ui/browser/main.wasm"))
			.await;
		response.status().is_success().xpect_false();
		response
			.text()
			.await
			.unwrap()
			.xpect_contains(cid.as_str())
			.xnot()
			.xpect_contains("tampered");
	}
}
