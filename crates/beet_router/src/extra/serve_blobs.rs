//! Serving files from a [`BlobStore`] as static-file routes.

use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::exports::bytes::Bytes;
use beet_net::prelude::*;
#[cfg(any(feature = "std", feature = "scene"))]
use beet_scene::prelude::LinkedPackage;

/// Serves the files of the nearest self-or-ancestor [`BlobStore`] beneath the
/// route it is mounted on, the rest of the path naming the file.
///
/// The route's path is the *only* thing it scopes, so
/// `<Route path="assets" {ServeBlobs}/>` serves the store *root* under
/// `/assets`. Serving a subfolder is composition: pair with a co-located
/// [`FolderPath`] scoping the inherited store (which is exactly [`AssetsFolder`]), or
/// co-locate a store of its own.
///
/// A folder may hold pages beside its files: the route of a page is tried
/// first, so `designs/board.md`, a page at `designs/board`, is answered as one
/// beside `designs/board.png`, and only a file named exactly as a page is, ie
/// `designs/board` with no extension, is out of reach.
///
/// The mount is also the server half of beet's one store protocol, the store
/// another process reads and, where declared `write`, writes through an
/// `HttpStore`, key for key: its listing rides the same route under `json`
/// (`GET /assets/docs?list` answers the keys under `docs` as a JSON array,
/// relative to it), and the protocol's table is `HttpStore`'s docs. Without
/// `write` every write answers `405`, so a published site is never written
/// through its own mount. With it a script there is answered as plain bytes,
/// which no page runs, since whoever asked put it there. The package a page's
/// tab boots is published by [`ServePackage`].
///
/// ```bsx
/// <Route path="store" {ServeBlobs{write:true}}/>
/// ```
#[template]
pub fn ServeBlobs(
	/// Mark served files cacheable with this browser TTL (eg `cache="1h"`); the
	/// edge TTL is the [`CacheHeaders`] default, refreshed early by a deploy
	/// purge. Unset serves with no cache header (a live dev mount).
	cache: Option<Duration>,
	/// Answer the store protocol's writes, `PUT` and `DELETE` on a path or a
	/// folder, into the served store, a script file then read back as plain bytes:
	/// a page of the origin runs none somebody put there. A store knows no file's
	/// author, so a read only mount over one another mount writes does not know
	/// to, and is for files the package's author put there alone.
	#[prop(default)]
	write: bool,
) -> impl Bundle {
	serve_blobs(cache, ServeBlobsHandler { write, ..default() })
}

