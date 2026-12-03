//! `<ServeRuntimes>`: the runtimes a package declares, served at `/runtime`.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// Serves the runtimes the package declares ([`Runtime`], under its
/// `<Package>`) at `/runtime`, each from its build's place in the package
/// store at the same path, `runtime/<name>/<platform>/`: a page's
/// `<Wasm runtime="beet-ui">` boots `/runtime/beet-ui/browser/main.wasm`
/// beside its glue `main.js`. `/runtime` itself answers the manifest, every
/// runtime declared, as json. A path under no declared runtime is a `404`,
/// so a build sitting in `runtime/` is served only once declared.
///
/// A [`ServiceWorker`]'s script is answered here too, beside the runtime it
/// boots (`/runtime/beet-sw/browser/worker.js`). A file requested with
/// `?build=<digest>`, as the worker's script names its build, is cached for
/// good; every other as `cache` says.
///
/// ```bsx
/// <Package name="ui" version="0.1.0">
/// 	<Runtime name="beet-ui" platform="browser"/>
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
		PathPartial::new(format!("{}/*{STORE_PATH_PARAM}?", Runtime::DIR)),
		ServeRuntimesHandler,
		route::exchange_overload::<RequestParts, Response, _, _>(),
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
/// [`ServiceWorker`]'s script, or a declared runtime's file from the nearest
/// self-or-ancestor [`BlobStore`].
#[action]
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component)]
pub(crate) async fn ServeRuntimesHandler(
	/// The build's digest a file is named by, so a new build is a new url
	/// and the file is cached for good.
	#[param]
	build: Option<SmolStr>,
	cx: ActionContext<RequestParts>,
) -> Result<Response> {
	let path = cx
		.input
		.get_params(STORE_PATH_PARAM)
		.map(|segments| FwdPath::from_segments(segments))
		.transpose()
		.map_err(|err| {
			HttpError::new(StatusCode::BAD_REQUEST, err.to_string())
		})?
		.unwrap_or_default();
	let (runtimes, workers) = cx
		.caller
		.with_state::<(Query<&Runtime>, Query<&ServiceWorker>), _>(
			|_, (runtimes, workers)| {
				(
					runtimes.iter().cloned().collect::<Vec<_>>(),
					workers.iter().cloned().collect::<Vec<_>>(),
				)
			},
		)
		.await?;
	if path.as_str().is_empty() {
		return manifest(&runtimes);
	}
	// the runtime the path is under, and the file within its directory
	let path = FwdPath::new(format!("{}/{path}", Runtime::DIR))?;
	let Some(runtime) = runtimes
		.iter()
		.find(|runtime| path.parent().as_ref() == Some(&runtime.dir()))
	else {
		return Err(HttpError::new(
			StatusCode::NOT_FOUND,
			format!(
				"no runtime declared at `/{path}`: a `<Runtime name platform/>` \
				 under the entry's `<Package>` declares one"
			),
		)
		.into());
	};
	let store = cx
		.caller
		.with_state::<AncestorQuery<&BlobStore>, Result<BlobStore>>(
			|entity, stores| stores.get(entity).cloned(),
		)
		.await??;
	let worker = workers.iter().find(|worker| {
		runtime.platform == Platform::Browser
			&& worker.runtime == runtime.name
			&& path == worker.script_path()
	});
	match (worker, build) {
		(Some(worker), _) => worker.respond(&store).await,
		(None, Some(_)) => serve_blob(&store, &path)
			.await?
			.with_header("cache-control", "public, max-age=31536000, immutable")
			.xok(),
		(None, None) => serve_blob(&store, &path).await,
	}
}

/// Every runtime declared, as json: the package's manifest of what it runs
/// as, and where.
#[cfg(feature = "json")]
fn manifest(runtimes: &[Runtime]) -> Result<Response> {
	Response::with_json(&runtimes.to_vec())
}

/// The manifest answers json, so a build without it refuses one.
#[cfg(not(feature = "json"))]
fn manifest(_runtimes: &[Runtime]) -> Result<Response> {
	bevybail!(
		"the runtimes' manifest answers json, which this build leaves out (the \
		 `json` feature)"
	)
}

#[cfg(test)]
pub(crate) mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	/// A router serving the runtimes of a store holding `files`: the package
	/// declares `beet-ui` and `beet-sw` for the browser, and the worker
	/// boots `beet-sw`.
	pub(crate) async fn served_runtimes(
		files: &[(&str, &[u8])],
	) -> (World, Entity) {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let store = BlobStore::temp();
		for (path, bytes) in files {
			store
				.insert(&FwdPath::new(*path).unwrap(), bytes.to_vec())
				.await
				.unwrap();
		}
		let runtime = |name: &str| Runtime {
			name: RuntimeName::parse(name).unwrap(),
			platform: Platform::Browser,
			crates: default(),
		};
		let router = world
			.spawn((Router, store, children![
				runtime("beet-ui"),
				runtime("beet-sw"),
				ServiceWorker {
					runtime: RuntimeName::parse("beet-sw").unwrap(),
					package: Some(Url::coerce("/package")),
					entry: Some("main.bsx".into()),
				},
				ServeRuntimes { cache: default() }.into_snippet_bundle(),
			]))
			.id();
		(world, router)
	}

	/// A declared runtime's files are served at their path, the manifest
	/// lists every runtime declared, and a build no runtime declares is not
	/// served.
	#[beet_core::test]
	async fn serves_only_declared_runtimes() {
		let (mut world, router) = served_runtimes(&[
			("runtime/beet-ui/browser/main.wasm", b"ui bytes"),
			("runtime/beet-min/browser/main.wasm", b"min bytes"),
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
}
