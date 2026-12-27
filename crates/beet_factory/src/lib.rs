#![deny(missing_docs)]
#![doc = include_str!("../README.md")]

beet_core::test_main!();

mod call;
mod decision;
mod factory_plugin;
mod goal;
mod goal_board;
mod live_state;
mod plan_goals;
mod plan_next;
mod review;
mod review_feed;
mod review_form;
mod runner;
mod runner_session;
mod session_list;
#[cfg(test)]
mod session_test;

/// The beet_factory prelude.
pub mod prelude {
	pub use crate::call::*;
	pub use crate::decision::*;
	pub use crate::factory_plugin::*;
	pub use crate::goal::*;
	pub use crate::goal_board::*;
	pub use crate::live_state::*;
	pub use crate::plan_goals::*;
	pub use crate::plan_next::*;
	pub use crate::review::*;
	pub use crate::review_feed::*;
	pub use crate::review_form::*;
	pub use crate::runner::*;
	pub use crate::runner_session::*;
	pub use crate::session_list::*;
	pub(crate) use beet_core::prelude::*;
}