/// The handler and cache policy [`ServeBlobs`] and [`ServePackage`] share.
pub(crate) fn serve_blobs(
	cache: Option<Duration>,
	handler: ServeBlobsHandler,
) -> impl Bundle {
	(
		handler,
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

/// The handler behind [`ServeBlobs`]: answers the store protocol over the
/// rest of the path from the nearest self-or-ancestor [`BlobStore`], a read by
/// static-host rules (see [`serve_blob`]), answering a byte range where one is
/// asked for, and, where `write` is declared, a `PUT` or `DELETE` of a path or a
/// folder.
///
/// A file passes through in parts, whatever its size, in and out. What its
/// request must hold whole is within the server's
/// [`max_body_bytes`](ServerLimits::max_body_bytes): the batch a folder is
/// written from, and a file written on a condition, which is checked and
/// written as one step.
///
/// Resolves the store by composition rather than constructing one, so any adjacent
/// store (filesystem, S3, in-memory) backs the route. A co-located [`FolderPath`] has
/// already scoped that store to its subfolder, so this just reads the resolved store.
#[action]
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component)]
pub(crate) async fn ServeBlobsHandler(
	/// Whether the store protocol's writes reach the store, else `405`.
	#[field]
	write: bool,
	/// Whether of a linked package's store only what the package publishes is
	/// answered, anything else in it not found.
	#[field]
	package: bool,
	/// The path in the store, the store's root when absent.
	#[param(path, rest)]
	store_path: Option<FwdPath>,
	/// Answer the keys under the path as a JSON array, relative to it, rather
	/// than the file: the listing an `HttpStore` reads the mount through, its
	/// `LIST_PARAM`.
	#[param]
	list: bool,
	/// Answer the folder record at the path with every one beneath it as a
	/// `StoreBatch`, rather than the file alone, its `TREE_PARAM`.
	#[param]
	tree: bool,
	/// The request names a folder: a `PUT` writes the batch its body
	/// holds beneath it, a `DELETE` removes everything there.
	#[param]
	folder: bool,
	cx: ActionContext<Request>,
) -> Result<Response> {
	// the nearest self-or-ancestor store (a `FolderPath` co-located on this route has
	// already scoped it to the served subfolder).
	let store = StoreRef::nearest::<BlobStore>(&cx.caller).await?;
	let path = store_path.unwrap_or_default();
	// a secrets document sitting in the served store is never served,
	// listed or written, however the store is mounted, one served by a
	// folder of it included
	let (documents, mounted) = cx
		.caller
		.with_state::<(Query<&Secrets>, AncestorQuery<&FolderPath>), _>(
			|entity, (documents, folders)| {
				(
					documents.iter().cloned().collect::<Vec<_>>(),
					folders
						.get_all(entity)
						.into_iter()
						.rev()
						.fold(FwdPath::default(), |path, folder| {
							path.join(&folder.0)
						}),
				)
			},
		)
		.await?;
	#[cfg(any(feature = "std", feature = "scene"))]
	let linked = match package {
		true => {
			cx.caller
				.with_state::<AncestorQuery<&LinkedPackage>, _>(
					|entity, linked| linked.get(entity).ok().cloned(),
				)
				.await?
		}
		false => None,
	};
	let unpublished = |key: &str| {
		#[cfg(any(feature = "std", feature = "scene"))]
		return package
			&& !linked.as_ref().is_some_and(|linked| {
				FwdPath::new(key).is_ok_and(|key| {
					linked.publishes(&key)
						|| linked.publishes(&key.join(&fwd_path!("index.html")))
				})
			});
		// a build that links no package publishes none of it
		#[cfg(not(any(feature = "std", feature = "scene")))]
		return {
			let _ = key;
			package
		};
	};
	let hidden = |key: &str| {
		documents.iter().any(|doc| {
			doc.lands_at(key) || doc.lands_at(&format!("{mounted}/{key}"))
		}) || unpublished(key)
	};
	let method = *cx.input.method();
	match method {
		HttpMethod::Get | HttpMethod::Head if list => {
			list_blobs(&store, &path, &hidden).await
		}
		HttpMethod::Get | HttpMethod::Head => {
			if hidden(path.as_str()) {
				return Err(HttpError::new(StatusCode::NOT_FOUND, "").into());
			}
			if tree && let Some(response) = read_tree(&store, &path).await? {
				return Ok(response);
			}
			// a package holding its files is served as it runs, but through a
			// mount that also writes them, which answers what was written
			let held = match write {
				true => None,
				false => {
					let blob = store.blob(path.clone());
					cx.caller
						.with_state::<AncestorQuery<&PackageFiles>, _>(
							move |entity, files| {
								files.get(entity).ok()?.as_held(&blob)
							},
						)
						.await?
				}
			};
			let (store, path) = held
				.map(|blob| (blob.store().clone(), blob.path().clone()))
				.unwrap_or((store, path));
			let response = read_blob(
				&store,
				&path,
				BlobRead::of(cx.input.request_parts()),
			)
			.await?;
			match write {
				true => response.without_script(),
				false => response,
			}
			.xok()
		}
		HttpMethod::Put | HttpMethod::Delete if !write => Err(HttpError::new(
			StatusCode::METHOD_NOT_ALLOWED,
			"this mount is read only: declare `ServeBlobs{write:true}` to accept writes",
		)
		.into()),
		HttpMethod::Put | HttpMethod::Delete => {
			write_blobs(&store, &path, folder, &hidden, cx.input).await
		}
		_ => Err(HttpError::new(
			StatusCode::METHOD_NOT_ALLOWED,
			format!("the store protocol has no `{method}`"),
		)
		.into()),
	}
}

/// Every folder record of the tree whose root is at `path`, `None` where the
/// file there is no folder record, which then answers as any other.
#[cfg(feature = "dag_cbor")]
async fn read_tree(
	store: &BlobStore,
	path: &FwdPath,
) -> Result<Option<Response>> {
	let Some(records) = EmulatorPds::folder_tree(store, path).await? else {
		return Ok(None);
	};
	let body = StoreBatch::new(records).encode(MediaType::Postcard)?;
	Response::ok()
		.with_media(MediaBytes::new(body.media_type(), body.body))
		.xsome()
		.xok()
}

/// A build with no repo has no folder record to answer.
#[cfg(not(feature = "dag_cbor"))]
async fn read_tree(
	_store: &BlobStore,
	_path: &FwdPath,
) -> Result<Option<Response>> {
	Ok(None)
}

/// A `read` of `path`: the object there from a store keeping versions, its
/// own version on it whatever public url it has, else by static-host rules.
async fn read_blob(
	store: &BlobStore,
	path: &FwdPath,
	read: BlobRead,
) -> Result<Response> {
	if store.conditional_writes()
		&& !path.as_str().is_empty()
		&& let Some(response) = read.respond(store, path).await?
	{
		return response.xok();
	}
	serve_blob(store, path, read).await
}

