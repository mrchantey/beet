//! Wires the perceive-act tools into the `beet` binary.
use super::*;
use crate::beet::prelude::*;
use beet_core::prelude::*;

/// Adds the agent-thread runtime + chat UI and the capability-binding glue, and
/// registers the perceive-act tools and their state, so a `examples/perceive_act/*.bsx`
/// scene runs and its `{TakePhoto}`, `{RespondMultiModal}`, `{SpeakText}`,
/// `{LogDriveForDuration}` and `{ShowImage}` spreads resolve from markup, and the camera
/// turn rotates scenes via `{SceneRotation}` on the router.
pub struct PerceiveActPlugin;

impl Plugin for PerceiveActPlugin {
	fn build(&self, app: &mut App) {
		app.install_types::<(
				ThreadPlugin,
				ThreadUiPlugin,
				PerceiveActCorePlugin,
			)>()
			.add_plugins(CapabilityBindingPlugin)
			.init_resource::<FastRandom>()
			.register_type::<PostPhoto>()
			.register_type::<RespondMultiModal>()
			.register_type::<LogDriveForDuration>()
			.register_type::<DriveForDuration>()
			// scene rotation: config + state components, and the image-options sync.
			.register_type::<RotateScene>()
			.register_type::<SceneRotation>()
			.register_type::<SceneCatalog>()
			.register_type::<ActiveScene>()
			.register_type::<SceneImage>()
			.register_type::<SceneOrder>()
			.register_type::<ScenePrompt>()
			.add_systems(Update, sync_image_options)
			.install_types::<(
				MockHead,
				MockBody,
				RobotStreamer,
			)>();
		// the wgpu render body (v2): the driven fox and its `drive` handler, so
		// `<WgpuBody/>` resolves once the render stack is linked.
		#[cfg(feature = "bevy_default")]
		app.register_type::<DriveFox>().install_types::<WgpuBody>();
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// The shared agent boots its socket server once ready and runs its
	/// thread, a photo taken: its model mocked, its port the OS's, its store
	/// the photo fixtures, so nothing dials out and nothing collides. Native,
	/// as the only socket server backend is.
	#[cfg(not(target_arch = "wasm32"))]
	#[beet_core::test]
	async fn agent_boots_its_socket_server() {
		use beet_net::prelude::*;
		use beet_net::sockets::SocketServer;
		use beet_net::sockets::SocketServerPlugin;
		use beet_scene::prelude::*;

		let mut app = App::new();
		// the socket server plugin is the binary's, added beside these by the
		// facade's `BeetPlugins`
		app.add_plugins((
			MinimalPlugins,
			ScenePlugin,
			SocketServerPlugin,
			PerceiveActPlugin,
		));
		let source =
			include_str!("../../../../examples/perceive_act/agent.bsx")
				.replace(
					"RobotStreamer{effort:ReasoningEffort::None}",
					"RobotStreamer{effort:ReasoningEffort::None, mock:true}",
				)
				.replace(
					"<SocketServer {(",
					"<SocketServer {(SocketServer{port:None}, ",
				);
		let root = BsxParser::spawn(app.world_mut(), &source).unwrap();
		app.world_mut()
			.entity_mut(root)
			.insert(TakePhoto::fixture_store(1).await);
		app_ext::update_until(&mut app, move |world| {
			world
				.query_filtered::<(), (With<SocketServer>, With<Running<Response>>)>(
				)
				.iter(world)
				.count() == 1
				&& world
					.get_resource::<CycleClock>()
					.is_some_and(|clock| clock.cycle > 0)
		})
		.await
		.xpect_true();
		app.world_mut()
			.query_once::<&MockPostStreamer>()
			.len()
			.xpect_eq(1);
		app.world_mut().entity_mut(root).despawn();
	}

	/// Each tool's route, reflected input and doc description resolve to a
	/// `ToolDefinition` the agent can offer the model. Network-free: it never streams.
	#[beet_core::test]
	fn tools_resolve_to_definitions() {
		use beet_router::prelude::*;

		let mut app = App::new();
		app.add_plugins(MinimalPlugins)
			.install_types::<ThreadPlugin>();
		app.world_mut().spawn(children![
			route::new("respond-multi-modal", RespondMultiModal::default()),
			route::new("speak-text", SpeakText::default()),
			route::new("drive", LogDriveForDuration),
			route::new("show-image", ShowImage)
		]);
		app.world_mut().flush();
		app.world_mut()
			.run_system_once(|tools: Query<(), With<ToolDefinition>>| {
				tools.iter().count()
			})
			.unwrap()
			.xpect_eq(4);
	}
}
