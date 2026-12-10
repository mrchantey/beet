//! A cancelable `setTimeout` future.
use alloc::rc::Rc;
use core::cell::RefCell;
use core::pin::Pin;
use core::task::Context;
use core::task::Poll;
use core::task::Waker;
use core::time::Duration;
use js_sys::Function;
use js_sys::Reflect;
use wasm_bindgen::JsCast;
use wasm_bindgen::JsValue;
use wasm_bindgen::closure::Closure;

/// Resolves once a `setTimeout` fires, clearing it on `Drop`.
///
/// A dropped `JsFuture` frees its callbacks only when its promise settles, so a
/// timer raced and abandoned in a host that then cancels it, ie a Cloudflare
/// Worker ending its request, would leak them.
pub struct Timeout {
	/// What `setTimeout` returned: a number, or an object in Node.
	handle: JsValue,
	state: Rc<RefCell<TimeoutState>>,
	/// Held for as long as the host may call it.
	_callback: Closure<dyn FnMut()>,
}

#[derive(Default)]
struct TimeoutState {
	fired: bool,
	waker: Option<Waker>,
}

impl Timeout {
	/// Starts a timer firing after `duration`, at millisecond precision.
	pub fn new(duration: Duration) -> Self {
		let state = Rc::new(RefCell::new(TimeoutState::default()));
		let fired = state.clone();
		let callback = Closure::<dyn FnMut()>::new(move || {
			let waker = {
				let mut state = fired.borrow_mut();
				state.fired = true;
				state.waker.take()
			};
			if let Some(waker) = waker {
				waker.wake();
			}
		});
		let handle = Self::global("setTimeout")
			.call2(
				&JsValue::NULL,
				callback.as_ref(),
				&JsValue::from(duration.as_millis() as i32),
			)
			.expect("call setTimeout");
		Self {
			handle,
			state,
			_callback: callback,
		}
	}

	/// A timer function of the *global* object, by reflection rather than
	/// through `web_sys::window()`: a Cloudflare Worker (and other non-DOM
	/// hosts) has no `window`, while these live on `globalThis` in every JS
	/// host. Reflection (vs a `#[wasm_bindgen] extern`) also avoids a duplicate
	/// `__wbindgen_describe___wbg_setTimeout` symbol when a `--lib` wasm test
	/// links this crate twice (cfg(test) + rlib).
	fn global(name: &str) -> Function {
		Reflect::get(&js_sys::global(), &name.into())
			.ok()
			.and_then(|func| func.dyn_into().ok())
			.unwrap_or_else(|| panic!("globalThis.{name} is not a function"))
	}
}

impl Future for Timeout {
	type Output = ();

	fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<()> {
		let mut state = self.state.borrow_mut();
		if state.fired {
			Poll::Ready(())
		} else {
			state.waker = Some(cx.waker().clone());
			Poll::Pending
		}
	}
}

impl Drop for Timeout {
	fn drop(&mut self) {
		if !self.state.borrow().fired {
			Self::global("clearTimeout")
				.call1(&JsValue::NULL, &self.handle)
				.ok();
		}
	}
}

#[cfg(all(test, feature = "std"))]
mod test {
	use super::*;
	use crate::prelude::*;

	/// The callback owns a clone of the state until it is dropped.
	#[crate::test]
	async fn clears_on_drop() {
		let timeout = Timeout::new(Duration::from_millis(5));
		let state = timeout.state.clone();
		drop(timeout);
		Rc::strong_count(&state).xpect_eq(1);
		time_ext::sleep_millis(20).await;
		state.borrow().fired.xpect_false();
	}
}