/// A `PUT` or `DELETE` of `path`, or of the folder there when `folder`,
/// under the condition its headers name.
async fn write_blobs(
	store: &BlobStore,
	path: &FwdPath,
	folder: bool,
	hidden: &(dyn Fn(&str) -> bool + Sync),
	request: Request,
) -> Result<Response> {
	let refuse_hidden = |key: &FwdPath| -> Result {
		match hidden(key.as_str()) {
			true => Err(HttpError::new(
				StatusCode::FORBIDDEN,
				format!(
					"`{key}` is a secrets document, never written through a mount"
				),
			)
			.into()),
			false => Ok(()),
		}
	};
	let condition = request_condition(request.headers())?;
	let method = *request.method();
	match (method, folder) {
		(HttpMethod::Put, true) => {
			let entries = folder_entries(request)
				.await?
				.into_iter()
				.map(|(key, bytes)| {
					let key = path.join(&key);
					refuse_hidden(&key)?;
					Ok((key, bytes))
				})
				.collect::<Result<Vec<_>>>()?;
			store.insert_many(entries).await?;
			Response::from_status(StatusCode::NO_CONTENT).xok()
		}
		(HttpMethod::Put, false) => {
			refuse_hidden(path)?;
			let body = request.into_parts().1;
			if condition == BlobCondition::Any {
				store.insert_body(path, body).await?;
				return Response::from_status(StatusCode::NO_CONTENT).xok();
			}
			let body = body.into_bytes().await?;
			match store.insert_if(path, body, condition).await {
				Ok(version) => Response::from_status(StatusCode::NO_CONTENT)
					.with_header("etag", &format!("\"{}\"", version.as_str()))
					.xok(),
				Err(err) => conflict_status(err),
			}
		}
		(_, true) => {
			// what the folder holds goes with it, a hidden file among them
			for key in list_beneath(store, path).await? {
				refuse_hidden(&path.join(&key))?;
			}
			store.remove_folder(path).await?;
			Response::from_status(StatusCode::NO_CONTENT).xok()
		}
		(_, false) => {
			refuse_hidden(path)?;
			if condition == BlobCondition::Any {
				if !store.exists(path).await? {
					return Err(HttpError::new(
						StatusCode::NOT_FOUND,
						format!("no file at `{path}`"),
					)
					.into());
				}
				store.remove(path).await?;
				return Response::from_status(StatusCode::NO_CONTENT).xok();
			}
			match store.remove_if(path, condition).await {
				Ok(()) => Response::from_status(StatusCode::NO_CONTENT).xok(),
				Err(err) => conflict_status(err),
			}
		}
	}
}

/// Every key under `path`, relative to it, the store's own where it is empty.
async fn list_beneath(
	store: &BlobStore,
	path: &FwdPath,
) -> Result<Vec<FwdPath>> {
	match path.as_str().is_empty() {
		true => store.list().await,
		false => store.with_subfolder(path.clone()).list().await,
	}
}

/// The blobs of the [`StoreBatch`] a folder's `PUT` holds, by their path in it.
#[cfg(feature = "json")]
async fn folder_entries(request: Request) -> Result<Vec<(FwdPath, Bytes)>> {
	let content_type = request
		.headers()
		.first_raw("content-type")
		.unwrap_or_default()
		.to_string();
	let body = request.into_parts().1.into_bytes().await?;
	StoreBatch::decode(&content_type, &body)
		.map_err(|err| {
			HttpError::new(StatusCode::BAD_REQUEST, err.to_string())
		})?
		.into_entries()
		.xok()
}

/// A batch's formats ride the `json` feature.
#[cfg(not(feature = "json"))]
async fn folder_entries(_request: Request) -> Result<Vec<(FwdPath, Bytes)>> {
	bevybail!(
		"a folder is written from a batch, which this build leaves out (the `json` feature)"
	)
}

/// The condition a write's `If-Match` or `If-None-Match: *` names.
fn request_condition(headers: &HeaderMap) -> Result<BlobCondition> {
	match (
		headers.first_raw("if-match"),
		headers.first_raw("if-none-match"),
	) {
		(Some(_), Some(_)) => Err(HttpError::new(
			StatusCode::BAD_REQUEST,
			"a write takes `If-Match` or `If-None-Match`, not both",
		)
		.into()),
		(Some(tag), None) => BlobCondition::Matches(BlobVersion::new(
			tag.trim().trim_start_matches("W/").trim_matches('"'),
		))
		.xok(),
		(None, Some("*")) => BlobCondition::Absent.xok(),
		(None, Some(other)) => Err(HttpError::new(
			StatusCode::BAD_REQUEST,
			format!("`If-None-Match: {other}`: a write names `*` alone"),
		)
		.into()),
		(None, None) => BlobCondition::Any.xok(),
	}
}

/// A conditional write's failure as its answer: a [`BlobConflict`] is `412`.
fn conflict_status(err: BevyError) -> Result<Response> {
	match err.downcast_ref::<BlobConflict>() {
		Some(conflict) => Err(HttpError::new(
			StatusCode::PRECONDITION_FAILED,
			conflict.to_string(),
		)
		.into()),
		None => Err(err),
	}
}

/// The keys under `path` as a JSON array, relative to it: the mount's root
/// lists every key, a subfolder the keys beneath it, none that is `hidden`.
#[cfg(feature = "json")]
async fn list_blobs(
	store: &BlobStore,
	path: &FwdPath,
	hidden: &(dyn Fn(&str) -> bool + Sync),
) -> Result<Response> {
	list_beneath(store, path)
		.await?
		.xmap(|mut keys| {
			keys.retain(|key| !hidden(path.join(key).as_str()));
			keys.sort();
			keys
		})
		.xref()
		.xmap(Response::with_json)
}

/// A listing answers json, so a build without it refuses one.
#[cfg(not(feature = "json"))]
async fn list_blobs(
	_store: &BlobStore,
	path: &FwdPath,
	_hidden: &(dyn Fn(&str) -> bool + Sync),
) -> Result<Response> {
	bevybail!(
		"listing `{path}` answers json, which this build leaves out (the `json` feature)"
	)
}

