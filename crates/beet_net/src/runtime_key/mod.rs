//! Runtime keys: how a package's own runtimes prove a request came from one
//! of them, the rules being `beet_core`'s `secrets` module docs, "Runtime
//! keys".
//!
//! - [`RuntimeKey`]: the declaration, one per package, and
//!   [`RuntimeKeyRef`] naming another
//! - [`RuntimeKeyring`]: the keys one runtime holds, opaque
//! - [`RuntimeKeyValue`]: the ring as its store holds it, which a roll
//!   changes
mod runtime_key;
mod runtime_key_value;
mod runtime_keyring;
pub use runtime_key::*;
pub use runtime_key_value::*;
pub use runtime_keyring::*;
