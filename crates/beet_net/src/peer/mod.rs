//! A WebRTC peer, native only: [`RtcPeer`], one send track carrying encoded
//! audio and one data channel, run on webrtc-rs's smol runtime, so no tokio.
//! No devices and no provider: what plays into the track and what the
//! channel carries are the owner's, ie `beet_thread`'s realtime connection
//! joining it to `beet_av`'s microphone and speaker.
mod rtc_peer;
pub use rtc_peer::*;
