//! [`WebClipboard`]: the clipboard of the browser a scope runs in.

use crate::prelude::*;
use js_sys::Function;
use js_sys::Promise;
use js_sys::Reflect;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::JsFuture;

/// The [clipboard](https://developer.mozilla.org/en-US/docs/Web/API/Clipboard)
/// of the browser this scope runs in, read through the global scope's
/// `navigator`.
pub struct WebClipboard;

impl WebClipboard {
	/// Write `text` to the clipboard.
	///
	/// ## Errors
	/// Errors where this scope has no clipboard (an insecure origin, a
	/// runtime outside the browser), and where the browser refuses the
	/// write, ie one made with no click to answer.
	pub async fn write_text(text: &str) -> Result {
		let navigator = Reflect::get(&js_sys::global(), &"navigator".into())
			.map_jserr()?;
		let clipboard =
			Reflect::get(&navigator, &"clipboard".into()).map_jserr()?;
		if clipboard.is_undefined() {
			bevybail!("clipboard: not supported");
		}
		let write: Function = Reflect::get(&clipboard, &"writeText".into())
			.map_jserr()?
			.dyn_into()
			.map_err(|_| bevyhow!("clipboard: `writeText` is not a function"))?;
		let promise: Promise = write
			.call1(&clipboard, &text.into())
			.map_jserr()?
			.dyn_into()
			.map_err(|_| bevyhow!("clipboard: `writeText` returned no promise"))?;
		JsFuture::from(promise).await.map_jserr()?;
		OK
	}
}
