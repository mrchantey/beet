#![cfg_attr(not(feature = "std"), no_std)]
#![deny(missing_docs)]
#![doc = include_str!("../README.md")]
extern crate alloc;

beet_core::test_main!();

#[cfg(feature = "animated_svg")]
mod animated_svg;
#[cfg(feature = "audio")]
mod audio;
#[cfg(feature = "chart")]
mod chart;
#[cfg(feature = "raster")]
mod frame;
#[cfg(feature = "graph")]
mod graph;
#[cfg(feature = "static_player")]
mod player;
#[cfg(feature = "ui")]
mod shape;
mod svg;
mod timeline;
#[cfg(feature = "action")]
mod tween;
mod vector_plugin;
#[cfg(all(feature = "video", not(target_arch = "wasm32")))]
mod video;

/// The beet_vector prelude.
pub mod prelude {
	#[cfg(feature = "animated_svg")]
	pub use crate::animated_svg::*;
	#[cfg(feature = "audio")]
	pub use crate::audio::*;
	#[cfg(feature = "chart")]
	pub use crate::chart::*;
	#[cfg(feature = "raster")]
	pub use crate::frame::*;
	#[cfg(feature = "graph")]
	pub use crate::graph::*;
	#[cfg(feature = "static_player")]
	pub use crate::player::*;
	#[cfg(feature = "ui")]
	pub use crate::shape::*;
	pub use crate::svg::PathData;
	pub use crate::svg::SvgValue;
	pub use crate::timeline::*;
	#[cfg(feature = "action")]
	pub use crate::tween::*;
	pub use crate::vector_plugin::*;
	#[cfg(all(feature = "video", not(target_arch = "wasm32")))]
	pub use crate::video::*;
	pub(crate) use beet_core::prelude::*;
	pub(crate) use beet_scene::prelude::*;
	#[cfg(feature = "ui")]
	pub(crate) use beet_ui::prelude::*;
}
