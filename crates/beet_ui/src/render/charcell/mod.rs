//! A terminal's surfaces: the laid-out tree painted into character cells
//! ([`DoubleBuffer`], [`FlexBuffer`]) and, under `tui`, a live terminal's
//! input, hit testing and output.
//!
//! Layout is the shared engine's ([`super::layout`]); this module paints
//! each node's background, border, text and scrollbar into cells in the
//! engine's stacking order.
//!
//! Under `terminal_emulator` the terminal is Beet's own: [`TerminalEmulator`] reads a
//! program's output into the same cells.
// the metrics, contexts and layout every surface shares
use super::layout::*;
use super::surface::*;
mod backend;
mod buffer;
mod cell_drawing;
mod charcell_view;
#[cfg(feature = "tui")]
mod clipboard;
#[cfg(feature = "tui")]
mod disclosure;
mod double_buffer;
mod flex_buffer;
#[cfg(feature = "tui")]
mod hit_test;
#[cfg(feature = "tui")]
mod input;
#[cfg(feature = "tui")]
mod input_bridge;
// the `KittyImage` data is platform-neutral (measure/paint read it); the
// attach/emission systems inside are `tui`-gated.
mod kitty;
pub use kitty::*;
mod paint;
mod paint_text;
mod plugin;
mod renderer;
#[cfg(feature = "tui")]
mod scrollbar_hit_test;
#[cfg(feature = "tui")]
pub use scrollbar_hit_test::*;
#[cfg(feature = "tui")]
mod select;
#[cfg(feature = "tui")]
pub use select::*;
#[cfg(feature = "tui")]
mod terminal;
#[cfg(feature = "terminal_emulator")]
mod terminal_emulator;
#[cfg(any(feature = "tui", feature = "terminal_emulator"))]
mod terminal_event;
/// In-process test harness for the live TUI, reused by the interaction tasks.
#[cfg(all(test, feature = "tui"))]
pub(crate) mod test_host;
#[cfg(feature = "tui")]
mod title;

pub use backend::*;
pub use buffer::*;
pub use cell_drawing::*;
pub use charcell_view::*;
#[cfg(feature = "tui")]
pub use clipboard::*;
// crate-internal: the aria-controls observer
#[cfg(feature = "tui")]
pub(crate) use disclosure::*;
pub use double_buffer::*;
pub use flex_buffer::*;
#[cfg(feature = "tui")]
pub use hit_test::*;
#[cfg(feature = "tui")]
pub use input::*;
#[cfg(feature = "tui")]
pub(crate) use input_bridge::*;
pub(crate) use paint::*;
pub(self) use paint_text::*;
pub use plugin::*;
#[cfg(feature = "tui")]
pub use terminal::*;
#[cfg(feature = "terminal_emulator")]
pub use terminal_emulator::*;
#[cfg(any(feature = "tui", feature = "terminal_emulator"))]
pub use terminal_event::*;
#[cfg(feature = "tui")]
pub(crate) use title::*;
