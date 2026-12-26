//! [`PidFd`], a process held by a descriptor.
use std::io;
use std::os::fd::AsFd;
use std::os::fd::AsRawFd;
use std::os::fd::BorrowedFd;
use std::os::fd::FromRawFd;
use std::os::fd::OwnedFd;

/// A process's pidfd, which signals that process alone however long it is
/// held, unlike its pid, which is free for reuse once it is reaped. It reads
/// as ready once the process has exited.
#[derive(Debug)]
pub struct PidFd(OwnedFd);

impl PidFd {
	/// Opens `pid`'s pidfd, `None` where the kernel has none (before 5.3).
	pub fn open(pid: u32) -> Option<Self> {
		// SAFETY: `pidfd_open` takes a pid and no flags, and answers a new
		// file descriptor this process owns, or -1
		let fd = unsafe {
			libc::syscall(libc::SYS_pidfd_open, pid as libc::pid_t, 0)
		};
		// SAFETY: a nonnegative answer is a descriptor no one else holds
		(fd >= 0).then(|| Self(unsafe { OwnedFd::from_raw_fd(fd as i32) }))
	}

	/// Sends `SIGKILL`, a no-op once the process is reaped.
	pub fn kill(&self) {
		// SAFETY: a valid pidfd, a signal number, no siginfo and no flags
		unsafe {
			libc::syscall(
				libc::SYS_pidfd_send_signal,
				self.0.as_raw_fd(),
				libc::SIGKILL,
				core::ptr::null::<libc::siginfo_t>(),
				0u32,
			);
		}
	}

	/// This descriptor, resolving as its process exits.
	///
	/// ## Errors
	/// Errors where the reactor cannot watch it.
	pub fn into_async(self) -> io::Result<async_io::Async<Self>> {
		async_io::Async::new_nonblocking(self)
	}
}

impl AsFd for PidFd {
	fn as_fd(&self) -> BorrowedFd<'_> { self.0.as_fd() }
}
