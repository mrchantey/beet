//! A rust [`Stream`] handed to the browser as its own `ReadableStream`.
use crate::prelude::*;
use futures_lite::Stream;
use futures_lite::StreamExt;
use std::cell::RefCell;
use std::pin::Pin;
use std::rc::Rc;
use wasm_bindgen::JsValue;
use wasm_bindgen::prelude::Closure;
use web_sys::ReadableStreamDefaultController;

/// The chunks a [`ReadableStreamSource`] is pulled from.
type Chunks = Pin<Box<dyn Stream<Item = Result<Vec<u8>, String>>>>;

/// A rust [`Stream`] of bytes as the source of a browser's `ReadableStream`:
/// a chunk is read only as the browser asks for the next, so a slow reader
/// holds the stream back rather than filling memory, an error of the stream
/// is the reader's, and a cancelled reader drops it.
///
/// The browser owns the callbacks, released with the `ReadableStream`.
pub struct ReadableStreamSource {
	/// `None` once the stream ends, fails or is cancelled, and while a pull
	/// is reading it.
	chunks: RefCell<Option<Chunks>>,
}

impl ReadableStreamSource {
	/// `stream` as a `ReadableStream` of `Uint8Array`.
	///
	/// ## Errors
	/// Errors when the environment has no `ReadableStream`.
	pub fn readable<T, E>(
		stream: impl 'static + Stream<Item = Result<T, E>>,
	) -> Result<web_sys::ReadableStream>
	where
		T: AsRef<[u8]>,
		E: core::fmt::Display,
	{
		let this = Rc::new(Self {
			chunks: RefCell::new(Some(Box::pin(stream.map(|chunk| {
				chunk
					.map(|chunk| chunk.as_ref().to_vec())
					.map_err(|err| err.to_string())
			})))),
		});
		// 1. a pull reads one chunk, the browser waiting on its promise
		let source = this.clone();
		let pull =
			Closure::<dyn FnMut(ReadableStreamDefaultController) -> _>::new(
				move |controller: ReadableStreamDefaultController| {
					wasm_bindgen_futures::future_to_promise(
						source.clone().pull(controller),
					)
				},
			);
		// 2. a cancel drops whatever is unread
		let cancel = Closure::<dyn FnMut()>::new(move || {
			this.chunks.borrow_mut().take();
		});
		// 3. both callbacks belong to the browser from here
		let source = js_sys::Object::new();
		for (name, callback) in [
			("pull", pull.into_js_value()),
			("cancel", cancel.into_js_value()),
		] {
			js_sys::Reflect::set(&source, &JsValue::from_str(name), &callback)
				.map_jserr()?;
		}
		web_sys::ReadableStream::new_with_underlying_source(&source).map_jserr()
	}

	/// Hand the next chunk to `controller`, or the stream's end or error.
	async fn pull(
		self: Rc<Self>,
		controller: ReadableStreamDefaultController,
	) -> Result<JsValue, JsValue> {
		// taken out while it is read, so a cancel meanwhile never borrows twice
		let Some(mut chunks) = self.chunks.borrow_mut().take() else {
			return Ok(JsValue::UNDEFINED);
		};
		match chunks.next().await {
			Some(Ok(chunk)) => {
				controller.enqueue_with_chunk(&js_sys::Uint8Array::from(
					chunk.as_slice(),
				))?;
				self.chunks.borrow_mut().replace(chunks);
			}
			Some(Err(err)) => {
				controller.error_with_e(&js_sys::Error::new(&err));
			}
			None => controller.close()?,
		}
		Ok(JsValue::UNDEFINED)
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use wasm_bindgen::JsCast;
	use wasm_bindgen_futures::JsFuture;

	/// The next read of `reader`, `None` at the stream's end.
	async fn read(
		reader: &web_sys::ReadableStreamDefaultReader,
	) -> Result<Option<Vec<u8>>, String> {
		let read = JsFuture::from(reader.read())
			.await
			.map_err(|err| format!("{err:?}"))?;
		let field = |name: &str| js_sys::Reflect::get(&read, &name.into()).unwrap();
		match field("done").is_truthy() {
			true => Ok(None),
			false => Ok(Some(
				field("value").unchecked_into::<js_sys::Uint8Array>().to_vec(),
			)),
		}
	}

	/// Chunks arrive in order, and the stream's error fails the reader rather
	/// than ending it early.
	#[crate::test]
	async fn chunks_then_the_error() {
		let chunks: Vec<Result<&[u8], &str>> =
			vec![Ok(b"one"), Ok(b"two"), Err("the disk is gone"), Ok(b"never")];
		let reader = ReadableStreamSource::readable(
			futures_lite::stream::iter(chunks),
		)
		.unwrap()
		.get_reader()
		.unchecked_into::<web_sys::ReadableStreamDefaultReader>();
		read(&reader).await.unwrap().xpect_eq(Some(b"one".to_vec()));
		read(&reader).await.unwrap().xpect_eq(Some(b"two".to_vec()));
		read(&reader)
			.await
			.unwrap_err()
			.xpect_contains("the disk is gone");
	}
}
