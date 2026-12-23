//! An admitting forward proxy that only tunnels, target agnostic.
//!
//! [`ForwardProxy`] is the core, generic over the
//! [`byte_stream`](crate::byte_stream) seam and `no_std`: it reads a CONNECT
//! ([`ConnectHead`]) and admits its client ([`ProxyAdmission`]), by an HTTP
//! Digest answer ([`DigestResponse`]) against a [`DigestCredential`] over
//! nonces it issued ([`NonceTable`]) or by the listener it arrived on. It
//! asks a [`TunnelDecider`] whether the client may reach the target
//! ([`AllowedPorts`] unless given another, [`AllowedHosts`] by host, each a
//! declaration of the crate's that this module makes a decider), refuses a
//! target on a private network whatever the decider said, holds a tunnel
//! limit, dials the target and pumps both ways ([`StreamPump`]).
//! Each connection ends in one logged [`TunnelReport`], the proxy's audit.
//!
//! [`ProxyServer`] serves one from an entity, on a port or a unix socket, its
//! credential a secret named by [`ProxyCredentialRef`], over `async-io`
//! sockets with the `byte_stream` feature or a bare target's installed
//! backend. [`ProxyDialer`] is the client side, a [`StreamDialer`] tunneling
//! through such a proxy.

mod connect_head;
pub use connect_head::*;
mod digest_auth;
pub use digest_auth::*;
mod forward_proxy;
pub use forward_proxy::*;
mod proxy_dialer;
pub use proxy_dialer::*;
mod proxy_server;
pub use proxy_server::*;
mod tunnel_decider;
pub use tunnel_decider::*;
mod tunnel_report;
pub use tunnel_report::*;
