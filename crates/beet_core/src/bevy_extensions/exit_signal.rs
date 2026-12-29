//! [`ExitSignalPlugin`], a runtime ended by a signal as it is by an
//! [`AppExit`].
use crate::prelude::*;
use core::sync::atomic::AtomicI32;
use core::sync::atomic::Ordering;
use core::time::Duration;

/// Ends the runtime by an [`AppExit`] where it is sent `SIGTERM`, ie by a
/// service stopped or a machine shutting down, `SIGINT`, a `Ctrl+C`, or
/// `SIGHUP`, as its terminal goes. So what is ordered before [`AppExitSet`] is
/// done, and what it holds is let go of. One it was started ignoring, as
/// `nohup` and a script's `&` have it, it goes on ignoring.
///
/// A second signal ends it at once, as does one left unanswered for
/// [`ANSWERED_WITHIN`](Self::ANSWERED_WITHIN). However it ends, whoever
/// started it is told that the signal ended it, as if it had handled none.
///
/// Signals are a process's, so this is for the one `App` a binary runs, ie
/// one that launches an entry, and never for a test's.
#[derive(Default)]
pub struct ExitSignalPlugin;

/// The signal this process was asked to end by, `0` for none.
static ASKED_BY: AtomicI32 = AtomicI32::new(0);

impl ExitSignalPlugin {
	/// How long an update may take to see the exit asked for, and the exit to
	/// finish.
	pub const ANSWERED_WITHIN: Duration = Duration::from_secs(10);

	/// Ends the process by the signal that asked it to end, nothing where none
	/// did. A runner calls this once its `App` is done with.
	pub(crate) fn end_as_asked() {
		match ASKED_BY.load(Ordering::SeqCst) {
			0 => {}
			signal => Self::end_by(signal),
		}
	}

	/// Ends the process as `signal` does by default.
	fn end_by(signal: i32) {
		if let Err(err) =
			signal_hook::low_level::emulate_default_handler(signal)
		{
			error!("a signal did not end the runtime: {err}");
		}
	}

	/// The signals that ask a process to end, those it was started ignoring
	/// left so.
	fn handled() -> impl Iterator<Item = i32> {
		[libc::SIGTERM, libc::SIGINT, libc::SIGHUP]
			.into_iter()
			.filter(|signal| !Self::is_ignored(*signal))
	}

	fn is_ignored(signal: i32) -> bool {
		// SAFETY: with no new action given this only writes the current one to
		// `held`, which is as large as it says and valid zeroed
		unsafe {
			let mut held = core::mem::zeroed::<libc::sigaction>();
			libc::sigaction(signal, core::ptr::null(), &mut held) == 0
				&& held.sa_sigaction == libc::SIG_IGN
		}
	}

	/// Has `world` exit at the first signal, on a thread of its own, since the
	/// world's may be busy.
	fn listen(world: AsyncWorld) -> Result {
		let mut signals = signal_hook::iterator::Signals::new(Self::handled())?;
		std::thread::Builder::new()
			.name("exit-signal".into())
			.spawn(move || {
				for signal in signals.forever() {
					if ASKED_BY.swap(signal, Ordering::SeqCst) != 0 {
						Self::end_by(signal);
					}
					let world = world.clone();
					std::thread::spawn(move || {
						async_ext::block_on(world.write_message(
							// what a shell calls an end by this signal
							AppExit::from_code(
								128u8.saturating_add(signal as u8),
							),
						));
					});
					std::thread::spawn(move || {
						std::thread::sleep(Self::ANSWERED_WITHIN);
						Self::end_by(signal);
					});
				}
			})?;
		OK
	}
}

impl Plugin for ExitSignalPlugin {
	fn build(&self, app: &mut App) {
		app.install_types::<AsyncPlugin>();
		let world = app.world().resource::<AsyncWorld>().clone();
		if let Err(err) = Self::listen(world) {
			warn!("a signal ends the runtime with no exit: {err}");
		}
	}
}
