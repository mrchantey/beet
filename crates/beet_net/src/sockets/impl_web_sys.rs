use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use crate::prelude::PeerTrust;
use crate::prelude::sockets::Message;
use crate::prelude::sockets::*;
use beet_core::prelude::*;
use bytes::Bytes;
use wasm_bindgen::JsCast;
use wasm_bindgen::closure::Closure;
use web_sys::BinaryType;
use web_sys::CloseEvent;
use web_sys::Event;
use web_sys::MessageEvent;
use web_sys::WebSocket;

/// Connect to a WebSocket endpoint in the browser and return a cross-platform `Socket`.
///
/// This function:
/// - Refuses a [`PeerTrust::PinnedKey`], which a browser cannot check
/// - Creates a `WebSocket` using `web_sys`
/// - Configures binary frames to arrive as `ArrayBuffer`
/// - Hooks up event listeners to stream incoming messages as `Message`
/// - Awaits the `open` event before returning so the socket is ready to send
pub(crate) async fn connect_wasm(
	url: &Url,
	trust: &PeerTrust,
) -> Result<Socket> {
	if let PeerTrust::PinnedKey(pin) = trust {
		bevybail!(
			"a browser trusts only its own roots, so a socket pinning `{pin}` \
			 connects from a native client"
		);
	}
	let ws = WebSocket::new(&url.to_string()).map_jserr()?;
	ws.set_binary_type(BinaryType::Arraybuffer);

	// Stream of inbound messages
	let (tx, rx) = async_channel::unbounded::<Result<Message>>();

	// onmessage: forward as Message::Text or Message::Binary
	let tx_msg = tx.clone();
	let on_message = Closure::wrap(Box::new(move |e: MessageEvent| {
		let data = e.data();
		let res = if let Some(s) = data.as_string() {
			Ok(Message::Text(s))
		} else if data.is_instance_of::<js_sys::ArrayBuffer>() {
			let buf: js_sys::ArrayBuffer =
				match data.dyn_into::<js_sys::ArrayBuffer>() {
					Ok(b) => b,
					Err(_) => {
						let _ = tx_msg.try_send(Err(bevyhow!(
							"Failed to read ArrayBuffer message"
						)));
						return;
					}
				};
			let arr = js_sys::Uint8Array::new(&buf).to_vec();
			Ok(Message::Binary(Bytes::from(arr)))
		} else if data.is_instance_of::<js_sys::Uint8Array>() {
			let arr: js_sys::Uint8Array =
				match data.dyn_into::<js_sys::Uint8Array>() {
					Ok(a) => a,
					Err(_) => {
						let _ = tx_msg.try_send(Err(bevyhow!(
							"Failed to read Uint8Array message"
						)));
						return;
					}
				};
			Ok(Message::Binary(Bytes::from(arr.to_vec())))
		} else {
			Err(bevyhow!(
				"Unsupported WebSocket message type: {:?}",
				data.js_typeof()
			))
		};
		let _ = tx_msg.try_send(res);
	}) as Box<dyn FnMut(MessageEvent)>);
	ws.set_onmessage(Some(on_message.as_ref().unchecked_ref()));

	// The connect resolves when the socket opens (Ok) or fails before opening
	// (Err): a dial against a down server fires onerror/onclose without ever firing
	// onopen, so resolving only on onopen would await forever — the wasm reconnect
	// hang that left a browser head dead after an agent restart (the native path
	// returns Err here, so it redials). All three handlers share this slot; whichever
	// fires first while it is still pending settles the connect.
	// a oneshot: a bounded channel of one, sent at most once
	let (open_tx, open_rx) = async_channel::bounded::<Result<()>>(1);
	let open_slot = Rc::new(RefCell::new(Some(open_tx)));

	// onerror: fail a still-pending connect, and surface an error into the stream
	let tx_err = tx.clone();
	let open_err = open_slot.clone();
	let on_error = Closure::wrap(Box::new(move |_e: Event| {
		if let Some(open) = open_err.borrow_mut().take() {
			let _ = open.try_send(Err(bevyhow!("WebSocket connect failed")));
		}
		let _ = tx_err.try_send(Err(bevyhow!("WebSocket error event")));
	}) as Box<dyn FnMut(Event)>);
	ws.set_onerror(Some(on_error.as_ref().unchecked_ref()));

	// onclose: fail a still-pending connect (closed before open), else translate to
	// a Close frame and close the stream
	let tx_close = tx.clone();
	let open_close = open_slot.clone();
	let on_close = Closure::wrap(Box::new(move |e: CloseEvent| {
		if let Some(open) = open_close.borrow_mut().take() {
			let _ = open.try_send(Err(bevyhow!(
				"WebSocket closed before open (code {})",
				e.code()
			)));
		}
		let _ = tx_close.try_send(Ok(Message::Close(Some(CloseFrame {
			code: e.code(),
			reason: e.reason(),
		}))));
		// then mark channel as closed
		tx_close.close();
	}) as Box<dyn FnMut(CloseEvent)>);
	ws.set_onclose(Some(on_close.as_ref().unchecked_ref()));

	// onopen: succeed a still-pending connect
	let open_ok = open_slot.clone();
	let on_open = Closure::wrap(Box::new(move |_e: Event| {
		if let Some(open) = open_ok.borrow_mut().take() {
			let _ = open.try_send(Ok(()));
		}
	}) as Box<dyn FnMut(Event)>);
	ws.set_onopen(Some(on_open.as_ref().unchecked_ref()));

	// Await the open-or-fail outcome; a failed dial returns Err so the caller redials
	// with backoff instead of hanging on a dead socket.
	open_rx
		.recv()
		.await
		.map_err(|_| bevyhow!("WebSocket connect channel dropped"))??;

	// We no longer need to retain the on_open closure; removing the handler avoids leaks
	ws.set_onopen(None);

	// Build writer that holds the WebSocket and the closures to keep them alive
	let writer = WasmSocketWriter {
		ws,
		_on_message: Arc::new(on_message),
		_on_error: Arc::new(on_error),
		_on_close: Arc::new(on_close),
		// already opened, no need to keep from drop
		// _on_open: Some(Arc::new(on_open)),
	};

	Ok(Socket::new(rx, writer))
}
#[derive(Clone)]
struct WasmSocketWriter {
	ws: WebSocket,
	// Keep closures from being dropped
	_on_message: Arc<Closure<dyn FnMut(MessageEvent)>>,
	_on_error: Arc<Closure<dyn FnMut(Event)>>,
	_on_close: Arc<Closure<dyn FnMut(CloseEvent)>>,
}

