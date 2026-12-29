//! The scene server: a bootstrap HTTP API whose *real* routes arrive over the
//! wire as a beet scene. Its loaded scene is one object of beet's store
//! protocol ([`SceneStore`]): a `PUT` of a scene document loads it, a `GET`
//! reads it back and a `DELETE` clears it, so the host verbs push to a device
//! through the same `HttpStore` any store is written through. [`Reset`]
//! returns the hardware to rest, and the behaviors a scene wires
//! ([`SpawnAction`] and any domain leaves) live elsewhere. The route listing /
//! help is handled by the router's default not-found middleware, so there is
//! no bespoke home route.
//!
//! Hardware-agnostic and no_std-friendly, so the same server runs on a host or
//! on bare-metal firmware. [`SceneServerPlugin`] is all it needs, so firmware short of
//! flash adds that alone; spawn the meta-routes under a [`Router`] (itself the
//! dispatch child of whichever server exposes it) to expose them, with
//! `<SceneServer/>` in markup or [`SceneServer::routes`] in code.

use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_scene::prelude::*;

extern crate alloc;
use alloc::format;

/// All a device needs to be sent a scene, and nothing a scene may name beyond
/// it: bsx scenes, the async world and route tree that dispatch a request, and the
/// tags of its entry,
/// `<HttpServer {CallOnReady}><Router {RequestLogger}><SceneServer/></Router></HttpServer>`.
///
/// A device whose scenes serve routes or run behaviors adds [`RouterPlugin`]
/// beside it.
#[derive(Default)]
pub struct SceneServerPlugin;

impl Plugin for SceneServerPlugin {
	fn build(&self, app: &mut App) {
		app.install_types::<(AsyncPlugin, ScenePlugin, RouteTreePlugin)>()
			.install_types::<(Route, SceneServer)>()
			.register_type::<HttpServer>()
			.register_type::<CallOnReady>()
			.register_type::<Router>()
			.register_type::<RequestLogger>()
			.register_type::<BeetSceneRoot>()
			.register_type::<SceneStore>();
	}
}

/// The scene-server meta-routes as a markup-spawnable bundle: place
/// `<SceneServer/>` under a `<Router>` inside an `<HttpServer>` to expose the
/// device's scene at `/scene` ([`SceneStore`]) and `GET /reset` ([`Reset`]),
/// the device side of a scene push. The host side is the
/// `SceneLoad`/`SceneClear`/... push commands.
#[template]
pub fn SceneServer() -> impl Bundle { SceneServer::routes() }

impl SceneServer {
	/// The path the device's scene is mounted at, the store a host pushes to.
	pub const MOUNT: &'static str = "scene";

	/// The meta-routes as a plain bundle, the code counterpart of
	/// `<SceneServer/>` for a server spawned in Rust:
	///
	/// ```ignore
	/// world.spawn((
	///     HttpServer::default(),
	///     CallOnReady::on_spawn(),
	///     children![(Router::with_defaults(), SceneServer::routes())],
	/// ));
	/// ```
	pub fn routes() -> impl Bundle {
		(
			OnSpawn::insert_child(route::new(Self::MOUNT, SceneStore)),
			OnSpawn::insert_child(route::exchange("reset", Reset)),
		)
	}
}

/// Wires an HTTP path to a behavior tree. The tree is the route entity's single
/// child; calling the route spawns a detached task that runs it, then returns at
/// once. A scene supplies the path and the tree under it.
#[action(exchange)]
#[derive(Default, Clone, Component, Reflect)]
#[reflect(Component)]
#[type_path = "scene"]
pub async fn SpawnAction(cx: ActionContext<RequestParts>) -> Response {
	let caller = cx.caller.clone();
	let child = caller
		.get(|children: &Children| children.first().copied())
		.await
		.ok()
		.flatten();
	match child {
		Some(child) => {
			// fire-and-forget: drive the tree to completion on the local pool so
			// the HTTP response returns immediately even for endless loops.
			let world = caller.world();
			world
				.run_async_local(move |world: AsyncWorld| async move {
					world.entity(child).call::<(), Outcome>(()).await?;
					Result::Ok(())
				})
				.await;
			Response::ok_text("action started\n")
		}
		None => Response::ok_text("no behavior to run\n"),
	}
}

