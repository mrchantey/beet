//! The host scene-push commands: load, clear, reset, dump and run a scene on a
//! *remote* scene-server device over HTTP. A device's scene is one object of
//! beet's store protocol, so `load`, `dump` and `clear` are a write, a read and
//! a removal through an [`HttpStore`] on its scene mount. Each targets a
//! device by its `--url` request param:
//!
//! ```sh
//! beet load scenes/led-script.json --url=http://device   # POST a scene file
//! beet run led-script --url=http://device                # fire a route the scene installed
//! beet dump --url=http://device                          # print the scene the device runs
//! beet clear --url=http://device                         # despawn the scene + reset
//! beet reset --url=http://device                         # return the hardware to rest
//! ```
//!
//! These are inert capabilities until a `main.bsx` wires them as routes (the
//! device-push side of the unified model). The receiving counterpart is
//! [`SceneStore`](super::SceneStore), which applies a pushed scene via
//! [`BeetSceneRoot::load`](super::BeetSceneRoot::load).

use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// Registers the scene-command reflect types so a scene carrying them round-trips:
/// the loader reconstructs each command's behavior from its require hooks.
pub struct SceneCommandsPlugin;

impl Plugin for SceneCommandsPlugin {
	fn build(&self, app: &mut App) {
		app.register_type::<SceneLoad>()
			.register_type::<SceneClear>()
			.register_type::<SceneReset>()
			.register_type::<SceneDump>()
			.register_type::<SceneRun>();
	}
}

/// The params every scene-push command shares, surfaced in `--help`.
#[derive(Reflect)]
struct SceneTargetParams {
	/// The device to drive, eg `--url=http://device`.
	url: Option<SmolStr>,
}

impl SceneTargetParams {
	/// The device URL a command targets, its `--url` param. Errors when unset,
	/// since these commands only drive a remote device.
	fn device_url(&self) -> Result<SmolStr> {
		self.url
			.clone()
			.ok_or_else(|| bevyhow!("a device `--url` is required"))
	}

	/// The device's scene mount as a store.
	fn scene_store(&self) -> Result<BlobStore> {
		let url = self.device_url()?;
		BlobStore::new(HttpStore::new(format!("{url}/{}", SceneServer::MOUNT)))
			.xok()
	}
}

/// `load <path> --url=<device>` — write a scene document to the device's scene
/// mount under its file name, which loads it there. `<path>` is greedy so a
/// slash-bearing path is captured whole, and is read through the nearest
/// ancestor [`BlobStore`] (the workspace store in dev, S3 in a deployed task),
/// never the filesystem directly, so it works on every platform.
#[action(exchange)]
#[derive(Default, Clone, Component, Reflect)]
#[reflect(Component)]
pub async fn SceneLoad(
	/// The scene document, a path in the nearest store, ie `scenes/led.json`.
	#[param(path, rest)]
	scene: FwdPath,
	target: Params<SceneTargetParams>,
	cx: ActionContext<RequestParts>,
) -> Result<Response> {
	let device = target.scene_store()?;
	// read the scene through the nearest ancestor store (absent is an error).
	let store = cx
		.caller
		.with_state::<AncestorQuery<&BlobStore>, Result<BlobStore>>(
			|entity, stores| stores.get(entity).cloned(),
		)
		.await??;
	let bytes = store.get(&scene).await?;
	let name = FwdPath::new(scene.file_name().unwrap_or("scene"))?;
	// the device may accept the upload but reject the scene (eg an unsupported
	// media type, or a tag its firmware does not register), which its answer
	// carries
	device
		.insert(&name, bytes)
		.await
		.map_err(|err| bevyhow!("device rejected scene: {err}"))?;
	Response::ok_text(format!("loaded {name}\n")).xok()
}

/// `clear --url=<device>` — remove the device's scene, which despawns it and
/// resets the hardware.
#[action(exchange)]
#[derive(Default, Clone, Component, Reflect)]
#[reflect(Component)]
pub async fn SceneClear(target: Params<SceneTargetParams>) -> Result<Response> {
	target
		.scene_store()?
		.remove_folder(&FwdPath::default())
		.await?;
	Response::ok_text("scene cleared\n").xok()
}

/// `reset --url=<device>` — return the device hardware to its resting state.
#[action(exchange)]
#[derive(Default, Clone, Component, Reflect)]
#[reflect(Component)]
pub async fn SceneReset(target: Params<SceneTargetParams>) -> Result<Response> {
	let url = target.device_url()?;
	Request::get(format!("{url}/reset")).send().await
}

/// `dump --url=<device>` — print the scene document the device runs, as it
/// was pushed.
#[action(exchange)]
#[derive(Default, Clone, Component, Reflect)]
#[reflect(Component)]
pub async fn SceneDump(target: Params<SceneTargetParams>) -> Result<Response> {
	let device = target.scene_store()?;
	match device.list().await?.into_iter().next() {
		Some(name) => Response::ok().with_media(device.get_media(&name).await?),
		None => Response::ok_text("no scene loaded\n"),
	}
	.xok()
}

/// `run <route> --url=<device>` — fire an action route the device's scene
/// installed, eg `beet run led-script`. The original request (method, headers
/// and body) is forwarded with its destination rewritten to
/// `<device>/<route>`, carrying every param this command's own path does not
/// declare, in order: its `--url` stays here. Those other params are the
/// device route's, so it takes any param and a strict server passes them
/// through.
#[action]
#[derive(Default, Clone, Component, Reflect)]
#[reflect(Component)]
pub async fn SceneRun(
	/// The device's route, ie `led-script` or `drive/forward`.
	#[param(path, rest)]
	route: SmolStr,
	target: Params<SceneTargetParams>,
	any: AnyParams,
	cx: ActionContext<Request>,
) -> Result<Response> {
	let url = target.device_url()?;
	let target = Url::coerce(format!("{url}/{route}"));
	let pattern = cx
		.caller
		.with_state::<ParamsQuery, _>(|entity, query| query.of(entity))
		.await??;
	let (mut parts, body) = cx.input.into_parts();
	// redirect the request onto the device, carrying only the device's params
	*parts.url_mut() = parts.url().forward(&target);
	*parts.params_mut() = any.undeclared(&pattern);
	Request::from_parts(parts, body).send().await
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	/// A device's route of several segments is forwarded whole, with every
	/// param but the command's own.
	#[beet_core::test]
	async fn runs_a_nested_route() {
		let device = HttpServer::spawn_test(exchange_ext::handler(|cx| {
			Response::ok_text(cx.input.url().to_string())
		}))
		.await;
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		world
			.spawn((Router, children![route::new("run", SceneRun)]))
			.exchange(Request::from_cli_str(&format!(
				"run drive/forward --url={device} --speed=2"
			)))
			.await
			.unwrap_str()
			.await
			.xpect_ends_with("/drive/forward?speed=2");
	}
}
