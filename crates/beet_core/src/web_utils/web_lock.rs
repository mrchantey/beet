//! [`WebLock`]: an exclusive Web Lock, held until dropped.

use crate::prelude::*;
use js_sys::Function;
use js_sys::Promise;
use js_sys::Reflect;
use wasm_bindgen::JsCast;
use wasm_bindgen::JsValue;
use wasm_bindgen::closure::Closure;
use wasm_bindgen_futures::JsFuture;

/// An exclusive [Web Lock](https://developer.mozilla.org/en-US/docs/Web/API/Web_Locks_API)
/// on a name, shared by every page and worker of the origin, released when
/// dropped.
///
/// Read through the global scope's `navigator`, so a tab and a worker take
/// the same locks.
pub struct WebLock {
	/// Resolves the promise the lock manager holds the lock for.
	release: Function,
}

impl WebLock {
	/// Wait for the lock on `name`, in the order it was asked for. One dropped
	/// while it waits, ie by a cancelled task, passes the lock on when granted.
	///
	/// ## Errors
	/// Errors where this scope has no lock manager (an insecure origin, a
	/// runtime outside the browser), or where it refuses the request.
	pub async fn acquire(name: &str) -> Result<Self> {
		let locks =
			Self::manager().ok_or_else(|| bevyhow!("web locks: not supported"))?;
		let request: Function = Reflect::get(&locks, &"request".into())
			.map_jserr()?
			.dyn_into()
			.map_err(|_| bevyhow!("web locks: `request` is not a function"))?;
		let (sender, receiver) = async_channel::bounded::<Self>(1);
		// the grant: held for as long as the promise it returns is pending, sent
		// as the lock itself, so one nobody receives is dropped and released
		let granted = Closure::once_into_js(move |_lock: JsValue| {
			Promise::new(&mut |release, _reject| {
				sender.try_send(Self { release }).ok();
			})
		});
		let requested: Promise = request
			.call2(&locks, &JsValue::from_str(name), &granted)
			.map_jserr()?
			.unchecked_into();
		// settles only once released, so settling first means refused
		let refused = async {
			match JsFuture::from(requested).await {
				Ok(_) => bevybail!("web locks: `{name}` settled before its grant"),
				Err(err) => bevybail!("web locks: `{name}` refused: {err:?}"),
			}
		};
		let granted = async {
			receiver
				.recv()
				.await
				.map_err(|_| bevyhow!("web locks: `{name}` was never granted"))
		};
		futures_lite::future::or(granted, refused).await
	}

	/// Whether this scope has a lock manager: a secure context's page or
	/// worker does, an insecure origin's does not.
	pub fn is_supported() -> bool { Self::manager().is_some() }

	/// This scope's `navigator.locks`, where it has one.
	fn manager() -> Option<JsValue> {
		Reflect::get(&js_sys::global(), &"navigator".into())
			.and_then(|navigator| Reflect::get(&navigator, &"locks".into()))
			.ok()
			.filter(|locks| !locks.is_undefined() && !locks.is_null())
	}
}

impl Drop for WebLock {
	fn drop(&mut self) { self.release.call0(&JsValue::UNDEFINED).ok(); }
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	/// A second request waits for the first lock's release.
	#[crate::test(browser)]
	async fn serializes_holders() {
		let first = WebLock::acquire("beet-test:web-lock").await.unwrap();
		let order = Store::<Vec<u8>>::default();
		let second = async_ext::spawn_local({
			let order = order.clone();
			async move {
				let _lock =
					WebLock::acquire("beet-test:web-lock").await.unwrap();
				order.push(2);
			}
		});
		time_ext::sleep(Duration::from_millis(50)).await;
		order.push(1);
		drop(first);
		second.await;
		order.get().xpect_eq(vec![1, 2]);
	}

	/// REGRESSION: a request cancelled as it waited was granted the lock with
	/// nobody to release it, so no other was ever granted it.
	#[crate::test(browser)]
	async fn a_cancelled_request_passes_the_lock_on() {
		let name = "beet-test:web-lock-cancelled";
		let first = WebLock::acquire(name).await.unwrap();
		futures_lite::future::poll_once(core::pin::pin!(WebLock::acquire(
			name
		)))
		.await
		.is_none()
		.xpect_true();
		drop(first);
		async_ext::timeout(Duration::from_secs(5), WebLock::acquire(name))
			.await
			.unwrap()
			.unwrap();
	}
}
