//! Tweens, the live player and the baker: actions changing values over
//! time, played live on their clock or baked into a timeline.
mod timeline_baker;
mod timeline_player;
mod tween;
mod tween_field;
pub use timeline_baker::*;
pub use timeline_player::*;
pub use tween::*;
pub use tween_field::*;

#[cfg(test)]
mod test;
