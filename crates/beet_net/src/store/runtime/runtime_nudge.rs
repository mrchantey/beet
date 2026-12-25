//! [`RuntimeNudge`]: how a write tells whatever syncs it that there is one.
use alloc::sync::Arc;
use beet_core::prelude::*;
use bevy::platform::sync::Mutex;
use bevy::platform::sync::PoisonError;
use core::task::Poll;
use core::task::Waker;

/// On the tables a user's records are kept in on this device, while something
/// brings them together with the package's runtime ([`RuntimeSync`]): a write
/// of one [nudges](Self::nudge) it, so the runtime has the change at once
/// rather than when it is next asked. Nudges made while none waits are one.
///
/// [`RuntimeSync`]: crate::prelude::RuntimeSync
#[derive(Debug, Default, Clone, Component)]
pub struct RuntimeNudge(Arc<Mutex<Nudged>>);

#[derive(Debug, Default)]
struct Nudged {
	/// Whether a write was made since the last wait.
	is_nudged: bool,
	/// The one waiting.
	waker: Option<Waker>,
}

impl RuntimeNudge {
	/// Say a write was made.
	pub fn nudge(&self) {
		let waker = {
			let mut nudged =
				self.0.lock().unwrap_or_else(PoisonError::into_inner);
			nudged.is_nudged = true;
			nudged.waker.take()
		};
		if let Some(waker) = waker {
			waker.wake();
		}
	}

	/// Resolves once a write was made since the last wait resolved. One waits
	/// at a time.
	pub fn nudged(&self) -> impl 'static + Send + Unpin + Future<Output = ()> {
		let nudged = self.0.clone();
		core::future::poll_fn(move |cx| {
			let mut nudged =
				nudged.lock().unwrap_or_else(PoisonError::into_inner);
			match core::mem::take(&mut nudged.is_nudged) {
				true => Poll::Ready(()),
				false => {
					nudged.waker = Some(cx.waker().clone());
					Poll::Pending
				}
			}
		})
	}

	/// Whether `other` is this very one.
	pub fn same(&self, other: &Self) -> bool { Arc::ptr_eq(&self.0, &other.0) }
}
