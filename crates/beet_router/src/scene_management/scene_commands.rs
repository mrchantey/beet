//! The host scene-push commands: load, clear, reset, dump and run a scene on a
//! *remote* scene-server device over HTTP. Each targets a device by its `--url`
//! request param:
//!
//! ```sh
//! beet load scenes/led-script.json --url=http://device   # POST a scene file
//! beet run led-script --url=http://device                # fire a route the scene installed
//! beet dump --url=http://device                          # print the device's scene as JSON
//! beet clear --url=http://device                         # despawn the scene + reset
//! beet reset --url=http://device                         # return the hardware to rest
//! ```
//!
//! These are inert capabilities until a `main.bsx` wires them as routes (the
//! device-push side of the unified model). The receiving counterpart is
//! [`scene_server`](super::scene_server), which applies a pushed scene via
//! [`BeetSceneRoot::load`](super::BeetSceneRoot::load).

use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// Registers the scene-command reflect types so a scene carrying them round-trips:
/// the loader reconstructs each command's path/behavior from its require hooks.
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
}

/// `load <path> --url=<device>` — POST a scene file to the device's `/load`.
/// `<path>` is greedy so a slash-bearing path is captured whole, and is read
/// through the nearest ancestor [`BlobStore`] (the workspace store in dev, S3 in a
/// deployed task), never the filesystem directly, so it works on every platform.
#[action(route = "load/*scene")]
#[derive(Default, Clone, Component, Reflect)]
#[reflect(Component)]
pub async fn SceneLoad(
	target: Params<SceneTargetParams>,
	cx: ActionContext<RequestParts>,
) -> Result<Response> {
	let path = cx.input.captures().joined("scene").unwrap_or_default();
	if path.is_empty() {
		return Err(HttpError::bad_request(
			"usage: load <path-to-scene.json> --url=<device>",
		)
		.into());
	}
	let url = target.device_url()?;
	// read the scene through the nearest ancestor store (absent is an error).
	let store = cx
		.caller
		.with_state::<AncestorQuery<&BlobStore>, Result<BlobStore>>(
			|entity, stores| stores.get(entity).cloned(),
		)
		.await??;
	let media = store.get_media(&FwdPath::new(path.as_str())?).await?;
	let res = Request::with_media(format!("{url}/load"), media)
		.send()
		.await?;
	// the device may accept the upload but reject the scene (eg an unsupported
	// media type, or a tag its firmware does not register), so surface its status
	// rather than always reporting success.
	let status = res.status();
	if !status.is_success() {
		let body = res.text().await.unwrap_or_default();
		bevybail!("device rejected scene ({status}): {body}");
	}
	Response::ok_text("uploaded scene\n").xok()
}

/// `clear --url=<device>` — despawn the device's scene and reset.
#[action(route = "clear")]
#[derive(Default, Clone, Component, Reflect)]
#[reflect(Component)]
pub async fn SceneClear(target: Params<SceneTargetParams>) -> Result<Response> {
	let url = target.device_url()?;
	Request::get(format!("{url}/clear")).send().await
}

/// `reset --url=<device>` — return the device hardware to its resting state.
#[action(route = "reset")]
#[derive(Default, Clone, Component, Reflect)]
#[reflect(Component)]
pub async fn SceneReset(target: Params<SceneTargetParams>) -> Result<Response> {
	let url = target.device_url()?;
	Request::get(format!("{url}/reset")).send().await
}

/// `dump --url=<device>` — print the device's currently loaded scene as JSON.
#[action(route = "dump")]
#[derive(Default, Clone, Component, Reflect)]
#[reflect(Component)]
pub async fn SceneDump(target: Params<SceneTargetParams>) -> Result<Response> {
	let url = target.device_url()?;
	Request::get(format!("{url}/dump")).send().await
}

/// `run <route> --url=<device>` — fire an action route the device's scene
/// installed, eg `beet run led-script`. The original request (method, headers
/// and body) is forwarded with its destination rewritten to
/// `<device>/<route>`, carrying every param this command's own path does not
/// declare, in order: its `--url` stays here. Those other params are the
/// device route's, so it takes any param and a strict server passes them
/// through.
#[action(route = "run/:route")]
#[derive(Default, Clone, Component, Reflect)]
#[reflect(Component)]
pub async fn SceneRun(
	target: Params<SceneTargetParams>,
	any: AnyParams,
	cx: ActionContext<Request>,
) -> Result<Response> {
	let route = cx.input.captures().joined("route").unwrap_or_default();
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
