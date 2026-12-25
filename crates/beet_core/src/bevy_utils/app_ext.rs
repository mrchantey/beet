//! Free-function utilities for [`App`] that are too niche to live on the
//! [`BeetCoreAppExt`](crate::prelude::BeetCoreAppExt) extension trait.

use crate::prelude::*;
use bevy::prelude::*;

/// Drives `app` frame-by-frame until `cond` holds (checked before each update),
/// ticking the async runtime between frames, up to a safety cap. Returns whether
/// the condition was met.
///
/// Unlike [`App::update_async`](crate::prelude::BeetCoreAppExt::update_async),
/// which settles to idle, this stops at a concrete world condition, so it drives
/// a *parked* task that never goes idle (eg an http/socket server holding its
/// accept loop open) to an observable state. The cap fails fast on a never-met
/// condition rather than hanging, notably on the wasm event loop where settling
/// to idle would burn the frame budget. See [`AsyncRunner::tick`].
pub async fn update_until(
	app: &mut App,
	mut cond: impl FnMut(&mut World) -> bool,
) -> bool {
	// guard against a condition that never holds (eg a misbehaving server)
	const MAX_FRAMES: usize = 10_000;
	for _ in 0..MAX_FRAMES {
		if cond(app.world_mut()) {
			return true;
		}
		app.update();
		AsyncRunner::tick(app.world()).await;
	}
	cond(app.world_mut())
}

/// Like [`update_until`], but bounded by wall-clock time rather than a frame
/// count, sleeping briefly between frames. Use when the awaited condition
/// depends on real time passing (eg a reconnect backoff or an external
/// process), where `update_until`'s frame cap would burn out in milliseconds.
///
/// A frame held up past 100 ms counts as that long: whatever else shares the
/// thread, ie the other tests of a suite, takes none of the time to wait.
#[cfg(feature = "std")]
pub async fn update_until_timeout(
	app: &mut App,
	mut cond: impl FnMut(&mut World) -> bool,
	timeout: Duration,
) -> bool {
	const MAX_FRAME: Duration = Duration::from_millis(100);
	let mut waited = Duration::ZERO;
	while waited < timeout {
		let frame = Instant::now();
		if cond(app.world_mut()) {
			return true;
		}
		app.update();
		AsyncRunner::tick(app.world()).await;
		time_ext::sleep_millis(10).await;
		waited += frame.elapsed().min(MAX_FRAME);
	}
	cond(app.world_mut())
}

/// Drives `app` for exactly `frames` frames, ticking the async runtime between
/// each.
///
/// The counterpart to [`update_until`] for proving a negative: that a parked run
/// really stays parked. Settling to idle cannot express this, because a facet
/// holding the run open never goes idle, so
/// [`AsyncRunner::settle_async_tasks`] would burn its whole safety cap.
pub async fn update_frames(app: &mut App, frames: usize) {
	for _ in 0..frames {
		app.update();
		AsyncRunner::tick(app.world()).await;
	}
}

#[cfg(test)]
#[cfg(not(target_arch = "wasm32"))]
mod test {
	use super::*;

	/// REGRESSION: a suite's other tests holding the thread past the timeout
	/// ended the wait after one frame.
	#[crate::test]
	async fn a_held_thread_is_not_waited_for() {
		const TIMEOUT: Duration = Duration::from_millis(500);
		let mut app = App::new();
		app.add_plugins((MinimalPlugins, AsyncPlugin));
		let mut frames = 0;
		let wait = update_until_timeout(
			&mut app,
			|_| {
				frames += 1;
				frames > 3
			},
			TIMEOUT,
		);
		// polled as the wait first sleeps
		let hold = async { std::thread::sleep(TIMEOUT + TIMEOUT / 5) };
		futures_lite::future::zip(wait, hold).await.0.xpect_true();
	}
}
