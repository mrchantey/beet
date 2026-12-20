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
	/// outside a browser, a Worker included, which has neither.
	pub async fn announce() {
		#[cfg(all(target_arch = "wasm32", feature = "std"))]
		if !js_runtime::environment().is_browser() {
			return;
		}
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

	/// Every announcement made after it opens, as a stream, `None` outside a
	/// browser: a Worker, Deno or Node has no `BroadcastChannel`, and holds no
	/// user's records another runtime writes.
	///
	/// ## Errors
	/// Errors where the browser refuses the channel.
	#[cfg(all(target_arch = "wasm32", feature = "std"))]
	pub fn listen() -> Result<Option<HtmlEventListener<web_sys::MessageEvent>>>
	{
		if !js_runtime::environment().is_browser() {
			return Ok(None);
		}
		web_sys::BroadcastChannel::new(Self::NAME)
			.map_jserr()?
			.xmap(|channel| {
				HtmlEventListener::new_with_target("message", channel)
			})
			.xsome()
			.xok()
	}
}

#[cfg(all(test, target_arch = "wasm32", feature = "std"))]
mod test {
	use super::*;

	/// Outside a browser there is no channel to open, so a runtime there,
	/// ie a Worker serving pages, follows nothing rather than failing every
	/// scene it builds, and an announcement is a no-op.
	#[beet_core::test]
	async fn outside_a_browser_listens_for_nothing() {
		js_runtime::environment().is_browser().xpect_false();
		RecordsChannel::listen().unwrap().is_none().xpect_true();
		RecordsChannel::announce().await;
	}
}
