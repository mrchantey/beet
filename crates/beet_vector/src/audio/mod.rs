//! Sound and words over time: a clip played as an action, the cues beside
//! whatever they caption, and one mixer for what is heard live and what is
//! mixed down.
//!
//! ## Playing
//!
//! - **`PlayAudio`** plays a wav of its package (`src`), read as the document
//!   builds, and passes when it ends, so it composes with `Sequence`,
//!   `Parallel` and every other action. Each run is a call in its timeline.
//!   Its `gain` is a value like any other, so a `Tween` of `PlayAudio.gain` is
//!   a fade of any shape, and `fade_in` and `fade_out` are sugar for two such
//!   changes, one from silence as it starts and one to silence before it
//!   ends. A run cut short, ie by a `Race`, stops its sound there and
//!   withdraws its fade out.
//! - **Live** a run plays on the [`Speaker`](beet_av::prelude::Speaker)
//!   declared at or above it, mixed with everything else playing there by a
//!   [`LiveMixer`] on its clock, which writes the sound behind the clock by a
//!   short cushion so a sound starting now is heard whole. A pause, its
//!   clock's `speed` at zero, drops what the speaker has queued. With no
//!   speaker declared a run is silent and keeps its time.
//! - **Baked** a run records its call, its gain's changes and its clip, by
//!   its place in the document ([`TimelineMedia`]), so a baked timeline is
//!   mixed down with no world.
//!
//! ## Cues
//!
//! - **`Cues`** sit beside whatever they caption, its cues timed from each
//!   call of it, so moving a clip moves its words, and they work beside any
//!   action that runs over time, so captions exist without sound. They are
//!   written inline or read from a WebVTT file (`src`) as the document
//!   builds, and read and written as WebVTT ([`Cues::parse_webvtt`],
//!   [`Cues::to_webvtt`]).
//! - **A timeline's cues** are every call's, each moved to when the call
//!   began and cut where it ended ([`Cues::of_timeline`]).
//!
//! ## Mixing
//!
//! [`AudioMixer`] answers any window of samples of every clip it holds, each
//! from when its call began, gained by a function of time. The mix down
//! ([`AudioMixer::of_timeline`], [`AudioMixer::mix_down`]) gains each by its
//! timeline's track of `PlayAudio.gain` and lasts as long as the timeline,
//! silence included, and the live mixer by what its clock's player holds for
//! that run, so what is heard and what is exported are one code path. Clips
//! are resampled to the mix's format as they are added.
//!
//! ## Rendered
//!
//! A tree's baked timeline answers `audio/wav`, its mix down
//! ([`WavRenderer`]), with `opus` `audio/ogg`, the same mix down as the Ogg
//! Opus a page plays (`OggOpusRenderer`), and `text/vtt`, its cues
//! ([`WebVttRenderer`]), so `beet render --accept=audio/wav` writes a
//! document's sound.
mod audio_mixer;
#[cfg(feature = "ui")]
mod audio_renderers;
mod cues;
mod live_mixer;
mod play_audio;
mod read_media;
mod timeline_media;
pub use audio_mixer::*;
#[cfg(feature = "ui")]
pub use audio_renderers::*;
pub use cues::*;
pub use live_mixer::*;
pub use play_audio::*;
pub use read_media::*;
pub use timeline_media::*;

#[cfg(test)]
mod test;
