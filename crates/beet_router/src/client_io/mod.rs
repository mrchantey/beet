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
//!   socket, joined over the main port at [`ClientIoRoute`]. A Worker holds no
//!   socket between requests, so there the partition of the package's tables
//!   does, its Durable Object, and says only what became of it.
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
//!
//! ## What others change
//!
//! A page shows what somebody else changed in a collection its package keeps
//! as they change it. Whatever holds the partition of the package's tables
//! ([`PackageTableStore`](beet_net::prelude::PackageTableStore)) names each
//! collection that changed, a
//! [`CollectionChange`](beet_net::prelude::CollectionChange) and nothing of the
//! change itself, and each runtime showing that collection reads it again by
//! its own grants
//! ([`FollowedCollection`](beet_scene::prelude::FollowedCollection)). An edit
//! of the user's own not yet stored stays.
//!
//! That a collection changed is already somebody else's business where not
//! anyone reads it, so each client is told of such a one as its user last read
//! it, and somebody refused it of nothing
//! ([`ClientHears`](beet_net::prelude::ClientHears)): a client is named as it
//! joins and its page's reads carry the name, a socket proving nobody itself.
//! Being told uses that read up, so each change told has its user proved
//! again. As its user signs in or out it joins again under another name, over a
//! connection of its own, so what else its runtime hears there goes on.
//!
//! ```mermaid
//! flowchart TD
//!     write[somebody changes a record] --> partition[the partition's holder names its collection]
//!     partition -->|natively, a PartitionHost| channel[ClientIo sends it to every client that hears of it]
//!     partition -->|in a Worker, the Durable Object| object[the object sends it to every socket that hears of it]
//!     channel --> page[each page showing the collection reads it again]
//!     object --> page
//! ```
//!
//! It takes no declaration but the two it is made of, a
//! [`DurableObjectStore`](beet_net::prelude::DurableObjectStore) for the
//! package's tables and a [`ClientIoRoute`]: a page joins as it first shows
//! such a collection, and reads each again as it joins, for what changed
//! before. Tables of another kind have no holder, so there only
//! [`ServeRecords`](crate::prelude::ServeRecords) says what a visitor changed,
//! which a page open over ssh follows. A page with no runtime proves nobody, so
//! hears of what anyone reads alone, as a DOM event ([`ClientIoScript`]).
mod client_io;
pub use client_io::*;
mod client_io_event;
pub use client_io_event::*;
mod store_watch;
pub use store_watch::*;
mod client_io_route;
pub use client_io_route::*;
#[cfg(feature = "scene")]
mod collection_changes;
#[cfg(feature = "scene")]
pub(crate) use collection_changes::*;
#[cfg(all(feature = "http", not(target_arch = "wasm32")))]
mod client_io_script;
#[cfg(all(feature = "http", not(target_arch = "wasm32")))]
pub use client_io_script::*;
