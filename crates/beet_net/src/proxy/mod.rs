//! An authenticated forward proxy that only tunnels, target agnostic.
//!
//! [`ForwardProxy`] is the core, generic over the [`tcp`](crate::tcp) seam
//! and `no_std`: it reads a CONNECT ([`ConnectHead`]), checks its HTTP
//! Digest answer ([`DigestResponse`]) against a [`DigestCredential`] over
//! nonces it issued ([`NonceTable`]), holds a port allowlist and a tunnel
//! limit, dials the target and pumps both ways ([`TcpPump`]). Each
//! connection ends in one logged [`TunnelReport`], the proxy's audit.
//!
//! [`ProxyServer`] serves one from an entity, its credential a secret named
//! by [`ProxyCredentialRef`], over `async-io` sockets with the `tcp` feature
//! or a bare target's installed backend. [`ProxyDialer`] is the client side,
//! a [`TcpDialer`] tunneling through such a proxy.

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
mod tunnel_report;
pub use tunnel_report::*;
