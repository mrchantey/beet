//! The backends this crate selects by feature: cpal natively and the
//! browser's media devices on wasm.
#[cfg(all(feature = "cpal", not(target_arch = "wasm32")))]
mod cpal_backend;
#[cfg(all(feature = "media_devices", target_arch = "wasm32"))]
mod media_devices_backend;
#[cfg(all(feature = "cpal", not(target_arch = "wasm32")))]
pub use cpal_backend::*;
#[cfg(all(feature = "media_devices", target_arch = "wasm32"))]
pub use media_devices_backend::*;
