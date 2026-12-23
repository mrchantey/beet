//! Video, a picture's timeline exported as an mp4: each frame drawn from
//! the sampler and the raster at the video's size and rate, piped to
//! `ffmpeg`, muxed with the timeline's mix down and its cues as a subtitle
//! track ([`VideoExport`]). It runs natively, where `ffmpeg` is installed
//! ([`Ffmpeg`]), and is refused elsewhere naming what is missing.
//!
//! An export draws one frame per world access, so a world serving others is
//! never held for the length of an encode, and two exports of one document
//! by one `ffmpeg` write the same bytes, since the file carries no creation
//! time.
mod ffmpeg;
mod video_export;
pub use ffmpeg::*;
pub use video_export::*;
