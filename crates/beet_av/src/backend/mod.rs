//! The backends this crate selects by feature: [`NativeBackend`] natively,
//! cpal's audio and nokhwa's cameras, and the browser's media devices on
//! wasm.
mod capture_worklet;
#[cfg(all(feature = "cpal", not(target_arch = "wasm32")))]
mod cpal_audio;
#[cfg(all(feature = "media_devices", target_arch = "wasm32"))]
mod media_devices_backend;
#[cfg(all(feature = "media_devices", target_arch = "wasm32"))]
mod media_devices_camera;
#[cfg(all(
	any(feature = "cpal", feature = "camera"),
	not(target_arch = "wasm32")
))]
mod native_backend;
#[cfg(all(feature = "camera", not(target_arch = "wasm32")))]
mod native_camera;
pub use capture_worklet::*;
#[cfg(all(feature = "media_devices", target_arch = "wasm32"))]
pub use media_devices_backend::*;
#[cfg(all(feature = "media_devices", target_arch = "wasm32"))]
pub use media_devices_camera::*;
#[cfg(all(
	any(feature = "cpal", feature = "camera"),
	not(target_arch = "wasm32")
))]
pub use native_backend::*;
#[cfg(all(feature = "camera", not(target_arch = "wasm32")))]
pub use native_camera::*;
