#![deny(missing_docs)]
#![doc = include_str!("../README.md")]

beet_core::test_main!();

mod factory_plugin;
mod plan_goals;
mod plan_next;
mod review;
mod runner;
mod runner_session;

/// The beet_factory prelude.
pub mod prelude {
	pub use crate::factory_plugin::*;
	pub use crate::plan_goals::*;
	pub use crate::plan_next::*;
	pub use crate::review::*;
	pub use crate::runner::*;
	pub use crate::runner_session::*;
	pub(crate) use beet_core::prelude::*;
}
