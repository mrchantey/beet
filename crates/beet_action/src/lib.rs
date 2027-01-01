// #![deny(missing_docs)]
#![doc = include_str!("../README.md")]
#![cfg_attr(not(feature = "std"), no_std)]
extern crate alloc;
// the macros name this crate `beet_action`, here as anywhere
extern crate self as beet_action;

beet_core::test_main!();

mod action_plugin;
mod actions;
mod control_flow;
mod scripting;

/// Exports the most commonly used items.
pub mod prelude {
	// Pass and Fail are top level variant exports, like `Ok`, `Err`
	pub const FAIL: Outcome<(), ()> = crate::control_flow::Outcome::FAIL;
	pub const PASS: Outcome<(), ()> = crate::control_flow::Outcome::PASS;
	pub use crate::action_plugin::*;
	pub use crate::actions::*;
	pub use crate::control_flow::Outcome::Fail;
	pub use crate::control_flow::Outcome::Pass;
	pub use crate::control_flow::*;
	pub use crate::scripting::*;
}

/// Re-exported third-party crates, so downstream consumers (eg `no_std`
/// embedded targets) can reach the [`rquickjs`] engine through beet rather than
/// declaring their own pinned dependency.
#[allow(unused)]
pub mod exports {
	#[cfg(feature = "quickjs")]
	pub use rquickjs;
}
