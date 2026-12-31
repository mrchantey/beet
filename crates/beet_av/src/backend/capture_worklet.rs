//! [`CaptureWorklet`]: the script a browser reads a microphone by.
use beet_core::prelude::*;

/// The audio worklet a browser microphone is read as PCM by, one of beet's own
/// files ([`BeetFile`]) since a page's policy runs no script from a `blob:`.
/// Every router installs it, whatever its own build plays or records.
pub struct CaptureWorklet;

impl CaptureWorklet {
	/// The name its processor registers under.
	pub const NAME: &'static str = "beet-capture";

	/// The file a page loads it from.
	pub fn file() -> BeetFile {
		BeetFile::new(
			"capture-worklet.js",
			MediaType::Javascript,
			include_str!("capture_worklet.js"),
		)
	}

	/// Load it into `context`: from the page's origin, else, on a page no beet
	/// router answers, from a `blob:` of its own.
	///
	/// ## Errors
	/// Errors with why the served file did not load, where neither does.
	#[cfg(all(feature = "media_devices", target_arch = "wasm32"))]
	pub(crate) async fn load(context: &web_sys::AudioContext) -> Result {
		use wasm_bindgen_futures::JsFuture;
		let worklet = context.audio_worklet().map_jserr()?;
		let served = worklet.add_module(&Self::file().src()).map_jserr()?;
		let Err(refused) = JsFuture::from(served).await.map_jserr() else {
			return Ok(());
		};
		let options = web_sys::BlobPropertyBag::new();
		options.set_type(MediaType::Javascript.as_str());
		let blob = web_sys::Blob::new_with_str_sequence_and_options(
			&js_sys::Array::of1(&Self::file().body().as_ref().into()),
			&options,
		)
		.map_jserr()?;
		let url =
			web_sys::Url::create_object_url_with_blob(&blob).map_jserr()?;
		let added = match worklet.add_module(&url).map_jserr() {
			Ok(added) => JsFuture::from(added).await.map_jserr(),
			Err(err) => Err(err),
		};
		web_sys::Url::revoke_object_url(&url).map_jserr()?;
		// a page's policy refuses every `blob:`, so its own refusal says nothing
		added.map(|_| ()).map_err(|_| refused)
	}
}
