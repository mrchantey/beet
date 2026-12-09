//! Runtime keys: how a package's own runtimes prove a request came from one
//! of them, the rules being `beet_core`'s `secrets` module docs, "Runtime
//! keys".
//!
//! - [`RuntimeKey`]: the declaration, one per package, and
//!   [`RuntimeKeyRef`] naming another
//! - [`RuntimeKeyring`]: the keys one runtime holds, opaque
//! - [`RuntimeKeyValue`]: the ring as its store holds it, which a roll
//!   changes
//! - [`RuntimeKeySignature`]: the request signature a keyring signs and
//!   verifies, and [`RuntimeKeyRefusal`], why a mount refused one
//! - [`RuntimeKeyClient`]: an http client signing every request
mod runtime_key;
mod runtime_key_client;
mod runtime_key_refusal;
mod runtime_key_signature;
mod runtime_key_value;
mod runtime_keyring;
pub use runtime_key::*;
pub use runtime_key_client::*;
pub use runtime_key_refusal::*;
pub use runtime_key_signature::*;
pub use runtime_key_value::*;
pub use runtime_keyring::*;