/// Serves the files under the folder `src`, resolved against the nearest ancestor
/// [`BlobStore`], beneath the route it is mounted on: [`ServeBlobs`] with a
/// [`FolderPath`] scoping the inherited store to `src`.
///
/// One store, no env: the deployed package bucket is a replica of the checkout, so
/// the same relative path resolves either side of a deploy.
///
/// ```bsx
/// <Route path="assets" {AssetsFolder{src:"examples/wasm/assets", cache:"1h"}}/>
/// ```
#[template]
pub fn AssetsFolder(
	/// The folder served, relative to the nearest ancestor store root.
	#[prop]
	src: FwdPath,
	/// Browser cache TTL for the served files, forwarded to [`ServeBlobs`].
	cache: Option<Duration>,
) -> impl Bundle {
	(serve_blobs(cache, default()), FolderPath(src))
}

// the tests assemble a router with a temp store, both adjacent (on an ancestor) and
// co-located (on the route), to prove the self-or-ancestor lookup.
#[cfg(all(test, feature = "std"))]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	fn router_world() -> World { (AsyncPlugin, RouterPlugin).into_world() }

	/// A temp store with a single `style.css` file.
	async fn css_store() -> BlobStore {
		let store = BlobStore::temp();
		store
			.insert(&fwd_path!("style.css"), "body { color: red; }")
			.await
			.unwrap();
		store
	}

	/// A serve route mounted at `mount`, serving the captured path from a
	/// self-or-ancestor [`BlobStore`] (the [`ServeBlobs`] template expansion; the
	/// `FolderPath`-scoped subfolder case is covered by `beetmania` end to end).
	fn serve_route(mount: &str) -> impl Bundle {
		route::new(mount, ServeBlobs::default().into_snippet_bundle())
	}

	/// A store on an ancestor (the router) backs a child serve route: the
	/// composable pattern, no store built on the fly.
	#[beet_core::test]
	async fn serves_from_ancestor_store() {
		router_world()
			.spawn((Router::with_defaults(), css_store().await, children![
				serve_route("assets")
			]))
			.exchange(Request::get("assets/style.css"))
			.await
			.unwrap_str()
			.await
			.xpect_contains("color: red");
	}

	/// A request naming a byte range is answered those bytes, so a media
	/// element can seek into a sound the mount serves.
	#[beet_core::test]
	async fn answers_a_byte_range() {
		let response = router_world()
			.spawn((Router::with_defaults(), css_store().await, children![
				serve_route("assets")
			]))
			.exchange(
				Request::get("assets/style.css").with_header::<header::Range>(
					header::ByteRange::Bounded(0, 3),
				),
			)
			.await;
		response.status().xpect_eq(StatusCode::PARTIAL_CONTENT);
		response.unwrap_str().await.xpect_eq("body");
	}

	/// A captured path climbing out of the mount is a bad request, never a
	/// key clamped back inside the store.
	#[beet_core::test]
	async fn refuses_a_path_climbing_out() {
		let response = router_world()
			.spawn((Router::with_defaults(), css_store().await, children![
				serve_route("assets")
			]))
			.exchange(Request::get("assets/../../style.css"))
			.await;
		let status = response.status();
		response.text().await.unwrap().xpect_contains("climbs out");
		status.xpect_eq(StatusCode::BAD_REQUEST);
	}

	/// A store co-located on the serve route entity also resolves (self is the
	/// nearest match), eg the `src`-seeded local store.
	#[beet_core::test]
	async fn serves_from_colocated_store() {
		router_world()
			.spawn((Router::with_defaults(), children![(
				serve_route("assets"),
				css_store().await
			)]))
			.exchange(Request::get("assets/style.css"))
			.await
			.unwrap_str()
			.await
			.xpect_contains("color: red");
	}

	/// A secrets document in the served store, as an entry's conventional
	/// `secrets.toml` sits beside it in its package store, is neither served nor
	/// listed, while the rest of the store is.
	///
	/// REGRESSION: `examples/beetmania` gained its own document, and its
	/// package mount would have published it at
	/// `/package/secrets.toml`.
	#[cfg(feature = "json")]
	#[beet_core::test]
	async fn never_serves_a_secrets_document() {
		let store = css_store().await;
		store
			.insert(&fwd_path!("secrets.toml"), "sealed")
			.await
			.unwrap();
		let mut world = router_world();
		world.spawn(Secrets::default());
		let router = world
			.spawn((Router::with_defaults(), store, children![serve_route(
				"package"
			)]))
			.id();
		world
			.entity_mut(router)
			.exchange(Request::get("package/secrets.toml"))
			.await
			.status()
			.xpect_eq(StatusCode::NOT_FOUND);
		world
			.entity_mut(router)
			.exchange(Request::get("package/style.css"))
			.await
			.status()
			.xpect_eq(StatusCode::OK);
		world
			.entity_mut(router)
			.exchange(Request::get("package?list"))
			.await
			.unwrap_str()
			.await
			.xpect_contains("style.css")
			.xnot()
			.xpect_contains("secrets");
	}

	/// A secrets document kept in a folder is not found, listed or written
	/// through a mount, whether the folder is named by the request or is the
	/// one mounted.
	#[cfg(feature = "json")]
	#[beet_core::test]
	async fn never_serves_a_secrets_document_in_a_folder() {
		let store = BlobStore::temp();
		for path in ["assets/keys/style.css", "assets/keys/mail.toml"] {
			store
				.insert(&FwdPath::new(path).unwrap(), "kept")
				.await
				.unwrap();
		}
		let mut world = router_world();
		world.spawn(Secrets::new("assets/keys/mail.toml"));
		let writable = || ServeBlobs {
			write: true,
			..default()
		};
		let router = world
			.spawn((Router::with_defaults(), store.clone(), children![
				route::new("package", writable().into_snippet_bundle()),
				(
					route::new("assets", writable().into_snippet_bundle()),
					FolderPath(fwd_path!("assets")),
				),
			]))
			.flush();
		let batch = StoreBatch::default()
			.with(fwd_path!("mail.toml"), "written")
			.encode(MediaType::Json)
			.unwrap();
		for folder in ["package/assets/keys", "assets/keys"] {
			for (request, status) in [
				(
					Request::get(format!("{folder}/mail.toml")),
					StatusCode::NOT_FOUND,
				),
				(
					Request::put(format!("{folder}/mail.toml"))
						.with_body("written"),
					StatusCode::FORBIDDEN,
				),
				(
					Request::put(format!("{folder}?folder"))
						.with_content_type(batch.media_type())
						.with_body(batch.body.clone()),
					StatusCode::FORBIDDEN,
				),
			] {
				world
					.entity_mut(router)
					.exchange(request)
					.await
					.status()
					.xpect_eq(status);
			}
			world
				.entity_mut(router)
				.exchange(Request::get(format!("{folder}?list")))
				.await
				.unwrap_str()
				.await
				.xpect_eq(r#"["style.css"]"#);
		}
		store
			.get(&fwd_path!("assets/keys/mail.toml"))
			.await
			.unwrap()
			.to_vec()
			.xpect_eq(b"kept".to_vec());
	}

	/// A folder is not removed through a mount with a secrets document in it,
	/// whether the folder is the document's own or the whole store.
	#[beet_core::test]
	async fn a_folder_holding_a_secrets_document_stays() {
		let store = css_store().await;
		store
			.insert(&fwd_path!("shop/secrets.toml"), "sealed")
			.await
			.unwrap();
		let mut world = router_world();
		world.spawn(Secrets::default());
		let router = world
			.spawn((Router::with_defaults(), store.clone(), children![
				route::new(
					"package",
					ServeBlobs {
						write: true,
						..default()
					}
					.into_snippet_bundle()
				)
			]))
			.id();
		for folder in ["package/shop", "package"] {
			world
				.entity_mut(router)
				.exchange(
					Request::new(HttpMethod::Delete, folder)
						.with_param("folder", "true"),
				)
				.await
				.status()
				.xpect_eq(StatusCode::FORBIDDEN);
		}
		store.list().await.unwrap().len().xpect_eq(2);
	}

	/// A package mount above which no package is linked answers nothing, since
	/// nothing in its store is known to be published.
	#[beet_core::test]
	async fn a_mount_with_no_package_publishes_nothing() {
		let mut world = router_world();
		let router = world
			.spawn((Router::with_defaults(), css_store().await, children![
				route::new("package", ServeBlobsHandler {
					package: true,
					..default()
				})
			]))
			.id();
		world
			.entity_mut(router)
			.exchange(Request::get("package/style.css"))
			.await
			.status()
			.xpect_eq(StatusCode::NOT_FOUND);
	}

	/// The real `site/` layout: a store rooted at the entry's directory plus
	/// `<Route path="assets" {AssetsFolder{src:"assets"}}/>` serves a blog image out of `site/assets`, the
	/// one resolution dev and the deployed package bucket share. Skipped on a
	/// checkout without hydrated site assets (a fresh clone before
	/// `just site-shared pull`).
	#[beet_core::test]
	async fn site_assets_folder_serves_blog_image() {
		let Ok(site) = AbsPath::new_workspace_rel("site") else {
			return;
		};
		if !fs_ext::exists(site.join("assets/blog/kiama-sea-shanty-club.jpg"))
			.unwrap_or(false)
		{
			return;
		}
		router_world()
			.spawn((Router::with_defaults(), FsStore::new(site), children![
				route::new(
					"assets",
					AssetsFolder {
						src: fwd_path!("assets"),
						cache: default(),
					}
					.into_snippet_bundle()
				)
			]))
			.exchange(Request::get("assets/blog/kiama-sea-shanty-club.jpg"))
			.await
			.status()
			.xpect_eq(StatusCode::OK);
	}

	/// `?list` answers the keys under the requested path as json, relative to
	/// it, so an `HttpStore` on the mount lists the store it publishes.
	#[cfg(feature = "json")]
	#[beet_core::test]
	async fn lists_keys_as_json() {
		let store = BlobStore::temp();
		for path in ["main.bsx", "docs/a.md", "docs/b/c.md"] {
			store
				.insert(&FwdPath::new(path).unwrap(), "x")
				.await
				.unwrap();
		}
		let mut world = router_world();
		let root = world
			.spawn((Router::with_defaults(), store, children![serve_route(
				"package"
			)]))
			.flush();
		let mut list = async |path: &str| -> Vec<FwdPath> {
			world
				.entity_mut(root)
				.exchange(Request::get(path).with_flag(HttpStore::LIST_PARAM))
				.await
				.json()
				.await
				.unwrap()
		};
		list("package").await.xpect_eq(vec![
			fwd_path!("docs/a.md"),
			fwd_path!("docs/b/c.md"),
			fwd_path!("main.bsx"),
		]);
		list("package/docs")
			.await
			.xpect_eq(vec![fwd_path!("a.md"), fwd_path!("b/c.md")]);
	}

	/// `store` mounted at `/package` on a real loopback listener; answers the
	/// mount's url.
	#[cfg(all(
		feature = "json",
		feature = "http",
		not(target_arch = "wasm32")
	))]
	fn serve_store(store: BlobStore, write: bool) -> String {
		let (mut server, on_spawn) =
			HttpServer::bind_loopback(HttpServer::start_mini_on);
		// leave the process-global loopback port to whoever owns it
		server.canonical = false;
		let url = server.local_url();
		std::thread::spawn(move || {
			App::new()
				.add_plugins((WakeRunnerPlugin::minimal(), RouterPlugin))
				.spawn((server, on_spawn, store, children![(
					Router::default(),
					children![route::new(
						"package",
						ServeBlobs { write, ..default() }.into_snippet_bundle()
					)]
				)]))
				.run();
		});
		format!("{url}/package")
	}

	/// The mount read back through an [`HttpStore`] over a real listener: a
	/// key reads, a listing lists (the root and a subfolder), and a missing key is
	/// absent rather than an error, the miss a store fork reads through to
	/// its upstream on.
	#[cfg(all(
		feature = "json",
		feature = "http",
		not(target_arch = "wasm32")
	))]
	#[beet_core::test]
	async fn an_http_store_reads_the_mount() {
		let store = BlobStore::temp();
		for (path, body) in [
			("main.bsx", "<Router/>"),
			("docs/a.md", "# a"),
			("docs/b/c.md", "# c"),
		] {
			store
				.insert(&FwdPath::new(path).unwrap(), body)
				.await
				.unwrap();
		}
		let http = BlobStore::new(HttpStore::new(serve_store(store, false)));
		http.get_media(&fwd_path!("main.bsx"))
			.await
			.unwrap()
			.as_utf8()
			.unwrap()
			.xpect_eq("<Router/>");
		http.exists(&fwd_path!("docs/a.md"))
			.await
			.unwrap()
			.xpect_true();
		http.exists(&fwd_path!("missing.md"))
			.await
			.unwrap()
			.xpect_false();
		// an absent derived file reads as nothing, asked with a `HEAD` alone,
		// so a browser reading an unpublished index sees no failed fetch
		Derivation::new(fwd_path!("derived/missing.json"))
			.read(&http)
			.await
			.unwrap()
			.xpect_none();
		http.get(&fwd_path!("missing.md"))
			.await
			.unwrap_err()
			.downcast_ref::<HttpError>()
			.unwrap()
			.status_code
			.xpect_eq(StatusCode::NOT_FOUND);
		http.list().await.unwrap().xpect_eq(vec![
			fwd_path!("docs/a.md"),
			fwd_path!("docs/b/c.md"),
			fwd_path!("main.bsx"),
		]);
		http.with_subfolder(fwd_path!("docs"))
			.list()
			.await
			.unwrap()
			.xpect_eq(vec![fwd_path!("a.md"), fwd_path!("b/c.md")]);
		// a mount not declared `write` refuses every write
		http.insert(&fwd_path!("main.bsx"), "<Router/>")
			.await
			.unwrap_err()
			.downcast_ref::<HttpError>()
			.unwrap()
			.status_code
			.xpect_eq(StatusCode::METHOD_NOT_ALLOWED);
		http.remove(&fwd_path!("main.bsx"))
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("read only");
	}

	/// A file moves through a mount by its source: streamed in one `PUT`, read
	/// back by range, its stat answered from its headers, and one that is not
	/// what its source says never stored.
	#[cfg(all(
		feature = "json",
		feature = "http",
		not(target_arch = "wasm32")
	))]
	#[beet_core::test]
	async fn a_file_moves_through_a_mount() {
		let mounted = CountingBlobStore::new(BlobStore::temp());
		let http = BlobStore::new(HttpStore::new(serve_store(
			BlobStore::new(mounted.clone()),
			true,
		)));
		let body = (0..2000u32)
			.flat_map(u32::to_le_bytes)
			.collect::<Vec<_>>()
			.xmap(beet_net::exports::bytes::Bytes::from);
		let from = BlobStore::temp();
		let path = fwd_path!("films/large.bin");
		from.insert(&path, body.clone()).await.unwrap();
		let source = BlobSource::open(&from, &path)
			.await
			.unwrap()
			.with_part_size(1000);
		// 1. in, as the one write a mount sees
		http.insert_from(&path, source.clone()).await.unwrap();
		mounted.get(&path).await.unwrap().xpect_eq(body.clone());
		// 2. described without being fetched
		http.stat(&path)
			.await
			.unwrap()
			.xpect_eq(Some(BlobStat::of(&body)));
		http.size(&path)
			.await
			.unwrap()
			.xpect_eq(Some(body.len() as u64));
		http.stat(&fwd_path!("missing")).await.unwrap().xpect_none();
		// 3. and out again, a range at a time
		let to = BlobStore::temp();
		to.insert_from(
			&path,
			BlobSource::open(&http, &path)
				.await
				.unwrap()
				.with_part_size(1000),
		)
		.await
		.unwrap();
		to.get(&path).await.unwrap().xpect_eq(body.clone());
		http.get_range(&path, 7990..9000)
			.await
			.unwrap()
			.xpect_eq(body.slice(7990..));
		http.get_range(&path, 9000..9001)
			.await
			.unwrap()
			.is_empty()
			.xpect_true();
		// 4. a source that changed sends less than it declared
		http.insert_from(&path, source.with_cid(Cid::raw(b"other")))
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("changed while it was read");
		mounted.get(&path).await.unwrap().xpect_eq(body);
		// an empty file is a file
		let empty = fwd_path!("empty.txt");
		from.insert(&empty, "").await.unwrap();
		http.insert_from(
			&empty,
			BlobSource::open(&from, &empty).await.unwrap(),
		)
		.await
		.unwrap();
		http.stat(&empty)
			.await
			.unwrap()
			.xpect_eq(Some(BlobStat::of(b"")));
	}

	/// A file longer than one part is never held: its `HEAD` reads none of
	/// it, a range that range alone, the whole a part at a time under the
	/// version a conditional write names, and a `PUT` lands in one write as it
	/// arrives.
	#[cfg(all(
		feature = "json",
		feature = "http",
		not(target_arch = "wasm32")
	))]
	#[beet_core::test]
	async fn a_large_file_streams() {
		const PART: usize = Body::MAX_BUFFER_SIZE;
		let dir = TempDir::new().unwrap();
		let mounted = CountingBlobStore::new(FsStore::new(dir.path().clone()));
		let url = serve_store(BlobStore::new(mounted.clone()), true);
		let body = (0..(PART * 5 / 2 / 4) as u32)
			.flat_map(u32::to_le_bytes)
			.collect::<Vec<_>>()
			.xmap(beet_net::exports::bytes::Bytes::from);
		let len = body.len();
		let file = format!("{url}/film.bin");
		let reads = || {
			[BlobOp::Get, BlobOp::GetVersioned, BlobOp::GetRange]
				.map(|op| mounted.calls(op))
		};
		// 1. in, over what a server buffers where it holds a body
		let http = BlobStore::new(HttpStore::new(url.clone()));
		let path = fwd_path!("film.bin");
		let from = BlobStore::temp();
		from.insert(&path, body.clone()).await.unwrap();
		http.insert_from(&path, BlobSource::open(&from, &path).await.unwrap())
			.await
			.unwrap();
		mounted.calls(BlobOp::InsertBody).xpect_eq(1);
		// 2. its headers alone
		let head = Request::head(&file).send().await.unwrap();
		head.status().xpect_eq(StatusCode::OK);
		head.headers()
			.first_raw("content-length")
			.xpect_eq(Some(len.to_string().as_str()));
		let version = BlobVersion::of(&body);
		let etag = format!("\"{}\"", version.as_str());
		head.headers()
			.first_raw("etag")
			.xpect_eq(Some(etag.as_str()));
		reads().xpect_eq([0, 0, 0]);
		// 3. a range, in one read of it
		let range = Request::get(&file)
			.with_header::<header::Range>(header::ByteRange::Bounded(10, 13))
			.send()
			.await
			.unwrap();
		range.status().xpect_eq(StatusCode::PARTIAL_CONTENT);
		range.bytes().await.unwrap().xpect_eq(body.slice(10..14));
		reads().xpect_eq([0, 0, 1]);
		// 4. all of it, in three
		let whole = Request::get(&file).send().await.unwrap();
		whole
			.headers()
			.first_raw("etag")
			.xpect_eq(Some(etag.as_str()));
		whole.bytes().await.unwrap().xpect_eq(body.clone());
		reads().xpect_eq([0, 0, 4]);
		// 5. past its end
		Request::get(&file)
			.with_header::<header::Range>(header::ByteRange::From(len as u64))
			.send()
			.await
			.unwrap()
			.status()
			.xpect_eq(StatusCode::RANGE_NOT_SATISFIABLE);
	}

	/// A package's folders read through the mount arrive in one response,
	/// each checked against its cid, a file that is no folder record
	/// answering no tree.
	#[cfg(all(
		feature = "json",
		feature = "http",
		feature = "dag_cbor",
		not(target_arch = "wasm32")
	))]
	#[beet_core::test]
	async fn an_http_store_reads_a_tree_at_once() {
		let store = BlobStore::temp();
		let repo = |store: BlobStore| {
			Pds::new(EmulatorPds::new(
				Did::parse("did:web:localhost").unwrap(),
				store,
			))
		};
		let folders = FolderStore::new(repo(store.clone()));
		let blob = repo(store.clone())
			.upload_blob("text", MediaType::Text)
			.await
			.unwrap();
		let edit = folders
			.edit(
				None,
				(0..20).map(|index| {
					(
						FwdPath::new(format!("{index}/deep/note.txt")).unwrap(),
						Some(PackageFile::new(blob.clone())),
					)
				}),
			)
			.await
			.unwrap();
		folders.write(&edit.written).await.unwrap();
		store.insert(&fwd_path!("main.bsx"), "<p/>").await.unwrap();

		let http =
			CountingBlobStore::new(HttpStore::new(serve_store(store, false)));
		let tree = FolderStore::new(repo(BlobStore::new(http.clone())))
			.tree(edit.root.as_ref())
			.await
			.unwrap();
		tree.files.paths().count().xpect_eq(20);
		http.calls(BlobOp::GetFolderTree).xpect_eq(1);
		http.calls(BlobOp::Get).xpect_eq(0);
		BlobStore::new(http)
			.get_folder_tree(&fwd_path!("main.bsx"))
			.await
			.unwrap()
			.xpect_none();
	}

	/// A mount declared `write` is the whole store protocol through an
	/// [`HttpStore`]: a put, a remove, a folder written in one request and
	/// removed in another, and a conditional write on the version a read
	/// answered, a stale one refused as the conflict a caller retries on.
	#[cfg(all(
		feature = "json",
		feature = "http",
		not(target_arch = "wasm32")
	))]
	#[beet_core::test]
	async fn an_http_store_writes_a_writable_mount() {
		let store = BlobStore::temp();
		let url = serve_store(store.clone(), true);
		let http = BlobStore::new(HttpStore::new(url.clone()));
		http.insert(&fwd_path!("scene.json"), "{}").await.unwrap();
		store
			.get(&fwd_path!("scene.json"))
			.await
			.unwrap()
			.to_vec()
			.xpect_eq(b"{}".to_vec());
		// a script whoever asked put there is nothing a page of the origin runs
		http.insert(&fwd_path!("evil.js"), "alert(1)")
			.await
			.unwrap();
		let script =
			Request::get(format!("{url}/evil.js")).send().await.unwrap();
		script
			.headers
			.get::<header::ContentType>()
			.unwrap()
			.unwrap()
			.xpect_eq(MediaType::Bytes);
		script
			.headers
			.first_raw("x-content-type-options")
			.xpect_eq(Some("nosniff"));
		http.remove(&fwd_path!("evil.js")).await.unwrap();
		// a folder in one request, and out again in another
		http.insert_many(vec![
			(fwd_path!("docs/a.md"), "# a".into()),
			(fwd_path!("docs/b/c.md"), "# c".into()),
		])
		.await
		.unwrap();
		store
			.with_subfolder(fwd_path!("docs"))
			.list()
			.await
			.unwrap()
			.xpect_eq(vec![fwd_path!("a.md"), fwd_path!("b/c.md")]);
		http.remove_folder(&fwd_path!("docs")).await.unwrap();
		store
			.list()
			.await
			.unwrap()
			.xpect_eq(vec![fwd_path!("scene.json")]);
		// a write on the version read lands, a second on the same is stale
		let (_, version) = http
			.get_versioned(&fwd_path!("scene.json"))
			.await
			.unwrap()
			.unwrap();
		// the version alone is asked by a `HEAD`, the same token
		http.version(&fwd_path!("scene.json"))
			.await
			.unwrap()
			.xpect_eq(Some(version.clone()));
		http.version(&fwd_path!("absent.json"))
			.await
			.unwrap()
			.xpect_none();
		http.insert_if(
			&fwd_path!("scene.json"),
			"{\"a\":1}".into(),
			BlobCondition::Matches(version.clone()),
		)
		.await
		.unwrap();
		http.insert_if(
			&fwd_path!("scene.json"),
			"{\"a\":2}".into(),
			BlobCondition::Matches(version),
		)
		.await
		.unwrap_err()
		.downcast_ref::<BlobConflict>()
		.xpect_some();
		http.insert_if(
			&fwd_path!("scene.json"),
			"{}".into(),
			BlobCondition::Absent,
		)
		.await
		.unwrap_err()
		.downcast_ref::<BlobConflict>()
		.xpect_some();
		http.remove(&fwd_path!("scene.json")).await.unwrap();
		http.exists(&fwd_path!("scene.json"))
			.await
			.unwrap()
			.xpect_false();
	}

	/// An extensionless path serves `<path>/index.html`, the static-host fallback.
	#[beet_core::test]
	async fn serves_index_html() {
		let store = BlobStore::temp();
		store
			.insert(&fwd_path!("bar/index.html"), "<div>fallback</div>")
			.await
			.unwrap();
		router_world()
			.spawn((Router::with_defaults(), store, children![serve_route(
				"foo"
			)]))
			.exchange(Request::get("foo/bar"))
			.await
			.unwrap_str()
			.await
			.xpect_contains("<div>fallback</div>");
	}
}
