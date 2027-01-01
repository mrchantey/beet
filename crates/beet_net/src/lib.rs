#![doc = include_str!("../README.md")]
#![deny(missing_docs)]
#![cfg_attr(not(feature = "std"), no_std)]
// `#[track_caller]` on the async page matchers, so their panics print
// the callsite rather than the matcher body
#![cfg_attr(feature = "nightly", feature(async_fn_track_caller))]
extern crate alloc;
// the macros name this crate `beet_net`, here as anywhere
extern crate self as beet_net;

beet_core::test_main!();

/// Transport-agnostic request/response wire types — the no_std core.
mod types;
// The hosts an environment reaches, whatever enforces them: a proxy's
// decider or a page's policy.
mod allowed_hosts;
// Entries numbered once and read from a cursor, whatever holds them.
#[cfg(feature = "std")]
mod cursor_log;
// An account's PDS as a provider, and the converge over it. The family rides
// `dag_cbor`; its network half is behind `atproto` inside the module.
#[cfg(feature = "dag_cbor")]
mod atproto;
/// Re-export the typed header module at crate level.
pub use types::header;
/// Alias for [`header`] for ergonomic typed header access.
pub use types::headers;
// `client` is no_std-capable: only `send.rs` (scheme routing, the data: URI
// path, and the `Request::set_http_client` transport hook) compiles unconditionally —
// the concrete transports (reqwest/ureq/web-sys/file) stay feature-gated.
mod client;
// `store` is no_std-capable at its core (BlobStore, BlobProvider,
// InMemoryBlobStore, StorePlugin's path resolution); the concrete backends
// (fs/s3/dynamo/local-storage) stay feature/std-gated inside the module.
mod store;
// The action/exchange integration (`exchange_ext::handler`, …) only needs
// `beet_action`, so it rides the no_std-capable `action` feature, not `std`.
#[cfg(feature = "action")]
mod actions;
// RFC 9421 message signatures, the structured fields they are written in and
// RFC 9530 body digests, protocol neutral: the spaces profiles and the
// runtime key are built on it.
#[cfg(feature = "http_signature")]
mod http_signature;
// mail a runtime sends a person, whoever carries it
#[cfg(feature = "std")]
mod mail;
mod net_plugin;
// a web page being worked, whoever drives it, for every target
#[cfg(feature = "page")]
mod page;
// a package's runtimes proving themselves to each other: needs the
// signature code and the mint `json` brings, and a process to read from.
#[cfg(feature = "oauth")]
mod oauth;
// the passwords of whoever a package signs in, kept as nothing to guess against
#[cfg(feature = "host_secret")]
mod host_secret;
#[cfg(all(feature = "std", feature = "json"))]
pub mod json_lines_ext;
#[cfg(feature = "password")]
mod password_verifier;
#[cfg(all(feature = "std", feature = "json"))]
mod runtime_key;
#[cfg(feature = "vault")]
mod secrets;
// programs kept running on a pseudoterminal with nothing showing them
#[cfg(all(feature = "std", feature = "json"))]
mod pty;
// reads and writes of the nearest store as actions, on any target
#[cfg(feature = "action")]
mod store_actions;
#[cfg(feature = "vault")]
mod vault;
// The server module is no_std-capable, but not action-free: a server dispatches
// through an `Action<Request, Response>`, so everything but the process-global
// `CanonicalPort` rides the (no_std-capable) `action` feature. The concrete
// backends (mini/hyper/lambda) and the cli/repl servers stay std/feature-gated on
// top of that inside the module.
mod server;
// The byte stream module is no_std-capable like udp: the `ByteStream`,
// `StreamListener` and `StreamDialer` seam and the pump compile
// unconditionally, the std `async-io` impl is `byte_stream`-gated.
mod byte_stream;
// An authenticated forward proxy over the byte stream seam, no_std, and the
// `ProxyServer` serving it, which rides the action layer.
#[cfg(feature = "proxy")]
mod proxy;
// The udp module is no_std-capable: the trait-only `UdpEndpoint`/`UdpSocket`
// seam compiles unconditionally; the std `async-io` impl is std-gated.
mod udp;
// mDNS rides the udp seam but is a distinct protocol, so it lives in its own
// module behind the `mdns` feature. The wire codec and browser engine are
// no_std; only the std socket driver `MdnsBrowser::run` needs `udp` + `std`.
#[cfg(feature = "mdns")]
mod mdns;
/// WebSocket client and server implementations.
#[cfg(feature = "sockets")]
pub mod sockets;
/// SSH client and server implementations.
#[cfg(any(feature = "russh_server", feature = "russh_client"))]
pub mod ssh;
// TLS serving: the `Tls` component + `MaybeTls` compile under `std` (pure
// config the native listeners resolve); the rustls acceptor + dev cert
// machinery stays behind `secure` (native only).
#[cfg(feature = "std")]
mod tls;
/// A browser driven through WebDriver BiDi, the native provider of a `Page`.
#[cfg(all(feature = "webdriver", not(target_arch = "wasm32")))]
pub mod webdriver;
// A WebRTC peer, native only: webrtc-rs builds no wasm, where the browser's
// own peer serves.
#[cfg(all(feature = "webrtc", not(target_arch = "wasm32")))]
mod peer;

