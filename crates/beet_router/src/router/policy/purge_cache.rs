//! The signed route purging a Worker's cache.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// Mounts the purge of a Worker's cache at `path`: a `POST` whose json body
/// is one [`CachePurge`] selector, run as `ctx.cache.purge`. Workers Cache
/// is reached from inside the Worker alone, no zone purge touching it, so a
/// writer outside it (a publish's record sync, an operator's edit) calls
/// this through a [`RuntimeKeyClient`], and a write through the Worker
/// purges in process instead.
///
/// Signed, with no way to mount it unsigned: it carries
/// [`RequireRuntimeKey`], so it answers only a request one of the package's
/// own runtimes signed. A selector that is malformed or would purge nothing
/// is answered `400` naming why, any method but `POST` `405`, and a runtime
/// that is no Worker `501`, since it has no such cache.
///
/// ```html
/// <PurgeCache path="cache/purge"/>
/// ```
#[template]
pub fn PurgeCache(
	/// The route path, eg `cache/purge`.
	#[prop]
	path: String,
) -> impl Bundle {
	(
		PathPartial::new(path),
		PurgeCacheHandler,
		RequireRuntimeKey,
		route::exchange_overload::<Request, Response, _, _>(),
	)
}

/// The handler behind [`PurgeCache`]: parses and validates the selector,
/// then purges.
#[action]
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component)]
pub(crate) async fn PurgeCacheHandler(
	cx: ActionContext<Request>,
) -> Result<Response> {
	if *cx.input.method() != HttpMethod::Post {
		return Response::from_status_body(
			StatusCode::METHOD_NOT_ALLOWED,
			"a cache purge is a `POST` of its selector",
			MediaType::Text,
		)
		.xok();
	}
	let selector = match cx
		.input
		.deserialize::<CachePurge>()
		.await
		.and_then(|selector| selector.validate().map(|_| selector))
	{
		Ok(selector) => selector,
		Err(err) => {
			return Response::from_status_body(
				StatusCode::BAD_REQUEST,
				format!(
					"{err}: the body is one selector, \"everything\", \
					 {{\"tags\": [..]}} or {{\"path_prefixes\": [..]}}"
				),
				MediaType::Text,
			)
			.xok();
		}
	};
	PurgeCacheHandler::purge(&selector).await
}

impl PurgeCacheHandler {
	/// Purge `selector` from the Worker's cache.
	#[cfg(all(target_arch = "wasm32", feature = "cloudflare"))]
	async fn purge(selector: &CachePurge) -> Result<Response> {
		WorkerEnv::purge_cache(selector).await?;
		Response::ok_text(format!("purged {selector:?}")).xok()
	}

	/// No runtime but a Worker has a Workers Cache to purge.
	#[cfg(not(all(target_arch = "wasm32", feature = "cloudflare")))]
	async fn purge(_selector: &CachePurge) -> Result<Response> {
		Response::from_status_body(
			StatusCode::NOT_IMPLEMENTED,
			"this runtime is no Worker, and has no Workers Cache to purge",
			MediaType::Text,
		)
		.xok()
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	/// The environment record the mount reads its key from, apart from any
	/// other test's.
	const KEY_ENV: &str = "BEET_TEST_PURGE_CACHE_KEY";

	/// A router mounting the purge at `cache/purge` in a package holding its
	/// runtime key, and the keyring the key landed.
	fn mount() -> (World, Entity, RuntimeKeyring) {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let root = world.spawn(PackageStore::root(BlobStore::temp())).id();
		let key = world
			.spawn((ChildOf(root), RuntimeKey::default().with_env(KEY_ENV)))
			.id();
		let router = world
			.spawn((ChildOf(root), Router, children![
				PurgeCache {
					path: "cache/purge".into()
				}
				.into_snippet_bundle()
			]))
			.flush();
		let keyring =
			world.entity(key).get::<RuntimeKeyring>().unwrap().clone();
		(world, router, keyring)
	}

	fn purge(body: &str) -> Request {
		Request::new(HttpMethod::Post, "/cache/purge")
			.with_header_raw("host", "beetmania.test")
			.with_body(body.to_string())
	}

	/// An unsigned purge is refused before the handler runs, and a signed
	/// one with a malformed selector or the wrong method is refused naming
	/// why; a well formed one reaches the purge, which no native runtime has.
	#[beet_core::test]
	async fn refuses_unsigned_and_malformed_purges() {
		let (mut world, router, keyring) = mount();
		let mut send = async |request: Request| {
			world.entity_mut(router).exchange(request).await
		};
		send(purge("\"everything\""))
			.await
			.status()
			.xpect_eq(StatusCode::UNAUTHORIZED);
		let response =
			send(keyring.sign(purge("{\"tags\": []}")).await.unwrap()).await;
		response.status().xpect_eq(StatusCode::BAD_REQUEST);
		response
			.text()
			.await
			.unwrap()
			.xpect_contains("names no tag");
		send(keyring.sign(purge("\"some\"")).await.unwrap())
			.await
			.status()
			.xpect_eq(StatusCode::BAD_REQUEST);
		send(
			keyring
				.sign(
					Request::get("/cache/purge")
						.with_header_raw("host", "beetmania.test"),
				)
				.await
				.unwrap(),
		)
		.await
		.status()
		.xpect_eq(StatusCode::METHOD_NOT_ALLOWED);
		send(keyring.sign(purge("\"everything\"")).await.unwrap())
			.await
			.status()
			.xpect_eq(StatusCode::NOT_IMPLEMENTED);
	}
}
