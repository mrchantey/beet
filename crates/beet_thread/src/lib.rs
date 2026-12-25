#![doc = include_str!("../README.md")]

beet_core::test_main!();

#[cfg(feature = "acp")]
pub mod acp;
pub mod o11s;
mod partial;
// Every provider is a set of constructors for the streamers, two of which are over
// published types: `CompletionsStreamer` async-openai's, `MessagesStreamer` Anthropic's.
#[cfg(feature = "agent")]
mod providers;
pub mod realtime;
#[cfg(feature = "agent")]
mod speech;
mod streaming;
pub mod table;
mod tool;
mod types;
#[cfg(feature = "ui")]
pub mod ui;

pub mod prelude {
	#[cfg(feature = "acp")]
	pub use crate::acp::*;
	pub use crate::actor_id;
	pub use crate::o11s;
	pub use crate::partial::*;
	#[cfg(feature = "agent")]
	pub use crate::providers::*;
	pub use crate::realtime;
	pub use crate::realtime::AudioLevels;
	#[cfg(all(feature = "rig", not(target_arch = "wasm32")))]
	pub use crate::realtime::CallReport;
	#[cfg(feature = "agent")]
	pub use crate::realtime::MockRealtime;
	#[cfg(feature = "agent")]
	pub use crate::realtime::MockRecord;
	#[cfg(feature = "agent")]
	pub use crate::realtime::MockVoice;
	pub use crate::realtime::RealtimeConnection;
	#[cfg(feature = "action")]
	pub use crate::realtime::RealtimeStreamer;
	#[cfg(feature = "action")]
	pub use crate::realtime::Respond;
	#[cfg(all(feature = "rig", not(target_arch = "wasm32")))]
	pub use crate::realtime::SaidPost;
	#[cfg(feature = "action")]
	pub use crate::realtime::SetMuted;
	#[cfg(feature = "action")]
	pub use crate::realtime::SetVoice;
	#[cfg(all(feature = "rig", not(target_arch = "wasm32")))]
	pub use crate::realtime::SpokenCall;
	#[cfg(feature = "action")]
	pub use crate::realtime::VoiceActivity;
	#[cfg(feature = "action")]
	pub use crate::realtime::VoiceParams;
	#[cfg(feature = "action")]
	pub use crate::realtime::VoiceQuery;
	#[cfg(feature = "action")]
	pub use crate::realtime::VoiceState;
	#[cfg(feature = "agent")]
	pub use crate::speech::*;
	pub use crate::streaming::*;
	pub use crate::table::*;
	pub use crate::tool::*;
	pub use crate::types::*;
	#[cfg(feature = "ui")]
	pub use crate::ui::*;
}
