//! [`SessionLeader`], a program started at the head of a terminal's session
//! without a copy of this process.
use crate::prelude::*;
use std::collections::BTreeMap;
use std::ffi::CString;
use std::ffi::OsStr;
use std::ffi::OsString;
use std::io;
use std::mem::MaybeUninit;
use std::os::fd::AsRawFd;
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::path::PathBuf;
use std::process::Command;
use std::process::ExitStatus;

/// A child process leading a session of its own, a terminal the session's
/// controlling one.
///
/// It is started by `posix_spawn`. A [`Command`] told to run anything before
/// its exec, as making a terminal the controlling one is, forks instead, and
/// Linux refuses a fork where one mapping of the parent's is larger than the
/// machine's memory, however little of it is used: a model mapped in, or the
/// stacks of a few dozen threads side by side.
///
/// Dropped before it exits it is killed and reaped, unless it was started to
/// outlive this process ([`spawn_apart`](Self::spawn_apart)): it runs on.
pub(super) struct SessionLeader {
	pid: libc::pid_t,
	/// Ready once it exits, `None` where the kernel has no pidfds.
	exit: Option<async_io::Async<PidFd>>,
	/// How it exited, `Some` once it is reaped and its pid free for another.
	status: Option<ExitStatus>,
	/// Whether it is left running where this is dropped.
	is_apart: bool,
}

impl SessionLeader {
	/// How often a kernel with no pidfd is asked whether it has exited.
	const POLL: Duration = Duration::from_millis(10);
	/// Where a program is looked for with no `PATH` to say.
	const DEFAULT_PATH: &'static str = "/bin:/usr/bin";

	/// Starts `command` with `terminal` as its stdin, stdout and stderr, the
	/// program, arguments, environment and directory those the command names.
	/// Every signal does what it does by default and none is blocked.
	///
	/// ## Errors
	/// Errors where it does not start, as [`Command::spawn`] would.
	pub fn spawn(command: &Command, terminal: OwnedFd) -> io::Result<Self> {
		// opened by its descriptor, which another mount of `/dev/pts` has no
		// say in, and with no `O_NOCTTY`: a leader with no controlling
		// terminal takes the first it opens
		let path = format!("/proc/self/fd/{}", terminal.as_raw_fd());
		Self::spawn_with(command, |actions| {
			actions.open(libc::STDIN_FILENO, &c_string(path)?)?;
			actions.duplicate(libc::STDIN_FILENO, libc::STDOUT_FILENO)?;
			actions.duplicate(libc::STDIN_FILENO, libc::STDERR_FILENO)
		})
	}

	/// Starts `command` with no terminal, its stdin empty and its stdout and
	/// stderr `output`, to run on however this process ends.
	///
	/// ## Errors
	/// As [`spawn`](Self::spawn).
	pub fn spawn_apart(command: &Command, output: OwnedFd) -> io::Result<Self> {
		let mut leader = Self::spawn_with(command, |actions| {
			actions.open(libc::STDIN_FILENO, &c_string("/dev/null")?)?;
			actions.duplicate(output.as_raw_fd(), libc::STDOUT_FILENO)?;
			actions.duplicate(output.as_raw_fd(), libc::STDERR_FILENO)
		})?;
		leader.is_apart = true;
		leader.xok()
	}

	fn spawn_with(
		command: &Command,
		stdio: impl FnOnce(&mut FileActions) -> io::Result<()>,
	) -> io::Result<Self> {
		let envs = Self::environment(command);
		let program = c_string(Self::find(command, &envs)?)?;
		let args = core::iter::once(command.get_program())
			.chain(command.get_args())
			.map(c_string)
			.collect::<io::Result<Vec<_>>>()?;
		let envs = envs
			.into_iter()
			.map(|(mut pair, value)| {
				pair.push("=");
				pair.push(value);
				c_string(pair)
			})
			.collect::<io::Result<Vec<_>>>()?;

		let mut actions = FileActions::new()?;
		if let Some(dir) = command.get_current_dir() {
			actions.change_dir(&c_string(dir)?)?;
		}
		stdio(&mut actions)?;
		let attributes = SpawnAttributes::leading_a_session()?;

		let args = null_ended(&args);
		let envs = null_ended(&envs);
		let mut pid = 0;
		// SAFETY: every pointer is to a value alive for the call, the arrays
		// each ended by a null
		check(unsafe {
			libc::posix_spawn(
				&mut pid,
				program.as_ptr(),
				actions.0.as_ptr(),
				attributes.0.as_ptr(),
				args.as_ptr(),
				envs.as_ptr(),
			)
		})?;
		Self {
			pid,
			exit: PidFd::open(pid as u32)
				.and_then(|pidfd| pidfd.into_async().ok()),
			status: None,
			is_apart: false,
		}
		.xok()
	}

