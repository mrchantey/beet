//! Cross-platform terminal escape sequences, painting, and control.
//!
//! - [`escape`] - raw ANSI/VT100 escape sequences
//! - [`term_style`] - real terminal colors via [`TermStyle`](term_style::TermStyle)
//! - [`terminal_ext`] - terminal size, and cursor and screen control

pub mod escape;
pub mod term_style;
// the size is on every target, the cursor and screen control writing to stdout
// is std-only inside the module
pub mod terminal_ext;

pub use term_style::*;
