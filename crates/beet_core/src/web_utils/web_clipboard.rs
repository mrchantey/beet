//! [`WebClipboard`]: the clipboard of the browser a scope runs in.

use crate::prelude::*;
use js_sys::Function;
use js_sys::Promise;
use js_sys::Reflect;
use wasm_bindgen::JsCast;
use wasm_bindgen::JsValue;
use wasm_bindgen_futures::JsFuture;

/// The [clipboard](https://developer.mozilla.org/en-US/docs/Web/API/Clipboard)
/// of the browser this scope runs in, read through the global scope's
/// `navigator`.
pub struct WebClipboard;

impl WebClipboard {
	/// Whether this scope has a clipboard, as an insecure origin and a runtime
	/// outside the browser do not.
	pub fn is_supported() -> bool { Self::get().is_ok() }

	/// The scope's own `navigator.clipboard`.
	fn get() -> Result<JsValue> {
		let navigator = Reflect::get(&js_sys::global(), &"navigator".into())
			.map_jserr()?;
		let clipboard =
			Reflect::get(&navigator, &"clipboard".into()).map_jserr()?;
		if clipboard.is_undefined() {
			bevybail!("clipboard: not supported");
		}
		clipboard.xok()
	}

	/// Write `text` to the clipboard.
	///
	/// ## Errors
	/// Errors where this scope has no clipboard
	/// ([`is_supported`](Self::is_supported)), and where the browser refuses
	/// the write, ie one made with no click to answer.
	pub async fn write_text(text: &str) -> Result {
		let clipboard = Self::get()?;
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
