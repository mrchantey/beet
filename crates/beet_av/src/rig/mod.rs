//! The audio rig, as code: this workspace's virtual devices loaded around a
//! test and a probe measuring what they heard, for the rig tests of every
//! crate that speaks, listens or looks. The procedure is the `audio-rig`
//! skill's (`.agents/skills/audio-rig`).
mod audio_rig;
pub use audio_rig::*;