/// Prelude module re-exporting commonly used items.
pub mod prelude {
	/// Default URL for local server connections.
	pub const DEFAULT_HTTP_LOCAL_URL: &str = "http://127.0.0.1:8337";
	/// Default port for a beet server.
	pub const DEFAULT_HTTP_PORT: u16 = 8337;
	/// Default port for WebSocket connections.
	pub const DEFAULT_SOCKET_PORT: u16 = 8338;
	/// Default port for SSH connections.
	pub const DEFAULT_SSH_PORT: u16 = 8339;
	/// Default port for the webdriver (chromedriver, geckodriver, etc.).
	pub const DEFAULT_WEBDRIVER_PORT: u16 = 8340;
	/// Default port for a forward proxy: `8342`.
	pub const DEFAULT_PROXY_PORT: u16 = 8342;

	/// Resolve the port a beet server listens on: the `explicit` value if set,
	/// else the process [`BootstrapConfig`]'s `--port` / `BEET_PORT`, else
	/// [`DEFAULT_HTTP_PORT`].
	///
	/// The single source of truth for "which port", shared by [`HttpServer`] and
	/// the deploy blocks (`LightsailBlock`, `CloudflareContainerBlock`) so a markup
	/// port, an env override and the static default all resolve the same way.
	pub fn resolve_server_port(explicit: Option<u16>) -> u16 {
		explicit
			.or(beet_core::prelude::BootstrapConfig::get().port)
			.unwrap_or(DEFAULT_HTTP_PORT)
	}

	#[cfg(feature = "action")]
	pub use crate::actions::*;
	pub use crate::allowed_hosts::*;
	#[cfg(feature = "dag_cbor")]
	pub use crate::atproto::*;
	pub use crate::byte_stream::*;
	pub use crate::client::*;
	#[cfg(feature = "std")]
	pub use crate::cursor_log::*;
	#[cfg(feature = "host_secret")]
	pub use crate::host_secret::*;
	#[cfg(feature = "http_signature")]
	pub use crate::http_signature::*;
	#[cfg(all(feature = "std", feature = "json"))]
	pub use crate::json_lines_ext;
	#[cfg(feature = "std")]
	pub use crate::mail::*;
	#[cfg(feature = "mdns")]
	pub use crate::mdns::*;
	pub use crate::net_plugin::*;
	#[cfg(feature = "oauth")]
	pub use crate::oauth::*;
	#[cfg(feature = "page")]
	pub use crate::page::*;
	#[cfg(feature = "password")]
	pub use crate::password_verifier::*;
	#[cfg(all(feature = "webrtc", not(target_arch = "wasm32")))]
	pub use crate::peer::*;
	#[cfg(feature = "proxy")]
	pub use crate::proxy::*;
	#[cfg(all(feature = "std", feature = "json"))]
	pub use crate::pty::*;
	#[cfg(all(feature = "std", feature = "json"))]
	pub use crate::runtime_key::*;
	#[cfg(feature = "vault")]
	pub use crate::secrets::*;
	pub use crate::server::*;
	#[cfg(feature = "sockets")]
	pub use crate::sockets;
	#[cfg(any(feature = "russh_server", feature = "russh_client"))]
	pub use crate::ssh::*;
	pub use crate::store::*;
	#[cfg(feature = "action")]
	pub use crate::store_actions::*;
	#[cfg(feature = "std")]
	pub use crate::tls::*;
	pub use crate::types::*;
	pub use crate::udp::*;
	#[cfg(feature = "vault")]
	pub use crate::vault::*;
	#[cfg(all(feature = "webdriver", not(target_arch = "wasm32")))]
	pub use crate::webdriver;
	// Re-export core types used in beet_net's public API
	pub use beet_core::prelude::FwdPath;
	pub use beet_core::prelude::MediaBytes;
	pub use beet_core::prelude::MediaType;
	pub use beet_core::prelude::SmolPath;

	// Re-export common types from dependencies
	pub use bevy::tasks::futures_lite::StreamExt;
	#[cfg(any(feature = "std", feature = "json"))]
	pub use uuid::Uuid;
}

/// Re-exports of dependency crates for downstream use.
pub mod exports {
	pub use bevy::tasks::futures_lite;
	/// `BlobProvider::insert` takes a [`bytes::Bytes`], so implementing a
	/// store backend outside this crate needs the same `bytes` version.
	pub use bytes;
	#[cfg(feature = "http")]
	pub use eventsource_stream;
	#[cfg(feature = "http")]
	pub use http;
	#[cfg(all(feature = "hyper", not(target_arch = "wasm32")))]
	pub use http_body_util;
}
