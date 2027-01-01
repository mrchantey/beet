use crate::prelude::*;

cfg_if! {
	if #[cfg(all(feature = "bevy_multithreaded", not(target_arch = "wasm32")))] {
		use bevy::platform::cell::SyncCell as Inner;
	} else if #[cfg(feature = "std")] {
		use send_wrapper::SendWrapper as Inner;
	} else {
		/// Stands in for `SendWrapper`, which needs `std::thread`.
		struct Inner<T>(T);
		// SAFETY: without `std` bevy runs single-threaded, so nothing is ever
		// sent or shared between threads
		unsafe impl<T> Send for Inner<T> {}
		unsafe impl<T> Sync for Inner<T> {}
		impl<T> Inner<T> {
			fn new(value: T) -> Self { Self(value) }
		}
		impl<T> core::ops::DerefMut for Inner<T> {
			fn deref_mut(&mut self) -> &mut T { &mut self.0 }
		}
		impl<T> core::ops::Deref for Inner<T> {
			type Target = T;
			fn deref(&self) -> &T { &self.0 }
		}
	}
}

/// A [`MaybeSend`] value held where a `Send + Sync` one is asked for, ie in a
/// [`Component`], reached through `&mut` alone.
///
/// In a multi-threaded native build the value is `Send`, so the cell goes
/// wherever its holder does: a worker's value may be inserted, and its tasks
/// then run, by the thread holding the world. Any other build polls everything
/// on one thread, where a value reached from a second one panics.
///
/// Decided here, by the flag [`MaybeSend`] is, since a dependent crate's own
/// copy of that flag may be off while this crate's is on.
pub struct MaybeSendCell<T>(Inner<T>);

impl<T: MaybeSend> MaybeSendCell<T> {
	/// Hold `value`.
	pub fn new(value: T) -> Self { Self(Inner::new(value)) }

	/// The value.
	pub fn get(&mut self) -> &mut T {
		cfg_if! {
			if #[cfg(all(feature = "bevy_multithreaded", not(target_arch = "wasm32")))] {
				self.0.get()
			} else {
				&mut *self.0
			}
		}
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	/// Sharing it between threads is what a [`Component`] asks, whether or not
	/// its value may be shared.
	#[crate::test]
	fn holds_a_value_that_is_not_sync() {
		fn shared<T: 'static + Send + Sync>(value: T) -> T { value }
		let mut cell = shared(MaybeSendCell::new(core::cell::Cell::new(1)));
		cell.get().set(2);
		cell.get().get().xpect_eq(2);
	}

	#[cfg(all(feature = "bevy_multithreaded", not(target_arch = "wasm32")))]
	#[crate::test]
	fn crosses_threads() {
		let mut cell = MaybeSendCell::new(core::cell::Cell::new(1));
		std::thread::spawn(move || cell.get().get())
			.join()
			.unwrap()
			.xpect_eq(1);
	}
}
