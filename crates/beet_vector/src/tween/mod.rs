//! Tweens, the structure actions, the live player and the baker: actions
//! changing values and structure over time, played live on their clock or
//! baked into a timeline.
mod insert_instance;
mod remove_entity;
mod timeline_baker;
mod timeline_player;
mod tween;
mod tween_field;
mod value_target;
pub use insert_instance::*;
pub use remove_entity::*;
pub use timeline_baker::*;
pub use timeline_player::*;
pub use tween::*;
pub use tween_field::*;
pub use value_target::*;

#[cfg(test)]
mod structure_test;
#[cfg(test)]
mod test;
