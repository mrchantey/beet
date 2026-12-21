mod behavior_children;
pub use behavior_children::*;
mod bypass_errors;
mod call_trace;
pub use call_trace::*;
mod fallback;
mod run_on;
mod run_on_ready;
pub use bypass_errors::*;
pub use fallback::*;
pub use run_on::*;
pub use run_on_ready::*;
mod highest_score;
pub use highest_score::*;
mod parallel;
pub use parallel::*;
mod race;
pub use race::*;
mod score;
pub use score::*;
mod repeat;
pub use repeat::*;
mod run_group;
pub use run_group::*;
mod run_clock;
pub use run_clock::*;
mod running;
pub use running::*;
mod running_set;
pub use running_set::*;
mod sequence;
pub use sequence::*;

use beet_core::prelude::*;

/// A control flow return type that can be used to implement
/// fallback/sequence, if/else,
/// switch, and other control flow structures.
///
/// Outcome payloads default to `()` and variants are exposed at the crate level:
/// ```rust
/// # use beet_action::prelude::*;
///
/// fn short() -> Outcome {
/// 	Pass(())
/// }
/// // is the same as
/// fn explicit() -> Outcome<(),()> {
/// 	Outcome::Pass(())
/// }
/// ```
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Reflect)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum Outcome<P = (), F = ()> {
	Pass(P),
	Fail(F),
}

impl Outcome<(), ()> {
	pub const FAIL: Self = Self::Fail(());
	pub const PASS: Self = Self::Pass(());
}

impl<Pass, Fail> Default for Outcome<Pass, Fail>
where
	Pass: Default,
{
	fn default() -> Self { Self::Pass(default()) }
}
