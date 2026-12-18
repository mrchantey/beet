//! The device seam: a microphone, a speaker or a camera by name, as a
//! handle over a stream of frames, whichever backend opened it. The rings a device
//! callback copies through, and the handles over them, are the `ring`
//! feature's.
mod audio_frame;
mod audio_input;
mod audio_output;
mod av_backend;
#[cfg(feature = "std")]
mod held_camera;
#[cfg(feature = "std")]
mod held_speaker;
mod peak_meter;
#[cfg(feature = "ring")]
mod ring_handles;
#[cfg(feature = "ring")]
mod sample_ring;
mod video_frame;
mod video_input;
pub use audio_frame::*;
pub use audio_input::*;
pub use audio_output::*;
pub use av_backend::*;
#[cfg(feature = "std")]
pub use held_camera::*;
#[cfg(feature = "std")]
pub use held_speaker::*;
pub use peak_meter::*;
#[cfg(feature = "ring")]
pub use ring_handles::*;
#[cfg(feature = "ring")]
pub use sample_ring::*;
pub use video_frame::*;
pub use video_input::*;
