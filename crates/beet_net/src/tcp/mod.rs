//! TCP byte streams: the transport seam a protocol owning its own connections
//! rides, ie the forward proxy.
//!
//! The sibling of [`udp`](crate::udp), in the same two layers, so the traits
//! build `no_std` and only the std driver pulls `async-io`:
//!
//! - [`tcp_stream`]: the trait-only [`TcpStream`], [`TcpListener`] and
//!   [`TcpDialer`], each a handle around the platform's socket with no
//!   runtime of its own. A bare target (embassy-net on esp) implements them
//!   downstream.
//! - [`impl_async_io`]: the std implementation over `async-io`, behind the
//!   `tcp` feature.
//!
//! [`TcpPump`] moves bytes both ways between two streams in one task, so a
//! half-close reaches the other side on every stack.

mod tcp_stream;
pub use tcp_stream::*;
mod tcp_pump;
pub use tcp_pump::*;

#[cfg(all(feature = "tcp", not(target_arch = "wasm32")))]
mod impl_async_io;
#[cfg(all(feature = "tcp", not(target_arch = "wasm32")))]
pub use impl_async_io::*;
