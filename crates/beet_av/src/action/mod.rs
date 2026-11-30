//! This crate's actions, so a document can drive its devices.
#[cfg(all(
	feature = "resample",
	feature = "echo",
	feature = "opus",
	not(target_arch = "wasm32")
))]
mod audio_loopback;
mod av_plugin;
#[cfg(all(
	feature = "resample",
	feature = "echo",
	feature = "opus",
	not(target_arch = "wasm32")
))]
pub use audio_loopback::*;
pub use av_plugin::*;
