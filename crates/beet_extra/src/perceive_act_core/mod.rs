//! Shared perceive-act types the agent and every head/body client use in common.
//!
//! Split out of the `thread`-gated `perceive_act` module (the native agent, which pulls
//! `beet_thread`) so the wasm browser head ([`perceive_act_web`](crate::perceive_act_web))
//! reuses the same wire types and client primitives without dragging the native LLM in.
//! Rides only `json` + the socket core + `beet_action`/`beet_router` + `beet_av`, all of
//! which both the `thread` and `perceive_act_web` feature sets provide. The head
//! capabilities live here too, `take-photo` from a `beet_av` camera and `speak-text`
//! through a `beet_av` synthesizer, so every head serves the same two actions and
//! differs only by the camera it names and the voice it declares.
mod tools;
pub use tools::*;
mod client;
pub use client::*;
mod show_image;
pub use show_image::*;
mod speak_text;
pub use speak_text::*;
mod take_photo;
pub use take_photo::*;

use beet_core::prelude::*;

/// Registers the shared perceive-act types ([`TakePhoto`], [`SpeakText`],
/// [`ShowImage`], [`DisplayedImage`], [`WhoAmI`], [`ClientRole`]) and `beet_av`'s
/// declarations, so a head declares its voice. Added idempotently by both
/// `PerceiveActPlugin` (the agent) and `PerceiveActWebPlugin` (the browser head), so
/// whichever is present registers the common types once.
#[derive(Default)]
pub struct PerceiveActCorePlugin;

impl Plugin for PerceiveActCorePlugin {
	fn build(&self, app: &mut App) {
		app.install_types::<beet_av::prelude::AvPlugin>()
			.register_type::<TakePhoto>()
			.register_type::<SpeakText>()
			.register_type::<ShowImage>()
			.register_type::<DisplayedImage>()
			.register_type::<ClientRole>()
			.register_type::<WhoAmI>();
	}
}

/// Run `func`'s future in a local task on `caller` and await its result: a
/// `beet_av` device future (a camera's still, a synthesizer's line) is local,
/// and an action's own future must be `Send` wherever `bevy_multithreaded`
/// makes `MaybeSend` `Send`, so the device work never crosses one of its await
/// points.
pub(crate) async fn on_local_task<Out, Func, Fut>(
	caller: &AsyncEntity,
	func: Func,
) -> Result<Out>
where
	Out: 'static + Send,
	Func: 'static + Send + FnOnce(AsyncEntity) -> Fut,
	Fut: 'static + Future<Output = Result<Out>>,
{
	let (send, recv) = OnceValue::oneshot();
	caller
		.run_async_local(move |entity: AsyncEntity| async move {
			send.signal(func(entity).await);
		})
		.await?;
	recv.wait().await
}
