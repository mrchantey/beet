//! A terminal emulator: what a program writes to its terminal read into a cell
//! grid, the [`Buffer`] of [`Cell`]s every terminal surface is painted from,
//! and a user's keys written as the bytes the program expects.
//!
//! On a terminal surface Beet is the program and [`InputParser`] reads what
//! the terminal sends it. Here it is the terminal, so this is that module
//! turned around:
//!
//! ```mermaid
//! flowchart TD
//!     program[a program's output, live or replayed] --> feed[TerminalFeed]
//!     size[a size applied] --> feed
//!     feed -->|feed_emulators| emulator[TerminalEmulator]
//!     emulator --> screen[TerminalScreen: cells, cursor, modes]
//!     emulator -->|a query in output| reply[TerminalReply]
//!     emulator -->|a new width| rewrapped[TerminalRewrapped]
//!     keys[TerminalEvent: keys, pointer, paste, focus] -->|TerminalModes::encode| bytes[bytes for the program]
//!     screen --> bytes
//! ```
//!
//! Nothing here knows a process or a surface: whoever runs the program feeds
//! its output and writes back a [`TerminalReply`], and whoever shows the
//! screen reads [`TerminalScreen`]. The same changes give the same screen on
//! every target, however the bytes were split.
//!
//! What it holds at a moment is a [`TerminalSnapshot`], which another, in
//! another process or of a later version, takes up and reads on from.
//!
//! The grid, its modes, its history and its reflow are
//! [`alacritty_terminal`]'s, whose types stay inside this module.
//!
//! ```
//! # use beet_ui::prelude::*;
//! # use beet_core::prelude::*;
//! let mut world = TerminalEmulatorPlugin::world();
//! let emulator = world
//! 	.spawn((
//! 		TerminalEmulator::new(PtySize::new(20, 2).unwrap()),
//! 		TerminalFeed::default()
//! 			.with_change(TerminalChange::output("$ peel \x1b[31mbeets\x1b[0m")),
//! 	))
//! 	.id();
//! world.update_local();
//! let screen = world.get::<TerminalScreen>(emulator).unwrap();
//! screen.cells.render_plain().xpect_eq("$ peel beets\n");
//! screen.cursor.unwrap().position.xpect_eq(UVec2::new(12, 0));
//! ```
//!
//! [`InputParser`]: super::InputParser
//! [`Buffer`]: super::Buffer
//! [`Cell`]: super::Cell
//! [`TerminalEvent`]: super::TerminalEvent
mod emulator;
#[cfg(all(test, feature = "json"))]
mod recording;
mod terminal_feed;
mod terminal_modes;
mod terminal_palette;
mod terminal_rewrap;
mod terminal_snapshot;

pub use emulator::*;
#[cfg(all(test, feature = "json"))]
pub(crate) use recording::*;
pub use terminal_feed::*;
pub use terminal_modes::*;
pub use terminal_palette::*;
pub use terminal_rewrap::TerminalRewrap;
pub use terminal_snapshot::*;
