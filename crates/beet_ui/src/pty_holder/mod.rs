//! PTY sessions kept by a runtime of their own, so each outlives the runtimes
//! showing it.
//!
//! ```mermaid
//! flowchart TD
//!     holder["PtyHolder, --server=holder: each PtySession, its program, log and terminal"]
//!     holder -->|"a terminal, then each entry of its log"| first["a runtime: a PtyReplica of each"]
//!     holder --> second["another of the same person's, or a browser's tab"]
//!     first -->|"typed bytes, the lease, a size, an end"| holder
//!     first --> view["PtyView, and the routes of a Shell"]
//! ```
//!
//! - **The holder has the session**, a [`PtySession`] like any other: its
//!   program, its log and the one terminal answering the program. A runtime's
//!   crash, restart or upgrade is a hung up connection to it.
//! - **A runtime has a replica**, a [`PtySession`] to all that reads one: a
//!   view, a route and a lease know no difference. It is made of the
//!   terminal as it stood at one entry of the log ([`HeldTerminal`]) and each
//!   entry after, so its terminal shows what the holder's does and answers the
//!   program nothing.
//! - **One view types**, whichever runtime it is in: a lease taken is taken in
//!   the holder too, by a view standing for the runtime, and lost wherever it
//!   was held before. A runtime whose view does not hold it is told that
//!   another's does ([`LeaseElsewhere`]). What a view types says which take of
//!   the lease it was typed by, and is refused once another has it.
//! - **The same view sizes it**, and while none types, the only one showing it
//!   wherever that is: each runtime says what its own has room for
//!   ([`RemoteViewRoom`]), and where two do nobody's is taken.
//! - **A connection cut is taken up again** where it was: the entries since, or
//!   the terminal as it stands where they are no longer kept, the lease where
//!   nobody took it meanwhile and each size or end not answered yet. What was
//!   being typed is told as not known, since typing it again may type it twice.
//! - **A session is its owner's in the holder as well.** A runtime says who it
//!   asks for, having proved them, and the socket admits the machine's person
//!   alone.
//!
//! # What carries it
//!
//! The messages ([`PtySessionAsk`], [`AttachedEvent`], [`AttachedOp`]) are lines of JSON
//! over a [`PtySessionConnection`], which anything carrying text both ways carries:
//! a unix socket between two runtimes of a machine ([`PtySessionDial::unix`]), a
//! websocket to a browser's tab ([`PtySessionDial::web_socket`]), or a pair of
//! channels. A [`ReplicaFeed`] over any of them needs the `pty_replica` feature
//! alone, on every target. The holder and its socket are `pty_holder`'s, on
//! unix.
//!
//! # Beyond the machine
//!
//! A tab reaches the runtime that served it, never a holder: a
//! [`PtySessionServer`] answers the one caller its connection proved
//! ([`SocketProof`]) about their sessions in that runtime's world, its own or
//! replicas of a holder's alike, and believes nothing it is told of who asks.
//!
//! - **A proof holds for a while.** The runtime asks for another over the same
//!   connection before the bound it was given
//!   ([`ProvedSocket::with_renewal`]), and hangs up where none comes that
//!   holds.
//! - **A network goes without a word**, so each end says that it is here, and
//!   the tab dials again until it is refused, its replica saying so meanwhile
//!   ([`PtyReplicaCut`]). A refusal is one that would be told again, ie a proof
//!   that does not hold. What may pass, ie the caller's PDS out of reach, is
//!   not one, and is what [`PtySessionLink::ready`] says it waits on.
//!
//! # Starting and stopping one
//!
//! [`PtyHolderLink::open`] starts a holder where there is none, the same binary in
//! a process session of its own with nothing of the runtime's left to it but its
//! environment. That one stops once it holds none. A holder a service keeps
//! stays instead, and [`PtyHolderLink::open_in_service`] never starts another.
//!
//! One holder serves every version of a runtime that speaks its messages
//! ([`PtySessionGreeting::VERSION`]). A runtime speaking another leaves it be and says
//! which sessions wait on it: each ends in its own time, or
//! [`PtyHolderLink::end_all`] ends them all, which every version understands.
mod pty_attachment;
#[cfg(all(feature = "pty_holder", unix))]
mod pty_holder;
#[cfg(all(feature = "pty_holder", unix))]
mod pty_holder_link;
mod pty_holder_plugin;
mod pty_replica;
mod pty_session_server;
mod session_connection;
mod session_link;
mod session_messages;
#[cfg(all(feature = "pty_holder", unix))]
mod session_unix_socket;
mod session_web_socket;
#[cfg(all(test, feature = "pty_holder", unix))]
mod test;
#[cfg(all(feature = "pty_holder", unix))]
pub use pty_holder::*;
#[cfg(all(feature = "pty_holder", unix))]
pub use pty_holder_link::*;
pub use pty_holder_plugin::*;
pub use pty_replica::*;
pub use pty_session_server::*;
pub use session_connection::*;
pub use session_link::*;
pub use session_messages::*;
pub use session_web_socket::*;