	/// The process's id.
	pub fn id(&self) -> u32 { self.pid as u32 }

	/// Waits for it to exit, keeping its status where this is dropped and
	/// asked again.
	pub async fn status(&mut self) -> Result<ExitStatus> {
		loop {
			if let Some(status) = self.reap()? {
				return status.xok();
			}
			match &self.exit {
				Some(exit) => exit.readable().await?,
				None => time_ext::sleep(Self::POLL).await,
			}
		}
	}

	/// Its status where it has exited.
	fn reap(&mut self) -> io::Result<Option<ExitStatus>> {
		if self.status.is_none() {
			self.status = Self::wait(self.pid, libc::WNOHANG)?;
		}
		self.status.xok()
	}

	/// The status of the unreaped child `pid`, `None` where it still runs and
	/// `flags` say not to wait.
	fn wait(
		pid: libc::pid_t,
		flags: libc::c_int,
	) -> io::Result<Option<ExitStatus>> {
		let mut status = 0;
		loop {
			// SAFETY: writes one integer, alive for the call
			match unsafe { libc::waitpid(pid, &mut status, flags) } {
				0 => return None.xok(),
				-1 => {
					let err = io::Error::last_os_error();
					if err.kind() != io::ErrorKind::Interrupted {
						return Err(err);
					}
				}
				_ => return Some(ExitStatus::from_raw(status)).xok(),
			}
		}
	}

	/// This process's environment as `command` changes it.
	fn environment(command: &Command) -> BTreeMap<OsString, OsString> {
		let mut envs = std::env::vars_os().collect::<BTreeMap<_, _>>();
		for (key, value) in command.get_envs() {
			match value {
				Some(value) => envs.insert(key.into(), value.into()),
				None => envs.remove(key),
			};
		}
		envs
	}

	/// Where `command`'s program is, a bare name looked for on the `PATH` it
	/// is given in `envs`.
	fn find(
		command: &Command,
		envs: &BTreeMap<OsString, OsString>,
	) -> io::Result<OsString> {
		let program = command.get_program();
		if program.as_bytes().contains(&b'/') {
			return program.to_owned().xok();
		}
		let path = envs
			.get(OsStr::new("PATH"))
			.map(OsString::as_os_str)
			.unwrap_or(OsStr::new(Self::DEFAULT_PATH));
		let dir = command.get_current_dir().unwrap_or(Path::new(""));
		let mut refused = libc::ENOENT;
		for found in std::env::split_paths(path)
			// an empty entry is the directory it starts in
			.map(|entry| match entry.as_os_str().is_empty() {
				true => PathBuf::from("."),
				false => entry,
			})
			.map(|entry| entry.join(program))
			.filter(|found| dir.join(found).is_file())
		{
			let place = c_string(dir.join(&found))?;
			// SAFETY: reads one C string, alive for the call
			match unsafe { libc::access(place.as_ptr(), libc::X_OK) } {
				0 => return found.into_os_string().xok(),
				_ => refused = libc::EACCES,
			}
		}
		Err(io::Error::from_raw_os_error(refused))
	}
}

impl Drop for SessionLeader {
	fn drop(&mut self) {
		if !matches!(self.reap(), Ok(None)) {
			return;
		}
		let pid = self.pid;
		if self.is_apart {
			return;
		}
		// SAFETY: takes a process id and a signal, the id its own until it is
		// reaped
		unsafe { libc::kill(pid, libc::SIGKILL) };
		// it is gone once the kernel lets it be, which nothing here waits on
		if matches!(self.reap(), Ok(None)) {
			blocking::unblock(move || Self::wait(pid, 0)).detach();
		}
	}
}

/// What a spawned child does with its descriptors before its program runs.
struct FileActions(MaybeUninit<libc::posix_spawn_file_actions_t>);

impl FileActions {
	fn new() -> io::Result<Self> {
		let mut actions = MaybeUninit::uninit();
		// SAFETY: initializes what it is given
		check(unsafe {
			libc::posix_spawn_file_actions_init(actions.as_mut_ptr())
		})?;
		Self(actions).xok()
	}

