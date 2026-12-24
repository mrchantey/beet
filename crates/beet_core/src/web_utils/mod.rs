//! Browser and WebAssembly utilities for DOM manipulation and JS interop.
//!
//! Wrappers own their browser resources, a listener or timer released in
//! `Drop`, so a call site never holds a raw `Closure`.
//!
//! Only [`Timeout`] is no_std, the timer behind `time_ext::sleep`; the rest use
//! `std` paths and the `std`-gated channels and `send_wrapper` they build on.
//!
//! # Modules
//!
//! - [`document_ext`] - Helpers for creating and querying DOM elements
//! - [`search_params_ext`] - URL query string manipulation
//! - [`js_runtime`] - Deno/browser runtime bindings for file I/O and environment

mod timeout;
pub use self::timeout::*;

crate::cfg_if! {
	if #[cfg(feature = "std")] {
		mod animation_frame;
		pub use self::animation_frame::*;
		mod html_event_listener;
		pub use self::html_event_listener::*;
		mod interval;
		pub use self::interval::*;
		/// Runtime bindings for Deno/browser environments.
		pub mod js_runtime;
		mod mutation_listener;
		pub use self::mutation_listener::*;
		mod readable_stream;
		pub use self::readable_stream::*;
		mod recv_stream;
		pub(crate) use recv_stream::RecvStream;
		mod resize_listener;
		pub use self::resize_listener::*;
		/// URL query string reading and writing utilities.
		pub mod search_params_ext;
		mod time_ext;
		pub use self::time_ext::*;
		mod web_clipboard;
		pub use self::web_clipboard::*;
		mod web_channel;
		pub use self::web_channel::*;
		mod web_lock;
		pub use self::web_lock::*;
		mod web_signing_key;
		pub use self::web_signing_key::*;
		mod result;
		pub use result::*;
		mod closure;
		pub use closure::*;
		/// Document-level DOM helpers for element creation and queries.
		pub mod document_ext;
	}
}

// the canvas surface a winit-less browser render boot draws into; needs the
// bevy window-types layer (`RawHandleWrapper`) and the id-only web handles.
#[cfg(all(feature = "std", feature = "bevy_window"))]
mod wasm_canvas;
#[cfg(all(feature = "std", feature = "bevy_window"))]
pub use self::wasm_canvas::*;
