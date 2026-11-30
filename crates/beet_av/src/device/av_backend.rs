//! [`AvBackend`], the one backend a process opens its devices through.
use crate::prelude::*;

/// The backend a process opens its devices through, held as the http
/// transport is: the one installed at startup with [`Self::install`], ie an
/// adapter crate's esp I2S microphone, else, on first use, the one this
/// build's features select ([`Self::try_install_default`]). An installed
/// backend wins whatever features a build's graph enables, and nothing in
/// this crate names a downstream one.
///
/// It is a process global, as the http transport is: a test scripting its
/// devices needs no backend at all, and one installing a backend runs in its
/// own process.
pub struct AvBackend(Box<dyn AvBackendProvider>);

/// What an [`AvBackend`] is: the devices one platform offers, listed and
/// opened by name. Each future is local, since a browser's media devices
/// are not `Send`.
pub trait AvBackendProvider: 'static + Send + Sync {
	/// What the backend is, for logs and errors.
	fn describe(&self) -> String;
	/// The devices of `kind` this backend can open.
	fn devices(
		&self,
		kind: DeviceKind,
	) -> LocalBoxedFuture<'static, Result<Vec<DeviceInfo>>>;
	/// Open the microphone named `name`, [`DeviceInfo::DEFAULT`] for the
	/// backend's default.
	fn open_audio_input(
		&self,
		name: &str,
	) -> LocalBoxedFuture<'static, Result<AudioInput>>;
	/// Open the speaker named `name`, [`DeviceInfo::DEFAULT`] for the
	/// backend's default.
	fn open_audio_output(
		&self,
		name: &str,
	) -> LocalBoxedFuture<'static, Result<AudioOutput>>;
}

/// One device a backend offers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceInfo {
	/// The name it is opened by, unique among its kind.
	pub name: SmolStr,
	/// What a person would call it.
	pub description: String,
	/// What it is.
	pub kind: DeviceKind,
	/// Whether it is the backend's default of its kind.
	pub is_default: bool,
}

/// What a device is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DeviceKind {
	/// A microphone, opened as an [`AudioInput`].
	AudioInput,
	/// A speaker, opened as an [`AudioOutput`].
	AudioOutput,
}

static BACKEND: BackendSlot<AvBackend> = BackendSlot::new("av backend");

impl DeviceInfo {
	/// The name every backend opens its default device of a kind by.
	pub const DEFAULT: &str = "default";
}

impl AvBackend {
	/// Install the backend devices open through, whatever backend features
	/// are enabled. Call once at startup from the adapter crate.
	///
	/// ## Errors
	///
	/// Errors when one is already installed, or a first open installed the
	/// default.
	pub fn install(provider: impl AvBackendProvider) -> Result {
		BACKEND.install(Self(Box::new(provider)))
	}

	/// The installed backend, else the one this build's features select,
	/// installed now: cpal natively, the browser's media devices on wasm.
	///
	/// ## Errors
	///
	/// Errors when none is installed and no backend feature is enabled.
	pub fn try_install_default() -> Result<&'static Self> {
		BACKEND.get_or_install(|| {
			cfg_if! {
				if #[cfg(all(feature = "cpal", not(target_arch = "wasm32")))] {
					Self(Box::new(CpalBackend)).xok()
				} else if #[cfg(all(feature = "media_devices", target_arch = "wasm32"))] {
					Self(Box::new(MediaDevicesBackend)).xok()
				} else {
					bevybail!(
						"this build enables no backend feature (`cpal` \
						 natively, `media_devices` on wasm): enable one, or \
						 install one with `AvBackend::install`"
					)
				}
			}
		})
	}

	/// What the backend is.
	pub fn describe(&self) -> String { self.0.describe() }

	/// The devices of `kind` this backend can open.
	///
	/// ## Errors
	///
	/// Errors when the backend cannot list its devices.
	pub async fn devices(&self, kind: DeviceKind) -> Result<Vec<DeviceInfo>> {
		self.0.devices(kind).await
	}

	/// Open the microphone named `name`.
	///
	/// ## Errors
	///
	/// Errors when the backend has no such microphone, or it fails to open.
	pub async fn open_audio_input(&self, name: &str) -> Result<AudioInput> {
		self.0.open_audio_input(name).await
	}

	/// Open the speaker named `name`.
	///
	/// ## Errors
	///
	/// Errors when the backend has no such speaker, or it fails to open.
	pub async fn open_audio_output(&self, name: &str) -> Result<AudioOutput> {
		self.0.open_audio_output(name).await
	}
}

impl core::fmt::Debug for AvBackend {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.debug_tuple("AvBackend").field(&self.describe()).finish()
	}
}