	/// Starts it in `dir`.
	fn change_dir(&mut self, dir: &CString) -> io::Result<()> {
		// SAFETY: initialized by `new`, and copies the string
		check(unsafe {
			libc::posix_spawn_file_actions_addchdir_np(
				self.0.as_mut_ptr(),
				dir.as_ptr(),
			)
		})
	}

	/// Opens `path` as `fd`, to read and write.
	fn open(&mut self, fd: libc::c_int, path: &CString) -> io::Result<()> {
		// SAFETY: initialized by `new`, and copies the string
		check(unsafe {
			libc::posix_spawn_file_actions_addopen(
				self.0.as_mut_ptr(),
				fd,
				path.as_ptr(),
				libc::O_RDWR,
				0,
			)
		})
	}

	/// Makes `to` the same as `fd`.
	fn duplicate(
		&mut self,
		fd: libc::c_int,
		to: libc::c_int,
	) -> io::Result<()> {
		// SAFETY: initialized by `new`
		check(unsafe {
			libc::posix_spawn_file_actions_adddup2(self.0.as_mut_ptr(), fd, to)
		})
	}
}

impl Drop for FileActions {
	fn drop(&mut self) {
		// SAFETY: initialized by `new`, and used no more
		unsafe { libc::posix_spawn_file_actions_destroy(self.0.as_mut_ptr()) };
	}
}

/// How a spawned child starts.
struct SpawnAttributes(MaybeUninit<libc::posix_spawnattr_t>);

impl SpawnAttributes {
	/// At the head of a session of its own, blocking no signal, and with the
	/// default action for each a terminal sends and for a broken pipe, which
	/// this process or a script's background it was started in may ignore.
	fn leading_a_session() -> io::Result<Self> {
		let mut attributes = MaybeUninit::uninit();
		// SAFETY: initializes what it is given
		check(unsafe { libc::posix_spawnattr_init(attributes.as_mut_ptr()) })?;
		let mut attributes = Self(attributes);
		let place = attributes.0.as_mut_ptr();
		let mut signals = MaybeUninit::<libc::sigset_t>::uninit();
		// SAFETY: the attributes are initialized above, and the set by
		// `sigemptyset` before anything reads it
		unsafe {
			libc::sigemptyset(signals.as_mut_ptr());
			check(libc::posix_spawnattr_setsigmask(place, signals.as_ptr()))?;
			for signal in [
				libc::SIGHUP,
				libc::SIGINT,
				libc::SIGQUIT,
				libc::SIGTERM,
				libc::SIGCHLD,
				libc::SIGCONT,
				libc::SIGTSTP,
				libc::SIGTTIN,
				libc::SIGTTOU,
				libc::SIGPIPE,
			] {
				libc::sigaddset(signals.as_mut_ptr(), signal);
			}
			check(libc::posix_spawnattr_setsigdefault(
				place,
				signals.as_ptr(),
			))?;
			check(libc::posix_spawnattr_setflags(
				place,
				// a `c_int` or a `c_short` by the version of `libc`
				libc::POSIX_SPAWN_SETSID as libc::c_short
					| libc::POSIX_SPAWN_SETSIGMASK as libc::c_short
					| libc::POSIX_SPAWN_SETSIGDEF as libc::c_short,
			))?;
		}
		attributes.xok()
	}
}

impl Drop for SpawnAttributes {
	fn drop(&mut self) {
		// SAFETY: initialized by `leading_a_session`, and used no more
		unsafe { libc::posix_spawnattr_destroy(self.0.as_mut_ptr()) };
	}
}

/// The error a `posix_spawn` call answers with, zero being none.
fn check(answer: libc::c_int) -> io::Result<()> {
	match answer {
		0 => Ok(()),
		code => Err(io::Error::from_raw_os_error(code)),
	}
}

/// `text` as C reads it.
fn c_string(text: impl AsRef<OsStr>) -> io::Result<CString> {
	CString::new(text.as_ref().as_bytes())?.xok()
}

/// `strings` as the null ended array C reads, for as long as they live.
fn null_ended(strings: &[CString]) -> Vec<*mut libc::c_char> {
	strings
		.iter()
		.map(|string| string.as_ptr().cast_mut())
		.chain([core::ptr::null_mut()])
		.collect()
}
