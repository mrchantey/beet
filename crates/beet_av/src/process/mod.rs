//! The processing between a device and a wire: resampling, echo
//! cancellation, the Opus codec, and the capture and playout stages built
//! from them. Opus builds libopus, so it and every stage needing it are
//! native only.
use beet_core::prelude::cfg_if;

mod reorder_buffer;
pub use reorder_buffer::*;
#[cfg(feature = "resample")]
mod resampler;
#[cfg(feature = "resample")]
pub use resampler::*;
#[cfg(feature = "echo")]
mod echo_canceller;
#[cfg(feature = "echo")]
pub use echo_canceller::*;

cfg_if! {
	if #[cfg(all(feature = "opus", not(target_arch = "wasm32")))] {
		mod opus_codec;
		pub use opus_codec::*;
		#[cfg(feature = "resample")]
		mod playout;
		#[cfg(feature = "resample")]
		pub use playout::*;
		#[cfg(all(feature = "resample", feature = "echo"))]
		mod capture_worker;
		#[cfg(all(feature = "resample", feature = "echo"))]
		pub use capture_worker::*;
		#[cfg(all(feature = "resample", feature = "echo"))]
		mod loopback;
		#[cfg(all(feature = "resample", feature = "echo"))]
		pub use loopback::*;
		#[cfg(all(feature = "resample", feature = "echo"))]
		mod voice_thread;
		#[cfg(all(feature = "resample", feature = "echo"))]
		pub use voice_thread::*;
	}
}
