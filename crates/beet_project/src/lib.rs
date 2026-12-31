#![deny(missing_docs)]
#![doc = include_str!("../README.md")]

beet_core::test_main!();

mod board_view;
mod issue;
mod issue_board;
mod issue_card;
mod issue_check;
mod issue_fault;
mod issue_reader;
mod issue_tree;
mod project_plugin;

/// The beet_project prelude.
pub mod prelude {
	pub use crate::board_view::*;
	pub use crate::issue::*;
	pub use crate::issue_board::*;
	pub use crate::issue_card::*;
	pub use crate::issue_fault::*;
	pub use crate::issue_reader::*;
	pub use crate::issue_tree::*;
	pub use crate::project_plugin::*;
	pub(crate) use beet_core::prelude::*;
}
