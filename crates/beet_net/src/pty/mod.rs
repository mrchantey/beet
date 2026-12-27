//! PTY sessions: a program a runtime runs on a pseudoterminal and keeps
//! running with nothing showing it, ie a shell.
//!
//! ```mermaid
//! flowchart TD
//!     launcher["PtyLauncher, the machine or an environment"] --> process["PtyProcess, a program on a pseudoterminal"]
//!     process --> session["PtySession, an entity of the runtime"]
//!     session --> log["PtyLog, what it printed and its sizes, numbered"]
//!     log --> reader["LogReader, at its own cursor"]
//!     log -- "PtyLog::take, which its program waits for" --> terminal["the session's own terminal"]
//!     owner["its owner"] -- "types, resizes, ends" --> session
//! ```
//!
//! - **A session is an entity**, [`PtySession`], and a child of nothing that
//!   shows it: closing every view of one ends nothing. Its key, owner,
//!   process, size and state are each a component beside it.
//! - **What it printed is a log**, [`PtyLog`], every byte and every size
//!   applied numbered in one order, so a reader leaves and comes back with
//!   nothing read twice or missed ([`CursorLog`]).
//! - **It ends with its program**, with its owner's say or with the runtime
//!   holding it, every job the program started ended with it. One to outlive
//!   the runtimes showing it is held by a runtime of its own, and each of them
//!   has a replica ([`PtySession::replicate`]): the ui crate's `pty_holder`.
//! - **What starts one is told apart from what holds it**: [`PtyLauncher`]
//!   on an entity starts every session opened beneath it, an environment's
//!   in that environment, a test's a [`ScriptedPty`] with no program at all.
//!   A [`PtyLaunch`] is what one would start, for another process to.
//!
//! The router crate's `<Shell/>` routes are how a caller opens, reads and works
//! one, and the ui crate's `pty_view` is the terminal its program runs in and
//! the element showing it.
mod pty_launch;
mod pty_log;
mod pty_process;
mod pty_read;
mod pty_session;
mod scripted_pty;
pub use pty_launch::*;
pub use pty_log::*;
pub use pty_process::*;
pub use pty_read::*;
pub use pty_session::*;
pub use scripted_pty::*;
