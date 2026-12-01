//! [`NativeBackend`], this machine's own devices.
use crate::prelude::*;

/// The native backend: microphones and speakers through cpal (`cpal`),
/// PipeWire on Linux, CoreAudio and WASAPI elsewhere, and cameras through
/// nokhwa (`camera`), V4L2, AVFoundation and Media Foundation. A kind whose
/// feature this build lacks is refused naming it.
pub struct NativeBackend;

impl NativeBackend {
	/// The refusal for a kind of device this build has no feature for.
	#[allow(unused)]
	fn lacks(kind: DeviceKind, feature: &str) -> BevyError {
		bevyhow!(
			"this build opens no {kind:?} natively: enable beet_av's \
			 `{feature}` feature"
		)
	}
}

impl AvBackendProvider for NativeBackend {
	fn describe(&self) -> String {
		cfg_if! {
			if #[cfg(feature = "cpal")] {
				format!("the native backend (cpal {})", cpal::default_host().id())
			} else {
				"the native backend".into()
			}
		}
	}

	fn devices(
		&self,
		kind: DeviceKind,
	) -> LocalBoxedFuture<'static, Result<Vec<DeviceInfo>>> {
		Box::pin(async move {
			match kind {
				DeviceKind::AudioInput | DeviceKind::AudioOutput => {
					cfg_if! {
						if #[cfg(feature = "cpal")] {
							Self::list_audio(kind)
						} else {
							Err(Self::lacks(kind, "cpal"))
						}
					}
				}
				DeviceKind::VideoInput => {
					cfg_if! {
						if #[cfg(feature = "camera")] {
							Self::list_cameras()
						} else {
							Err(Self::lacks(kind, "camera"))
						}
					}
				}
			}
		})
	}

	fn open_audio_input(
		&self,
		name: &str,
	) -> LocalBoxedFuture<'static, Result<AudioInput>> {
		let name = SmolStr::new(name);
		Box::pin(async move {
			cfg_if! {
				if #[cfg(feature = "cpal")] {
					Self::open_input(&name)
				} else {
					let _ = name;
					Err(Self::lacks(DeviceKind::AudioInput, "cpal"))
				}
			}
		})
	}

	fn open_audio_output(
		&self,
		name: &str,
	) -> LocalBoxedFuture<'static, Result<AudioOutput>> {
		let name = SmolStr::new(name);
		Box::pin(async move {
			cfg_if! {
				if #[cfg(feature = "cpal")] {
					Self::open_output(&name)
				} else {
					let _ = name;
					Err(Self::lacks(DeviceKind::AudioOutput, "cpal"))
				}
			}
		})
	}

	fn open_video_input(
		&self,
		name: &str,
	) -> LocalBoxedFuture<'static, Result<VideoInput>> {
		let name = SmolStr::new(name);
		Box::pin(async move {
			cfg_if! {
				if #[cfg(feature = "camera")] {
					Self::open_camera(name).await
				} else {
					let _ = name;
					Err(Self::lacks(DeviceKind::VideoInput, "camera"))
				}
			}
		})
	}
}
