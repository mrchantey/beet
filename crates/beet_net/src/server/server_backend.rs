//! The start hook every long-running server's backend shares.
use beet_core::prelude::*;
use bevy::platform::sync::Arc;

/// A server's process-global backend, the no_std-friendly server hook,
/// mirroring [`HttpSendFn`](crate::prelude::HttpSendFn) on the client side:
/// [`HttpServer`](crate::prelude::HttpServer), `SocketServer` and
/// `ProxyServer` each hold one in their own [`BackendSlot`].
///
/// A downstream adapter (an embassy / esp WiFi crate, ..) installs its own with
/// the server's `set_backend` without living in `beet_net`; where none is
/// installed, the first start installs the one this build's features select
/// (the server's `try_install_default_backend`).
///
/// It is handed an [`AsyncEntity`] for the spawned server and a shutdown
/// [`OnceValueRx`] that resolves when the entity's `Running<Response>` is
/// removed, and returns a boxed future. The backend reads the server's config
/// off the entity and opens its own listener. It owns its teardown: on the
/// shutdown signal it stops accepting and drops its listener, since only the
/// backend knows how it spawned its own work. A despawn skips the signal and
/// drops the future outright, so the listener must be released by its
/// destructor; tasks spawned on the entity are cancelled with it.
///
/// The future is a [`LocalBoxedFuture`] (never `Send`): the facet always drives
/// it as a local task, so it stays on the thread it was created on, and a
/// backend may hold a thread-bound resource across an await.
pub type ServerFn =
	fn(AsyncEntity, OnceValueRx<()>) -> LocalBoxedFuture<'static, Result>;

/// One server's own backend, outranking the process-global [`ServerFn`]
/// install for that entity alone.
///
/// A closure rather than [`ServerFn`]'s fn pointer, so a caller can capture
/// per-instance state: several servers in one process (or one test case) each
/// serve their own way without racing over the process-global install.
pub type ServerBackend = Arc<
	dyn Fn(AsyncEntity, OnceValueRx<()>) -> LocalBoxedFuture<'static, Result>
		+ Send
		+ Sync,
>;