impl WasmSocketWriter {
	/// Clear all event handlers to prevent callbacks after drop
	fn remove_listeners(&self) {
		self.ws.set_onmessage(None);
		self.ws.set_onerror(None);
		self.ws.set_onclose(None);
		self.ws.set_onopen(None);
	}
}

impl Drop for WasmSocketWriter {
	fn drop(&mut self) { self.remove_listeners() }
}

impl SocketWriter for WasmSocketWriter {
	fn send_boxed(&mut self, msg: Message) -> SendBoxedFuture<Result<()>> {
		let res = match msg {
			Message::Text(s) => self.ws.send_with_str(&s).map_jserr(),
			Message::Binary(b) => {
				self.ws.send_with_u8_array(b.as_ref()).map_jserr()
			}
			// Browsers do not expose app-level ping/pong; treat as no-op
			Message::Ping(_) | Message::Pong(_) => Ok(()),
			Message::Close(frame) => match frame {
				Some(CloseFrame { code, reason }) => self
					.ws
					.close_with_code_and_reason(code, &reason)
					.map_jserr(),
				None => self.ws.close().map_jserr(),
			},
		};
		Box::pin(core::future::ready(res))
	}
	fn close_boxed(
		&mut self,
		close: Option<CloseFrame>,
	) -> SendBoxedFuture<Result<()>> {
		let res = match close {
			Some(CloseFrame { code, reason }) => self
				.ws
				.close_with_code_and_reason(code, &reason)
				.map_jserr(),
			None => self.ws.close().map_jserr(),
		};
		// if not yet dropped maybe user wants to listen for an ack,
		// so dont remove_listeners
		Box::pin(core::future::ready(res))
	}
}
