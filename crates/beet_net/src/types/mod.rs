//! Transport-agnostic request/response types and exchange patterns.
//!
//! This module provides the core HTTP-like types ([`Request`], [`Response`],
//! [`RequestParts`], [`ResponseParts`], etc.) as well as higher-level exchange
//! patterns built on the action system.
//!
//! ## Core Types
//!
//! - [`Request`] / [`Response`]: Generalized request/response types
//! - [`RequestParts`] / [`ResponseParts`]: Transport-agnostic metadata
//! - [`StatusCode`] / [`HttpMethod`]: HTTP status codes and methods
//! - [`HeaderMap`] / [`MediaType`]: Header management and content types
//! - [`Url`] / [`Scheme`]: URL representation and transport scheme
//! - [`Body`]: Request/response body (bytes or stream)
//! - [`Arrival`]: when a server accepted a request
//! - [`ArrivedBy`] / [`Requester`]: how a request reached the process, and
//!   who a middleware said is making it
//! - [`PathPattern`]: URL pattern matching
//! - [`Params`] / [`RouteParams`] / [`SubtreeParams`]: an extractor declares a
//!   param by taking it, and a route's params are the union over everything
//!   that runs for it, collected into its [`ParamsPattern`]
//!
//! ## Exchange Patterns
//!
//! - [`ExchangeExt`] / [`AsyncExchangeExt`]: Convenience traits for calling
//!   `Action<Request, Response>` on entities
//! - [`EndExchange`]: Event triggered when an exchange completes
//! - [`exchange_ext::handler`]: Creates a sync `Action<Request, Response>` from a closure
//! - [`exchange_ext::handler_async`]: Creates an async `Action<Request, Response>` from a closure
//! - [`exchange_ext::mirror`]: Echoes requests back as responses

// core types (moved from beet_core)
mod arrival;
mod arrived_by;
mod body;
mod body_framing;
mod chunked_decoder;
mod extensions;
pub mod header;
mod listener_addr;
mod operator;
mod own_cookie;
mod peer_addr;
/// Alias for [`header`] for ergonomic typed header access.
pub use header as headers;
mod header_map;
mod media_bytes_ext;
mod multipart;
mod parts;
mod peer_trust;
mod request;
mod requester;
mod response;
// http interop for the core `Url`: header-map conversions and the `http`
// crate's scheme. The `Url` type itself lives in `beet_core::path`.
#[cfg(feature = "http")]
mod http_interop;
pub use arrival::*;
pub use arrived_by::*;
pub use body::*;
pub use body_framing::*;
pub use chunked_decoder::*;
pub use extensions::*;
pub use header_map::*;
#[cfg(feature = "http")]
pub(crate) use http_interop::*;
pub use listener_addr::*;
pub use media_bytes_ext::*;
pub use multipart::*;
pub use operator::*;
pub use own_cookie::*;
pub use peer_addr::*;
pub use peer_trust::*;
pub use response::*;
mod param_pattern;
pub use param_pattern::*;
mod route_params;
pub use route_params::*;
#[cfg(feature = "serde")]
mod mounted_routes;
#[cfg(feature = "serde")]
pub use mounted_routes::*;
#[cfg(feature = "serde")]
mod page_hosts;
mod vouched_scripts;
#[cfg(feature = "serde")]
pub use page_hosts::*;
pub use vouched_scripts::*;
mod request_inputs;
pub use request_inputs::*;
mod props_projection;
mod request_props;
pub use request_props::*;
mod record_params;
pub use record_params::*;
mod route_inputs;
pub use route_inputs::*;
mod path_pattern;
pub use parts::*;
pub use path_pattern::*;
mod route_in_flight;
pub use request::*;
pub use requester::*;
pub use route_in_flight::*;
mod http_error;
#[cfg(test)]
mod test_log;
pub use http_error::*;
#[cfg(test)]
pub(crate) use test_log::*;
mod fwd_path_ext;
mod param_query;
pub use param_query::*;
mod http_method;
mod status_code;
pub use http_method::*;
pub use status_code::*;
pub mod http_ext;
/// WebSocket (RFC 6455) frame codec and client handshake helpers (no_std), the
/// socket analogue of [`http_ext`]. Rides the `sockets` feature, which supplies
/// the [`Message`](crate::sockets::Message) type it maps to and from.
#[cfg(feature = "sockets")]
pub mod ws_ext;
// the upgrade response type is part of the public route API, so it rides the
// prelude; the pure detection/accept helpers stay namespaced under `http_ext`.
#[cfg(all(feature = "tungstenite", not(target_arch = "wasm32")))]
pub use http_ext::WebSocketUpgrade;

// higher-level dispatch built on the action system. `exchange` only needs
// `beet_action`, so it rides the no_std-capable `action` feature; `exchange_stats`
// is no_std: the `ExchangeStats` counter backs the (now no_std) `HttpServer`
// requirement; its logging observer is std and registered by `ServerPlugin`.
#[cfg(feature = "action")]
mod exchange;
mod exchange_stats;
mod extractors;
#[cfg(feature = "action")]
pub use exchange::*;
pub use exchange_stats::*;
pub use extractors::*;
mod settle_time;
pub use settle_time::*;
