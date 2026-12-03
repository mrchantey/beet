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
