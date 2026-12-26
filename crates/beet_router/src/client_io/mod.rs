//! `ClientIo`: a general purpose channel between a server and its clients,
//! its messages `$type` tagged values in both directions.
//!
//! A message is an [`OpenUnion`](beet_core::prelude::OpenUnion), the open
//! union the lexicon registries read, sent as its json in a websocket text
//! frame ([`ClientIoSend`]). Where it arrives it is parsed through
//! [`LexiconParsers`](beet_ui::prelude::LexiconParsers) onto a fresh entity
//! under the socket, so dispatch needs nothing new: a scene body message
//! loads that scene, and an event is one generic parser registered per type
//! ([`ClientIoEvent`]) triggering it on that socket. A client is anyone who
//! connected, so a server reads from one only the events registered as a
//! client's.
//!
//! - A server's channel is [`ClientIo`], each connected client a child
//!   socket, joined over the main port at [`ClientIoRoute`] (native).
//! - A runtime joins a server's channel through a [`ClientIoConnection`]
//!   ([`ClientIo::connect`]), on every target.
//!
//! Reload is no mechanism of its own: it is what a client does when the
//! store changes. The server sends every change to its package store as a
//! [`StoreChange`](beet_net::prelude::StoreChange); a runtime watching its
//! store through the channel ([`ClientIoWatch`]) hears it as a
//! [`BlobEvent`](beet_net::prelude::BlobEvent) and reloads the documents that
//! changed, and a page with no runtime reloads itself ([`ClientIoScript`]).
//!
//! ```mermaid
//! flowchart TD
//!     change[the package store changes] --> server[the server sends a StoreChange to every client]
//!     server --> runtime{the client}
//!     runtime -->|a runtime, ClientIoWatch| event[a BlobEvent on its own store]
//!     event --> reload[its package reloads what changed]
//!     runtime -->|a page, ClientIoScript| page[the page reloads]
//! ```
mod client_io;
pub use client_io::*;
mod client_io_event;
pub use client_io_event::*;
mod store_watch;
pub use store_watch::*;
#[cfg(all(feature = "http", not(target_arch = "wasm32")))]
mod client_io_route;
#[cfg(all(feature = "http", not(target_arch = "wasm32")))]
pub use client_io_route::*;
#[cfg(all(feature = "http", not(target_arch = "wasm32")))]
mod client_io_script;
#[cfg(all(feature = "http", not(target_arch = "wasm32")))]
pub use client_io_script::*;
