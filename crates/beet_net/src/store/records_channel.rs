//! [`RecordsChannel`]: how a browser's runtimes of one origin tell each other
//! a user's records changed.
#[cfg(all(target_arch = "wasm32", feature = "std"))]
use crate::prelude::*;
#[cfg(all(target_arch = "wasm32", feature = "std"))]
use beet_core::prelude::*;

/// The channel a browser's runtimes of one origin, its tabs and its service
/// worker, tell each other on that a user's records changed, so each reads
/// its layers again and shows what another wrote. A `BroadcastChannel`
/// named [`NAME`](Self::NAME); outside a browser every runtime holds its
/// own records and nothing is told.
pub struct RecordsChannel;

impl RecordsChannel {
	/// The channel's name.
	pub const NAME: &'static str = "beet:records";

	/// Tell every runtime of this origin the user's records changed, this
	/// one's other listeners included, and keep that this browser holds
	/// writes of its user's under [`NAME`](Self::NAME) in
	/// [`StoreReplica::MARK_DB`], so the origin's service worker renders a
	/// returning user's pages in what they set before any tab boots. A no-op
	/// outside a browser.
	pub async fn announce() {
		#[cfg(all(target_arch = "wasm32", feature = "std"))]
		send_wrapper::SendWrapper::new(async {
			if let Err(err) = IndexedDbStore::write(
				StoreReplica::MARK_DB,
				Self::NAME,
				Some(b"1"),
			)
			.await
			{
				warn!("the user's records could not be marked written: {err}");
			}
			if let Ok(channel) = web_sys::BroadcastChannel::new(Self::NAME) {
				channel
					.post_message(&wasm_bindgen::JsValue::from_str("written"))
					.ok();
				channel.close();
			}
		})
		.await;
	}

	/// Every announcement made after it opens, as a stream.
	///
	/// ## Errors
	/// Errors where the browser refuses the channel.
	#[cfg(all(target_arch = "wasm32", feature = "std"))]
	pub fn listen() -> Result<HtmlEventListener<web_sys::MessageEvent>> {
		web_sys::BroadcastChannel::new(Self::NAME)
			.map_jserr()?
			.xmap(|channel| {
				HtmlEventListener::new_with_target("message", channel)
			})
			.xok()
	}
}
