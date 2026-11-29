//! Scoped synchronous callbacks and construction helpers for wasm-bindgen closures.

use crate::prelude::*;
use extend::ext;
use js_sys::Function;
use wasm_bindgen::JsCast;
use wasm_bindgen::JsValue;
use wasm_bindgen::closure::Closure;
use wasm_bindgen::closure::IntoWasmClosure;
use wasm_bindgen::closure::ScopedClosure;
use wasm_bindgen::closure::WasmClosure;

/// Calls Rust once through a synchronous JavaScript callback.
///
/// The callback borrows its captures until the JavaScript call returns, then
/// is invalidated. A Rust error throws in JavaScript and is returned unchanged
/// to Rust, preserving typed errors across transaction rollback.
pub struct JsSyncCallback;

impl JsSyncCallback {
	/// Invokes `func` through the callback passed to `invoke`.
	///
	/// Throws on a second callback invocation. Returns an error if `func`
	/// fails, JavaScript throws, or the callback never runs. The callback
	/// must run synchronously.
	pub fn call<T>(
		func: impl FnOnce() -> Result<T>,
		invoke: impl FnOnce(&Function) -> Result<JsValue, JsValue>,
	) -> Result<T> {
		let mut func = Some(func);
		let mut output = None;
		let invoked = {
			let mut callback = || -> Result<(), JsValue> {
				let Some(func) = func.take() else {
					return Err(js_sys::Error::new(
						"callback called more than once",
					)
					.into());
				};
				let result = func();
				let failed = result.is_err();
				output = Some(result);
				if failed {
					Err(js_sys::Error::new("Rust callback failed").into())
				} else {
					Ok(())
				}
			};
			// No captured state is reused after a panic. Dropping the scope
			// invalidates even a callback retained by JavaScript.
			let closure =
				ScopedClosure::borrow_mut_assert_unwind_safe(&mut callback);
			invoke(closure.as_ref().unchecked_ref())
		};
		match output {
			Some(Err(err)) => Err(err),
			Some(Ok(value)) => {
				invoked.map_jserr()?;
				Ok(value)
			}
			None => {
				invoked.map_jserr()?;
				bevybail!("JavaScript did not call the synchronous callback")
			}
		}
	}
}

/// Extension trait for creating single-argument wasm closures.
#[ext]
pub impl<T1, T2> Closure<dyn FnMut(T1) -> T2> {
	/// Creates a new closure without explicit type annotations.
	///
	/// Equivalent to [`Closure::new`] but with better type inference.
	fn from_func<F>(func: F) -> Self
	where
		dyn FnMut(T1) -> T2: WasmClosure,
		F: IntoWasmClosure<dyn FnMut(T1) -> T2> + 'static,
	{
		Closure::new(func)
	}
}

/// Extension trait for creating zero-argument wasm closures.
#[ext]
pub impl<T2> Closure<dyn FnMut() -> T2> {
	/// Creates a new zero-argument closure without explicit type annotations.
	///
	/// Equivalent to [`Closure::new`] but with better type inference.
	fn from_func_no_args<F>(func: F) -> Self
	where
		dyn FnMut() -> T2: WasmClosure,
		F: IntoWasmClosure<dyn FnMut() -> T2> + 'static,
	{
		Closure::new(func)
	}
}

#[cfg(test)]
mod test {
	use super::*;

	#[crate::test]
	fn callback_borrows_and_is_invalidated() {
		let mut calls = 0;
		let mut retained = None;
		JsSyncCallback::call(
			|| {
				calls += 1;
				Ok(42)
			},
			|callback| {
				retained = Some(callback.clone());
				callback.call0(&JsValue::UNDEFINED)
			},
		)
		.unwrap()
		.xpect_eq(42);
		retained
			.unwrap()
			.call0(&JsValue::UNDEFINED)
			.is_err()
			.xpect_true();
		calls.xpect_eq(1);
	}

	#[crate::test]
	fn callback_preserves_typed_error() {
		#[derive(Debug, thiserror::Error)]
		#[error("rollback reason")]
		struct Rollback;

		let mut threw = false;
		let err = JsSyncCallback::call::<()>(
			|| Err(Rollback.into()),
			|callback| {
				let result = callback.call0(&JsValue::UNDEFINED);
				threw = result.is_err();
				result
			},
		)
		.unwrap_err();
		threw.xpect_true();
		err.downcast_ref::<Rollback>().is_some().xpect_true();
	}

	#[crate::test]
	fn callback_requires_one_successful_invocation() {
		JsSyncCallback::call(|| Ok(()), |_| Ok(JsValue::UNDEFINED))
			.unwrap_err()
			.to_string()
			.xpect_contains("did not call");
		JsSyncCallback::call(
			|| Ok(()),
			|callback| {
				callback.call0(&JsValue::UNDEFINED)?;
				callback.call0(&JsValue::UNDEFINED)
			},
		)
		.unwrap_err()
		.to_string()
		.xpect_contains("more than once");
		JsSyncCallback::call(
			|| Ok(()),
			|callback| {
				callback.call0(&JsValue::UNDEFINED)?;
				Err(js_sys::Error::new("commit failed").into())
			},
		)
		.unwrap_err()
		.to_string()
		.xpect_contains("commit failed");
	}
}