/// The scene a device runs, as a store holding at most one object, its
/// document by name (`led-script.bsx`), over the store protocol:
///
/// | request | does |
/// | --- | --- |
/// | `PUT /scene/<name>` | loads the document, its format by extension, replacing any scene |
/// | `GET /scene/<name>` | the document as it was pushed; `404` for any other name |
/// | `GET /scene?list` | the loaded document's name, or none |
/// | `DELETE /scene/<name>`, `/scene?folder` | despawns the scene and resets the hardware |
///
/// The loaded roots are parented under the url space serving the mount, ie
/// its enclosing [`Router`], so that router serves them as routes. Its
/// ancestors are the scene's too, so a loaded behavior still resolves an
/// agent by root ancestor.
#[action]
#[derive(Default, Clone, Component, Reflect)]
#[reflect(Component)]
pub async fn SceneStore(
	/// The document's name, the whole mount when absent.
	#[param(path, rest)]
	scene_path: Option<FwdPath>,
	/// Answer the loaded document's name as a JSON array, the listing an
	/// `HttpStore` reads the mount through.
	#[param]
	list: bool,
	/// The request names the whole mount, which a `DELETE` clears.
	#[param]
	folder: bool,
	cx: ActionContext<Request>,
) -> Result<Response> {
	let path = scene_path.unwrap_or_default();
	let pushed = cx.caller.get_cloned::<PushedScene>().await.ok();
	let method = *cx.input.method();
	match method {
		HttpMethod::Get | HttpMethod::Head
			if list || path.as_str().is_empty() =>
		{
			list_scene(pushed.as_ref())
		}
		HttpMethod::Get | HttpMethod::Head => match pushed {
			Some(pushed) if pushed.path == path => {
				Response::ok().with_media(pushed.media).xok()
			}
			_ => Err(HttpError::new(
				StatusCode::NOT_FOUND,
				format!("no scene `{path}` is loaded"),
			)
			.into()),
		},
		HttpMethod::Put if folder || path.as_str().is_empty() => {
			Err(HttpError::new(
				StatusCode::BAD_REQUEST,
				"a scene is one document: `PUT /scene/<name>`",
			)
			.into())
		}
		HttpMethod::Put => {
			let media = MediaBytes::new(
				path.extension()
					.map(MediaType::from_extension)
					.unwrap_or(MediaType::Bytes),
				cx.input.into_parts().1.into_bytes().await?,
			);
			load_scene(&cx.caller, path, media).await
		}
		HttpMethod::Delete => match pushed {
			Some(pushed) if folder || pushed.path == path => {
				cx.caller
					.with_world(|world, caller| {
						BeetSceneRoot::despawn_all(world);
						world.trigger(ResetScene);
						// a refused scene leaves the one it would replace running
						if world
							.query_filtered::<(), With<BeetSceneRoot>>()
							.iter(world)
							.next()
							.is_none()
						{
							world.entity_mut(caller).remove::<PushedScene>();
						}
					})
					.await?;
				Response::from_status(StatusCode::NO_CONTENT).xok()
			}
			None if folder => {
				Response::from_status(StatusCode::NO_CONTENT).xok()
			}
			_ => Err(HttpError::new(
				StatusCode::NOT_FOUND,
				format!("no scene `{path}` is loaded"),
			)
			.into()),
		},
		_ => Err(HttpError::new(
			StatusCode::METHOD_NOT_ALLOWED,
			format!("the store protocol has no `{method}`"),
		)
		.into()),
	}
}

/// The document a [`SceneStore`] loaded, as it was pushed, kept on the
/// mount's route.
#[derive(Debug, Clone, Component)]
pub struct PushedScene {
	/// The document's name in the mount.
	pub path: FwdPath,
	/// The document's bytes and format.
	pub media: MediaBytes,
}

/// Load `media` as the device's scene, beneath the url space `caller` is
/// dispatched from, keeping it as the mount's one document.
async fn load_scene(
	caller: &AsyncEntity,
	path: FwdPath,
	media: MediaBytes,
) -> Result<Response> {
	caller
		.with_world(move |world, caller| -> Result<Response> {
			// the router this route is dispatched from, not the root ancestor: a
			// server's router is its child, and a scene loaded beside the router
			// would sit outside every url space.
			let space = world
				.with_state::<(Query<&ChildOf>, Query<&PathPartial>), _>(
					|(parents, paths)| {
						PathPattern::namespace_root(caller, &parents, &paths)
					},
				);
			match BeetSceneRoot::load(world, &media, Some(space)) {
				Ok(_) => {
					world
						.entity_mut(caller)
						.insert(PushedScene { path, media });
					Response::from_status(StatusCode::NO_CONTENT).xok()
				}
				Err(err) => {
					error!("scene: failed to load: {err}");
					world.entity_mut(caller).remove::<PushedScene>();
					Err(HttpError::new(
						StatusCode::BAD_REQUEST,
						format!("invalid scene: {err}"),
					)
					.into())
				}
			}
		})
		.await?
}

