//! The crypto provider every rustls client and server here builds on.
use futures_rustls::rustls::crypto::CryptoProvider;
use std::sync::Arc;

/// `ring`'s provider, named explicitly by every config, since rustls panics
/// at runtime choosing a default when several providers are enabled as
/// cargo features. Ring, not aws-lc-rs: aws-lc-rs needs a C and cmake
/// toolchain the zigbuild cross-compile lacks. Rustls deprecates it for
/// lacking post-quantum key exchange, which only aws-lc-rs offers.
#[allow(deprecated)]
pub fn ring_provider() -> Arc<CryptoProvider> {
	Arc::new(futures_rustls::rustls::crypto::ring::default_provider())
}
