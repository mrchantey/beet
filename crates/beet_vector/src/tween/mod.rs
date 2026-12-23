//! Tweens, the structure actions, the live player and the baker: actions
//! changing values and structure over time, played live on their clock or
//! baked into a timeline.
//!
//! - **One code path.** A [`Tween`] starting adds one change to the
//!   [`TimelinePlayer`] beside its [`RunClock`](beet_action::prelude::RunClock),
//!   the nearest above it, else the global entity's, and ends on that clock by
//!   a wake, never by counting frames, so a picture paused by its own clock
//!   holds still beside one that plays on.
//! - **Live** the player writes every change in effect each update.
//! - **Baked** ([`TimelineBaker`]) the clock jumps from wake to wake and the
//!   player records what it is given, each edit and call keyed by its place in
//!   the document.
//! - **Structure.** [`InsertInstance`] and [`RemoveEntity`] are recorded as
//!   one insert and one remove. An inserted instance is keyed beside its
//!   entity by its action and how many times that action has inserted before,
//!   `logo/~<id>.2` for a loop's third, so two bakes of one document key
//!   alike.
mod insert_instance;
mod remove_entity;
mod timeline_baker;
mod timeline_player;
mod tween;
mod tween_field;
pub use insert_instance::*;
pub use remove_entity::*;
pub use timeline_baker::*;
pub use timeline_player::*;
pub use tween::*;
pub use tween_field::*;

#[cfg(test)]
mod structure_test;
#[cfg(test)]
pub(crate) mod test;