/// The mount's listing: the loaded document's name, or none.
#[cfg(feature = "json")]
fn list_scene(pushed: Option<&PushedScene>) -> Result<Response> {
	pushed
		.map(|pushed| pushed.path.clone())
		.into_iter()
		.collect::<Vec<_>>()
		.xref()
		.xmap(Response::with_json)
}

/// A listing answers json, so a build without it refuses one.
#[cfg(not(feature = "json"))]
fn list_scene(_pushed: Option<&PushedScene>) -> Result<Response> {
	bevybail!(
		"listing the scene answers json, which this build leaves out (the `json` feature)"
	)
}

/// `GET /reset` — return the hardware to its resting state (motors stopped, LEDs
/// off), leaving any loaded scene in place.
#[action]
#[derive(Default, Clone, Component)]
pub async fn Reset(cx: ActionContext<RequestParts>) -> Response {
	cx.caller
		.with_world(|world, _caller| {
			world.trigger(ResetScene);
		})
		.await
		.ok();
	Response::ok_text("reset\n")
}

#[cfg(all(test, feature = "quickjs"))]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;
	use beet_scene::prelude::*;

	fn server_world() -> World {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		world.insert_resource(pkg_config!());
		world
	}

	/// A host-serialized one-route scene: `ping` answers `pong`.
	///
	/// The route is a `<ScriptRoute>`: its reflectable `ExchangeScript` re-derives
	/// its runtime dispatch (the `ExchangeOverload` adapter) from its `#[require]`
	/// hook on load, so it survives the round-trip (a bare `route::exchange`'s
	/// adapter does not, the scene-routing constraint a device scene authors
	/// around).
	///
	/// A scene carries only *registered* types, and a generic registers per
	/// instantiation: `<ScriptRoute>` builds the one `ExchangeScript<Value, Value, ..>`
	/// `RouterPlugin` registers. A directly spawned `ExchangeScript::<(), String>`
	/// dispatches live but is invisible to reflection, so it would leave the loaded
	/// entity with its path and no action, and the route would never join the tree.
	fn ping_scene() -> MediaBytes {
		let mut host = server_world();
		let root = host
			.spawn_template(rsx! {
				<ScriptRoute path="ping" script={r#""pong""#}/>
			})
			.unwrap()
			.flush();
		TemplateSaver::new()
			.with_entity_tree(&host, root)
			.save(&host, MediaType::Json)
			.unwrap()
	}

	/// PUT `scene` to `router`'s mount as `ping.json`, then assert its pushed
	/// `ping` route answers live from that router.
	async fn load_and_ping(
		world: &mut World,
		router: Entity,
		scene: MediaBytes,
	) {
		world
			.entity_mut(router)
			.exchange(
				Request::put("scene/ping.json")
					.with_body(scene.bytes().clone()),
			)
			.await
			.status()
			.xpect_eq(StatusCode::NO_CONTENT);
		world.flush();
		world
			.entity_mut(router)
			.exchange(Request::get("ping"))
			.await
			.unwrap_str()
			.await
			.xpect_contains("pong");
	}

	/// The device side of a scene push end to end: a host serializes a one-route
	/// scene, PUTs it to the server's scene mount, and the route it carried
	/// answers live: the server received the bytes, swapped them in via
	/// `BeetSceneRoot::load`, and now dispatches the pushed route.
	#[beet_core::test(timeout_ms = 10000)]
	async fn load_route_installs_pushed_scene() {
		let mut world = server_world();
		let router = world
			.spawn((Router::with_defaults(), SceneServer::routes()))
			.flush();
		load_and_ping(&mut world, router, ping_scene()).await;
		// the pushed route joined the router's own tree
		world
			.entity(router)
			.get::<RouteTree>()
			.unwrap()
			.find(&["ping"])
			.xpect_some();
	}

	/// A scene naming or requiring what the device does not hold is refused by
	/// name, the scene it would replace still answering.
	#[beet_core::test(timeout_ms = 10000)]
	async fn refuses_a_scene_outside_its_vocabulary() {
		let mut world = server_world();
		let router = world
			.spawn((Router::with_defaults(), SceneServer::routes()))
			.flush();
		load_and_ping(&mut world, router, ping_scene()).await;
		for (scene, reason) in [
			("<div><NoSuchWidget/></div>", "NoSuchWidget"),
			("<div {NoSuchComponent}/>", "NoSuchComponent"),
			(
				r#"<div><RequireCfg cfg="feature:no_such_feature"/></div>"#,
				"no_such_feature",
			),
			("<div", "invalid scene"),
		] {
			let response = world
				.entity_mut(router)
				.exchange(Request::put("scene/other.bsx").with_body(scene))
				.await;
			response.status().xpect_eq(StatusCode::BAD_REQUEST);
			response.text().await.unwrap().xpect_contains(reason);
			world
				.entity_mut(router)
				.exchange(Request::get("ping"))
				.await
				.unwrap_str()
				.await
				.xpect_contains("pong");
		}
	}

	/// [`SceneServerPlugin`] alone resolves a device's entry, runs the scene
	/// pushed to it and refuses one of the vocabulary it leaves out by name.
	#[beet_core::test(timeout_ms = 10000)]
	async fn serves_scenes_without_the_router_plugin() {
		let mut world = SceneServerPlugin::world();
		world.insert_resource(pkg_config!());
		BsxParser::spawn_checked(
			&mut world,
			"<HttpServer {CallOnReady}><Router {RequestLogger}><SceneServer/></Router></HttpServer>",
		)
		.unwrap();
		let router = world
			.spawn((Router::with_defaults(), SceneServer::routes()))
			.flush();
		let page = "<p>hello</p>";
		world
			.entity_mut(router)
			.exchange(Request::put("scene/page.bsx").with_body(page))
			.await
			.status()
			.xpect_eq(StatusCode::NO_CONTENT);
		world
			.query_filtered::<(), With<BeetSceneRoot>>()
			.iter(&world)
			.count()
			.xpect_eq(1);
		world
			.entity_mut(router)
			.exchange(Request::get("scene/page.bsx"))
			.await
			.unwrap_str()
			.await
			.xpect_eq(page);
		let refused = world
			.entity_mut(router)
			.exchange(Request::put("scene/tree.bsx").with_body("<Sequence/>"))
			.await;
		refused.status().xpect_eq(StatusCode::BAD_REQUEST);
		refused.text().await.unwrap().xpect_contains("Sequence");
	}

	/// A server's router is its child, so a pushed scene lands in the router's
	/// url space rather than under the root ancestor beside it, where no tree
	/// would ever dispatch it.
	#[beet_core::test(timeout_ms = 10000)]
	async fn load_lands_in_the_router_url_space() {
		let mut world = server_world();
		// stands in for the server entity, parking rather than dispatching
		let server = world.spawn_empty().id();
		let router = world
			.spawn((
				ChildOf(server),
				Router::with_defaults(),
				SceneServer::routes(),
			))
			.flush();
		load_and_ping(&mut world, router, ping_scene()).await;
	}

	/// The scene mount is a store of one document: a read answers what was
	/// pushed, a listing names it, any other name is absent, and a clear
	/// despawns the scene's routes and empties the listing.
	#[cfg(feature = "json")]
	#[beet_core::test(timeout_ms = 10000)]
	async fn the_scene_is_one_object_of_the_store_protocol() {
		let mut world = server_world();
		let router = world
			.spawn((Router::with_defaults(), SceneServer::routes()))
			.flush();
		let scene = ping_scene();
		load_and_ping(&mut world, router, scene.clone()).await;
		let mut exchange = async |request: Request| {
			world.entity_mut(router).exchange(request).await
		};
		exchange(Request::get("scene/ping.json"))
			.await
			.unwrap_str()
			.await
			.xpect_eq(scene.as_utf8().unwrap());
		exchange(Request::get("scene").with_flag("list"))
			.await
			.unwrap_str()
			.await
			.xpect_eq(r#"["ping.json"]"#);
		exchange(Request::get("scene/other.json"))
			.await
			.status()
			.xpect_eq(StatusCode::NOT_FOUND);
		exchange(Request::delete("scene").with_flag("folder"))
			.await
			.status()
			.xpect_eq(StatusCode::NO_CONTENT);
		exchange(Request::get("scene").with_flag("list"))
			.await
			.unwrap_str()
			.await
			.xpect_eq("[]");
		world.flush();
		world
			.entity_mut(router)
			.exchange(Request::get("ping"))
			.await
			.status()
			.xpect_eq(StatusCode::NOT_FOUND);
	}
}
