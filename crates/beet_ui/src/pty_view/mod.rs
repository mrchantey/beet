//! A [`PtySession`] on a page: the terminal its program runs in, and
//! [`PtyView`], the element showing it.
//!
//! ```mermaid
//! flowchart TD
//!     log["PtyLog, all the program printed"] -->|every update, whatever shows it| emulator["TerminalEmulator, on the session"]
//!     emulator -->|one answer to a query| program["the session's program"]
//!     emulator --> grid["CellGrid, the session's as a Subject"]
//!     grid --> view["PtyView, on any surface"]
//!     emulator -->|its history, a selection| view
//!     lease["the view holding the lease"] -->|keys, pointer, pastes, size| program
//! ```
//!
//! # The PTY session is the terminal
//!
//! [`PtyViewPlugin`] gives every PTY session of its runtime an emulator and makes
//! it a [`Subject`] named by its [`PtySessionKey`], whether or not a view is
//! ever opened. The emulator alone answers what the program asks its
//! terminal, as it reads the question, so with no view open a program is
//! answered all the same, and with two each question still has one answer. A
//! program printing faster than its terminal reads waits, as at any terminal.
//!
//! A session is a [`PrivateSubject`]: only its owner sees it. A page names one
//! by its key, the document this comes from given the key by its url:
//!
//! ```bsx
//! <StringField name="key"/>
//! <PtyView bx:token:height=ViewportHeight(100) {View{subject:$prop:key}}/>
//! ```
//!
//! The height is what the program's rows follow. Without one the view is as
//! tall as the screen it shows, which then keeps the rows it has.
//!
//! # What is a view's own
//!
//! The view holding the lease types to the program and gives it its size, the
//! only view giving it one while none does, see the [`View`] docs. What a view
//! does that no other sees is in its [`PtyViewState`]:
//!
//! - **Its place in the history.** The wheel scrolls it, and in the view
//!   holding the lease `Shift` with `PageUp`, `PageDown`, `Home` and `End`
//!   ([`PtyScrollIntents`], which a rule may bind to other keys).
//!   Scrolled back it stays on the rows it shows while the program prints on,
//!   and typing returns it to the present. The wheel is the program's
//!   instead where it reads the pointer or covers the screen, ie a pager.
//! - **Its selection.** A drag selects, and letting go copies what is selected
//!   to the surface's clipboard, a terminal's client's or a window's machine's.
//!   A panel has none, and what is selected there is only shown. With the program reading
//!   the pointer, `Shift` selects regardless.
//!
//! A PTY session's terminal keeps the last 10,000 rows
//! ([`TerminalEmulator::DEFAULT_HISTORY`]), apart from the bytes its
//! [`PtyLog`] keeps for whoever reads those. A view opened after rows nobody
//! saw left it, or scrolled back to rows as they do, is told which
//! ([`PtyRowsGone`]) and shows the present.
//!
//! # Where it is held
//!
//! The session may be this runtime's or a replica of one another process holds
//! ([`PtyReplica`](crate::prelude::PtyReplica)), and a view shows both alike.
//! A replica's terminal answers nothing, the holder's having answered already.
//!
//! # When its program ends
//!
//! The PTY session stays for a while with its last screen and how it ended, and
//! `Enter` in the view holding the lease removes it ([`RemoveEnded`]), after which the view shows
//! its own children, as of any subject gone.
//!
//! [`PtyLog`]: beet_net::prelude::PtyLog
//! [`PtySession`]: beet_net::prelude::PtySession
//! [`TerminalEmulator::DEFAULT_HISTORY`]: crate::prelude::TerminalEmulator::DEFAULT_HISTORY
//! [`PtySessionKey`]: beet_net::prelude::PtySessionKey
//! [`Subject`]: crate::prelude::Subject
//! [`PrivateSubject`]: crate::prelude::PrivateSubject
//! [`View`]: crate::prelude::View
pub(crate) mod pty_terminal;
mod pty_view;
mod pty_view_input;
pub use pty_view_input::*;
mod pty_view_plugin;
#[cfg(all(test, feature = "tui", feature = "pixel"))]
mod test;
pub use pty_view::*;
pub use pty_view_plugin::*;
