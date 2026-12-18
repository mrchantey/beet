//! Byte streams over TCP and unix sockets: the transport seam a protocol
//! owning its own connections rides, ie the forward proxy.
//!
//! The sibling of [`udp`](crate::udp), in the same two layers, so the traits
//! build `no_std` and only the std driver pulls `async-io`:
//!
//! - [`seam`]: the trait-only [`ByteStream`], [`StreamListener`] and
//!   [`StreamDialer`], each a handle around the platform's socket with no
//!   runtime of its own. A bare target (embassy-net on esp) implements them
//!   downstream.
//! - [`impl_async_io`]: the std implementation over `async-io`, behind the
//!   `byte_stream` feature, listening on and connecting to a TCP or a unix
//!   socket alike.
//!
//! [`StreamPump`] moves bytes both ways between two streams in one task, so a
//! half-close reaches the other side on every stack.

mod stream_addr;
pub use stream_addr::*;
mod seam;
pub use seam::*;
mod stream_pump;
pub use stream_pump::*;

#[cfg(all(feature = "byte_stream", not(target_arch = "wasm32")))]
mod impl_async_io;
#[cfg(all(feature = "byte_stream", not(target_arch = "wasm32")))]
pub use impl_async_io::*;
