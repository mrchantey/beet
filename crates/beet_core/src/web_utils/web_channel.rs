//! [`WebChannel`]: a named word every runtime of a browser's origin hears.

use crate::prelude::*;
use wasm_bindgen::JsValue;

/// A named [`BroadcastChannel`](https://developer.mozilla.org/en-US/docs/Web/API/BroadcastChannel)
/// the runtimes of one origin, its tabs and its service worker, tell each
/// other on that something they share changed, so each reads it again. What
/// is told is that it changed, never the change.
///
/// A scope with none, ie a Worker or Deno, tells nobody and hears nothing.
pub struct WebChannel;

impl WebChannel {
	/// Said of what one runtime wrote and the rest may read.
	pub const WRITTEN: &'static str = "written";
	/// Said once nothing of what was written is left.
	pub const RESET: &'static str = "reset";

	/// Tell every listener of `name` in this origin `word`, this runtime's
	/// own included.
	pub fn announce(name: &str, word: &str) {
		if !js_runtime::environment().is_browser() {
			return;
		}
		if let Ok(channel) = web_sys::BroadcastChannel::new(name) {
			channel.post_message(&JsValue::from_str(word)).ok();
			channel.close();
		}
	}

	/// Every announcement on `name` made after this opens, as a stream,
	/// `None` outside a browser.
	///
	/// ## Errors
	/// Errors where the browser refuses the channel.
	pub fn listen(
		name: &str,
	) -> Result<Option<HtmlEventListener<web_sys::MessageEvent>>> {
		if !js_runtime::environment().is_browser() {
			return Ok(None);
		}
		web_sys::BroadcastChannel::new(name)
			.map_jserr()?
			.xmap(|channel| {
				HtmlEventListener::new_with_target("message", channel)
			})
			.xsome()
			.xok()
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	/// Outside a browser there is no channel to open, so a runtime there
	/// hears nothing rather than failing, and an announcement is a no-op.
	#[crate::test]
	fn outside_a_browser_hears_nothing() {
		js_runtime::environment().is_browser().xpect_false();
		WebChannel::listen("beet-test").unwrap().is_none().xpect_true();
		WebChannel::announce("beet-test", WebChannel::WRITTEN);
	}
}
