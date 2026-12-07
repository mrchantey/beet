#![cfg_attr(not(feature = "std"), no_std)]
#![deny(missing_docs)]
#![doc = include_str!("../README.md")]
extern crate alloc;

beet_core::test_main!();

#[cfg(all(
	feature = "action",
	feature = "resample",
	feature = "echo",
	feature = "opus",
	not(target_arch = "wasm32")
))]
mod action;
mod av_plugin;
mod backend;
mod device;
mod process;
#[cfg(all(feature = "rig", not(target_arch = "wasm32")))]
mod rig;
pub mod signal_ext;
mod speech;

/// The beet_av prelude.
pub mod prelude {
	#[cfg(all(
		feature = "action",
		feature = "resample",
		feature = "echo",
		feature = "opus",
		not(target_arch = "wasm32")
	))]
	pub use crate::action::*;
	pub use crate::av_plugin::*;
	#[cfg(any(
		all(feature = "media_devices", target_arch = "wasm32"),
		all(
			any(feature = "cpal", feature = "camera"),
			not(target_arch = "wasm32")
		)
	))]
	pub use crate::backend::*;
	pub use crate::device::*;
	// beet's own seam traits, named over bevy's same-named audio types, which
	// the core prelude carries under a windowed build
	pub use crate::device::AudioSink;
	pub use crate::device::AudioSource;
	pub use crate::process::*;
	#[cfg(all(feature = "rig", not(target_arch = "wasm32")))]
	pub use crate::rig::*;
	pub use crate::signal_ext;
	pub use crate::speech::*;
	pub(crate) use beet_core::prelude::*;
}
