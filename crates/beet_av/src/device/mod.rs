//! The device seam: a microphone or a speaker by name, as a handle over a
//! stream of frames, whichever backend opened it.
mod audio_frame;
mod audio_input;
mod audio_output;
mod av_backend;
mod sample_ring;
pub use audio_frame::*;
pub use audio_input::*;
pub use audio_output::*;
pub use av_backend::*;
pub use sample_ring::*;
