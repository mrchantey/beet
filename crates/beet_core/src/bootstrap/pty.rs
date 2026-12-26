//! A pseudoterminal: the terminal a program is given where no person's is,
//! so a shell runs with job control while whoever holds it reads and writes
//! its bytes.
//!
//! [`ChildProcess::spawn_pty`] starts a program on one, and a program
//! something else starts takes one's program side
//! ([`Pseudoterminal::program_side`]). Unix alone has them.
use crate::prelude::*;

/// The size of a terminal in cells.
#[derive(
	Debug, Clone, Copy, PartialEq, Eq, Hash, Get, SetWith, Component, Reflect,
)]
#[reflect(Default, Component)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "serde", reflect(Serialize, Deserialize))]
pub struct PtySize {
	/// How many cells a row holds.
	cols: u16,
	/// How many rows it shows.
	rows: u16,
}

impl Default for PtySize {
	/// The size a terminal has where nothing says another, 80 by 24.
	fn default() -> Self { Self { cols: 80, rows: 24 } }
}

impl PtySize {
	/// A terminal of `cols` by `rows` cells.
	///
	/// ## Errors
	/// Errors where either is zero, which a program reads as no size at all.
	pub fn new(cols: u16, rows: u16) -> Result<Self> {
		if cols == 0 || rows == 0 {
			bevybail!("a terminal of {cols} by {rows} cells holds nothing");
		}
		Self { cols, rows }.xok()
	}
}

impl core::fmt::Display for PtySize {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		write!(f, "{}x{}", self.cols, self.rows)
	}
}

#[cfg(all(feature = "fs", unix))]
pub use unix::*;

#[cfg(all(feature = "fs", unix))]
mod unix {
	use super::PtySize;
	use crate::prelude::*;
	use futures_lite::AsyncRead;
	use futures_lite::AsyncWrite;
	use futures_lite::Stream;
	use std::fs::File;
	use std::io;
	use std::io::Read;
	use std::os::fd::AsRawFd;
	use std::os::fd::FromRawFd;
	use std::os::fd::OwnedFd;
	use std::pin::Pin;
	use std::sync::Arc;
	use std::sync::OnceLock;
	use std::task::Context;
	use std::task::Poll;

	/// A signal a terminal's jobs are sent.
	#[derive(Debug, Clone, Copy, PartialEq, Eq)]
	pub enum JobSignal {
		/// Its terminal is gone, `SIGHUP`.
		Hangup,
		/// Ctrl-C, `SIGINT`.
		Interrupt,
		/// Asked to end, `SIGTERM`.
		Terminate,
		/// Carry on where stopped, `SIGCONT`.
		Continue,
		/// Ended with no say in it, `SIGKILL`.
		Kill,
	}

	impl JobSignal {
		/// The signal's number.
		fn number(self) -> libc::c_int {
			match self {
				Self::Hangup => libc::SIGHUP,
				Self::Interrupt => libc::SIGINT,
				Self::Terminate => libc::SIGTERM,
				Self::Continue => libc::SIGCONT,
				Self::Kill => libc::SIGKILL,
			}
		}
	}

	/// A program running on a pseudoterminal, leading a terminal session of
	/// its own, as [`ChildProcess::spawn_pty`] starts it. Its terminal is
	/// the [`Pseudoterminal`] it derefs to.
	///
	/// Dropped before the program exits, it kills the program and every job
	/// the program started, and closes the terminal.
	#[derive(Deref)]
	pub struct PtyHandle {
		#[deref]
		terminal: Pseudoterminal,
		child: PtyLeader,
	}

	/// The program on a [`Pseudoterminal`], killed where it is dropped first.
	#[cfg(target_os = "linux")]
	type PtyLeader = super::super::session_leader::SessionLeader;
	/// The program on a [`Pseudoterminal`], killed where it is dropped first.
	#[cfg(not(target_os = "linux"))]
	type PtyLeader = ChildHandle;

	impl PtyHandle {
		/// The program's process id, its session's and its first job's too.
		pub fn pid(&self) -> u32 { self.child.id() }

		/// The program's terminal.
		pub fn terminal(&self) -> &Pseudoterminal { &self.terminal }

		/// Wait for the program to exit, then end what jobs it left
		/// ([`Pseudoterminal::end`]), so a reader is given the last of the
		/// output and its end.
		pub async fn status(&mut self) -> Result<std::process::ExitStatus> {
			let status = self.child.status().await?;
			let ended = self.terminal.end().await;
			self.terminal.close();
			ended?;
			status.xok()
		}
	}

	impl Drop for PtyHandle {
		fn drop(&mut self) { self.terminal.kill(); }
	}

	impl ChildProcess {
		/// Spawn the command on a pseudoterminal of `size`, its controlling
		/// terminal: the program leads a session and a process group of its
		/// own, so a shell controls its jobs, a Ctrl-C written to the
		/// terminal stops the one in the foreground, and nothing sent to
		/// this process's terminal reaches any of them.
		///
		/// Its stdin, stdout and stderr are all the one terminal, read
		/// through [`Pseudoterminal::reader`] and written through
		/// [`Pseudoterminal::writer`]. A [`with_group`](Self::with_group) is
		/// subsumed, the session being a group already.
		///
		/// ```
		/// # use beet_core::prelude::*;
		/// # use beet_core::exports::futures_lite::*;
		/// # async_ext::block_on(async {
		/// let mut shell = ChildProcess::new("sh")
		/// 	.with_args(["-c", "test -t 0 && stty size"])
		/// 	.spawn_pty(PtySize::new(100, 40)?)?;
		/// let mut printed = String::new();
		/// let mut reader = shell.reader();
		/// let (read, status) =
		/// 	future::zip(reader.read_to_string(&mut printed), shell.status()).await;
		/// read?;
		/// status?.success().xpect_true();
		/// printed.xpect_eq("40 100\r\n");
		/// # Result::<()>::Ok(())
		/// # }).unwrap();
		/// ```
		pub fn spawn_pty(self, size: PtySize) -> Result<PtyHandle> {
			let terminal = Pseudoterminal::open(size)?;
			// a process leading a group already cannot start a session
			let child = self.with_group(false).spawn_leader(&terminal)?;
			terminal.shared.leader.set(child.id()).ok();
			PtyHandle { terminal, child }.xok()
		}

		/// Starts the command leading a session on `terminal`.
		#[cfg(target_os = "linux")]
		fn spawn_leader(&self, terminal: &Pseudoterminal) -> Result<PtyLeader> {
			PtyLeader::spawn(&self.into_command_std(), terminal.program_side()?)
				.map_err(|err| self.map_spawn_error(err))
		}

		/// Starts the command leading a session on `terminal`.
		#[cfg(not(target_os = "linux"))]
		fn spawn_leader(&self, terminal: &Pseudoterminal) -> Result<PtyLeader> {
			use std::os::unix::process::CommandExt;
			let mut cmd = self.into_command_std();
			// SAFETY: runs between fork and exec, making only the system
			// calls `lead_session` names, each safe there, and no allocation
			unsafe {
				cmd.pre_exec(Pseudoterminal::lead_session);
			}
			// stdio set on the async command, which inherits what it was not
			// itself told
			let mut cmd = async_process::Command::from(cmd);
			cmd.stdin(terminal.program_side()?)
				.stdout(terminal.program_side()?)
				.stderr(terminal.program_side()?);
			self.spawn_with(cmd)
		}
	}

	/// The holder's side of a pseudoterminal: what a program prints on it
	/// read, what is typed written, its size set and its jobs signalled. A
	/// clone is the same terminal, which closes once every clone, its
	/// readers and writers are dropped.
	#[derive(Clone)]
	pub struct Pseudoterminal {
		shared: Arc<PtyShared>,
	}

	struct PtyShared {
		/// The holder's side, never blocking.
		holder: async_io::Async<File>,
		/// The program's side, held open so what was printed last is still
		/// read once the program and its jobs have gone.
		program: OwnedFd,
		/// The program leading the terminal's session, where it is known by
		/// more than the terminal's own word.
		leader: OnceLock<u32>,
		/// Closed once the program has exited, which ends every reader.
		exited: async_channel::Sender<()>,
		/// Resolves once `exited` closes.
		exit: async_channel::Receiver<()>,
	}

	impl core::fmt::Debug for Pseudoterminal {
		fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
			f.debug_struct("Pseudoterminal")
				.field("session", &self.session())
				.finish_non_exhaustive()
		}
	}

	impl Pseudoterminal {
		/// How long what was hung up is given to end by itself, ie an editor
		/// keeping what was not saved, before it is killed.
		pub const HANGUP_GRACE: Duration = Duration::from_millis(500);
		/// How long what was killed is waited for.
		const KILL_WAIT: Duration = Duration::from_secs(2);
		/// How often a session is looked at while it ends.
		const POLL: Duration = Duration::from_millis(10);

		/// A new pseudoterminal of `size`, closed again where any of it
		/// fails.
		pub fn open(size: PtySize) -> Result<Self> {
			// SAFETY: takes flags alone, and answers a new descriptor or -1
			let holder = unsafe {
				Self::owned(libc::posix_openpt(
					libc::O_RDWR | libc::O_NOCTTY | libc::O_CLOEXEC,
				))?
			};
			// SAFETY: each takes the descriptor held above
			unsafe {
				Self::check(libc::grantpt(holder.as_raw_fd()))?;
				Self::check(libc::unlockpt(holder.as_raw_fd()))?;
			}
			let program = Self::open_program_side(&holder)?;
			let (exited, exit) = async_channel::bounded(1);
			let terminal = Self {
				shared: Arc::new(PtyShared {
					holder: async_io::Async::new(File::from(holder))?,
					program,
					leader: OnceLock::new(),
					exited,
					exit,
				}),
			};
			terminal.resize(size)?;
			terminal.xok()
		}

		/// The program's side, opened by the holder's descriptor rather than
		/// its path, which another mount of `/dev/pts` would answer wrong.
		#[cfg(target_os = "linux")]
		fn open_program_side(holder: &OwnedFd) -> Result<OwnedFd> {
			// SAFETY: takes the descriptor and open flags, and answers a new
			// descriptor or -1
			unsafe {
				Self::owned(libc::ioctl(
					holder.as_raw_fd(),
					libc::TIOCGPTPEER,
					libc::O_RDWR | libc::O_NOCTTY | libc::O_CLOEXEC,
				))
			}
		}

		/// The program's side, opened by its path.
		#[cfg(not(target_os = "linux"))]
		fn open_program_side(holder: &OwnedFd) -> Result<OwnedFd> {
			/// `ptsname` answers a buffer every caller shares.
			static NAME: std::sync::Mutex<()> = std::sync::Mutex::new(());
			let _name = NAME.lock().unwrap_or_else(|err| err.into_inner());
			// SAFETY: the name is read before the lock is let go, and is null
			// or a C string
			unsafe {
				let name = libc::ptsname(holder.as_raw_fd());
				if name.is_null() {
					return Err(io::Error::last_os_error().into());
				}
				Self::owned(libc::open(
					name,
					libc::O_RDWR | libc::O_NOCTTY | libc::O_CLOEXEC,
				))
			}
		}

		/// Owns a new descriptor, or the error -1 stands for.
		///
		/// ## Safety
		/// `fd` is one no one else holds, or negative.
		unsafe fn owned(fd: libc::c_int) -> Result<OwnedFd> {
			Self::check(fd)?;
			// SAFETY: a nonnegative descriptor, the caller's word that it is
			// held nowhere else
			unsafe { OwnedFd::from_raw_fd(fd) }.xok()
		}

		/// The error -1 stands for.
		fn check(answer: libc::c_int) -> Result {
			match answer {
				-1 => Err(io::Error::last_os_error().into()),
				_ => OK,
			}
		}

		/// Between fork and exec: starts a session led by this process, its
		/// stdin the session's controlling terminal, and lets every signal a
		/// terminal sends do what it does by default, which a process
		/// started in a script's background would have inherited ignored.
		#[cfg(not(target_os = "linux"))]
		fn lead_session() -> io::Result<()> {
			let check = |answer: libc::c_int| match answer {
				-1 => Err(io::Error::last_os_error()),
				_ => Ok(()),
			};
			// SAFETY: `signal`, `setsid` and `ioctl` are safe between fork
			// and exec, and take no pointer
			unsafe {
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
				] {
					libc::signal(signal, libc::SIG_DFL);
				}
				check(libc::setsid())?;
				check(libc::ioctl(libc::STDIN_FILENO, libc::TIOCSCTTY as _, 0))
			}
		}

		/// A descriptor of the program's side, for whatever starts a program
		/// on this terminal to give it as its stdin, stdout and stderr.
		pub fn program_side(&self) -> Result<OwnedFd> {
			self.shared.program.try_clone()?.xok()
		}

		/// Reads what is printed on the terminal, ended once its program has
		/// exited and all it printed is read. Two readers of one terminal
		/// divide what is printed between them.
		pub fn reader(&self) -> PtyReader {
			PtyReader {
				exit: Box::pin(self.shared.exit.clone()),
				shared: self.shared.clone(),
			}
		}

		/// Types on the terminal.
		pub fn writer(&self) -> PtyWriter {
			PtyWriter {
				shared: self.shared.clone(),
			}
		}

		/// Set the terminal's size, telling the foreground job.
		pub fn resize(&self, size: PtySize) -> Result {
			let size = libc::winsize {
				ws_row: size.rows(),
				ws_col: size.cols(),
				ws_xpixel: 0,
				ws_ypixel: 0,
			};
			// SAFETY: reads one `winsize`, alive for the call
			Self::check(unsafe {
				libc::ioctl(
					self.shared.program.as_raw_fd(),
					libc::TIOCSWINSZ as _,
					&size,
				)
			})
		}

		/// Send `signal` to the terminal's foreground job, whatever the
		/// shell running it is.
		///
		/// ## Errors
		/// Errors where the terminal has no job in the foreground.
		pub fn signal_foreground(&self, signal: JobSignal) -> Result {
			// SAFETY: takes a descriptor alone
			let group =
				unsafe { libc::tcgetpgrp(self.shared.holder.as_raw_fd()) };
			if group <= 0 || self.shared.exited.is_closed() {
				bevybail!("the terminal has no job in the foreground");
			}
			// SAFETY: takes a process group and a signal
			Self::check(unsafe { libc::killpg(group, signal.number()) })
		}

		/// Tell everything on the terminal that it is gone, as closing a
		/// terminal's window does, a stopped job carrying on to hear it.
		pub fn hangup(&self) {
			for signal in [JobSignal::Hangup, JobSignal::Continue] {
				Self::signal(self.members(), signal);
			}
		}

		/// End everything on the terminal: hung up, then killed where it is
		/// still there [`HANGUP_GRACE`](Self::HANGUP_GRACE) later, resolving
		/// once nothing is left. A program that started a session of its own,
		/// ie a daemon, left this terminal for good and is not found by it.
		///
		/// ## Errors
		/// Errors where something outlives being killed.
		pub async fn end(&self) -> Result {
			let gone = async |wait: Duration| {
				let started = Instant::now();
				loop {
					let terminal = self.clone();
					let is_empty = async_ext::unblock(move || {
						terminal.members().is_empty()
					})
					.await;
					if is_empty || started.elapsed() >= wait {
						return is_empty;
					}
					time_ext::sleep(Self::POLL).await;
				}
			};
			if gone(Duration::ZERO).await {
				return OK;
			}
			self.hangup();
			if gone(Self::HANGUP_GRACE).await {
				return OK;
			}
			self.kill();
			match gone(Self::KILL_WAIT).await {
				true => OK,
				false => bevybail!(
					"processes {:?} of a terminal outlive being killed",
					self.members()
				),
			}
		}

		/// Kill everything on the terminal now, without waiting for it to
		/// have gone.
		pub fn kill(&self) {
			// a process forked while the first were listed is found by the
			// next look, and one killed forks no more
			let mut killed = HashSet::<u32>::default();
			loop {
				let found = self
					.members()
					.into_iter()
					.filter(|pid| killed.insert(*pid))
					.collect::<Vec<_>>();
				if found.is_empty() {
					return;
				}
				Self::signal(found, JobSignal::Kill);
			}
		}

		/// The program has exited: a reader ends once it has read what was
		/// printed, and nothing is signalled any more, the program's id
		/// being free for another. Whatever waits on the program calls this,
		/// as [`PtyHandle::status`] does.
		pub fn close(&self) { self.shared.exited.close(); }

		/// Resolves once the terminal is closed ([`close`](Self::close)).
		pub async fn closed(&self) {
			// nothing is ever sent, so it ends as the channel closes
			self.shared.exit.recv().await.ok();
		}

		/// The id of the session on the terminal, its program's, `None`
		/// before it has one and once it has exited.
		pub fn session(&self) -> Option<u32> {
			if self.shared.exited.is_closed() {
				return None;
			}
			self.shared.leader.get().copied().or_else(|| {
				// SAFETY: takes a descriptor alone
				let session =
					unsafe { libc::tcgetsid(self.shared.holder.as_raw_fd()) };
				(session > 0).then_some(session as u32)
			})
		}

		/// Sends `signal` to each of `pids`, passing over one that has gone.
		fn signal(pids: Vec<u32>, signal: JobSignal) {
			for pid in pids {
				// SAFETY: takes a process id and a signal
				unsafe { libc::kill(pid as libc::pid_t, signal.number()) };
			}
		}

		/// Every living process of the terminal's session, its program and
		/// its jobs, foreground, background and stopped.
		fn members(&self) -> Vec<u32> {
			self.session().map(Self::members_of).unwrap_or_default()
		}

		/// See [`members`](Self::members).
		#[cfg(target_os = "linux")]
		fn members_of(session: u32) -> Vec<u32> {
			std::fs::read_dir("/proc")
				.into_iter()
				.flatten()
				.flatten()
				.filter_map(|entry| {
					let pid =
						entry.file_name().to_str()?.parse::<u32>().ok()?;
					let stat = std::fs::read(entry.path().join("stat")).ok()?;
					// `pid (name) state parent group session ..`, a name
					// holding any byte, so read past its last parenthesis
					let name_end =
						stat.iter().rposition(|byte| *byte == b')')?;
					let stat = String::from_utf8_lossy(&stat[name_end + 1..]);
					let mut fields = stat.split_whitespace();
					let is_alive = !matches!(fields.next()?, "Z" | "X");
					let in_session = fields.nth(2)?.parse() == Ok(session);
					(is_alive && in_session).then_some(pid)
				})
				.collect()
		}

		/// See [`members`](Self::members).
		#[cfg(not(target_os = "linux"))]
		fn members_of(session: u32) -> Vec<u32> {
			ChildProcess::new("ps")
				.with_args(["-A", "-o", "pid=,stat="])
				.run_stdout()
				.unwrap_or_default()
				.lines()
				.filter_map(|line| {
					let (pid, state) = line.trim().split_once(' ')?;
					let pid = pid.parse::<u32>().ok()?;
					// SAFETY: takes a process id alone
					let found = unsafe { libc::getsid(pid as libc::pid_t) };
					(!state.trim().starts_with('Z')
						&& found == session as libc::pid_t)
						.then_some(pid)
				})
				.collect()
		}
	}

	/// Reads a [`Pseudoterminal`].
	pub struct PtyReader {
		shared: Arc<PtyShared>,
		/// Ends once the terminal's program has exited.
		exit: Pin<Box<async_channel::Receiver<()>>>,
	}

	impl PtyReader {
		/// A read that has nothing more to give reads as an end: macOS and
		/// Linux each say so their own way once no program holds the
		/// terminal.
		fn answer(read: io::Result<usize>) -> io::Result<usize> {
			match read {
				Err(err) if err.raw_os_error() == Some(libc::EIO) => Ok(0),
				read => read,
			}
		}
	}

	impl AsyncRead for PtyReader {
		fn poll_read(
			mut self: Pin<&mut Self>,
			cx: &mut Context<'_>,
			buffer: &mut [u8],
		) -> Poll<io::Result<usize>> {
			let shared = self.shared.clone();
			if let Poll::Ready(read) =
				Pin::new(&mut &shared.holder).poll_read(cx, buffer)
			{
				return Poll::Ready(Self::answer(read));
			}
			if self.exit.as_mut().poll_next(cx).is_pending() {
				return Poll::Pending;
			}
			// the program exited, perhaps since the read above: all it
			// printed is there to be read, so nothing there is the end
			match shared.holder.get_ref().read(buffer) {
				Err(err) if err.kind() == io::ErrorKind::WouldBlock => {
					Poll::Ready(Ok(0))
				}
				read => Poll::Ready(Self::answer(read)),
			}
		}
	}

	/// Writes to a [`Pseudoterminal`]. Closing it closes nothing, a terminal
	/// having no end of input but the character that says so, Ctrl-D.
	pub struct PtyWriter {
		shared: Arc<PtyShared>,
	}

	impl AsyncWrite for PtyWriter {
		fn poll_write(
			self: Pin<&mut Self>,
			cx: &mut Context<'_>,
			buffer: &[u8],
		) -> Poll<io::Result<usize>> {
			Pin::new(&mut &self.shared.holder).poll_write(cx, buffer)
		}

		fn poll_flush(
			self: Pin<&mut Self>,
			cx: &mut Context<'_>,
		) -> Poll<io::Result<()>> {
			Pin::new(&mut &self.shared.holder).poll_flush(cx)
		}

		fn poll_close(
			self: Pin<&mut Self>,
			cx: &mut Context<'_>,
		) -> Poll<io::Result<()>> {
			self.poll_flush(cx)
		}
	}
}

#[cfg(all(test, feature = "fs", unix))]
mod test {
	use crate::prelude::*;
	use futures_lite::AsyncReadExt;
	use futures_lite::AsyncWriteExt;
	use futures_lite::future;

	/// A shell on a pseudoterminal and what it has printed.
	struct Shell {
		handle: PtyHandle,
		reader: PtyReader,
		writer: PtyWriter,
		printed: Vec<u8>,
	}

	impl Shell {
		/// An interactive bash with job control, reading nothing of a
		/// person's own, its prompt and its echo turned off.
		async fn spawn() -> Self {
			let handle = ChildProcess::new("bash")
				.with_args(["--norc", "--noprofile", "--noediting", "-i"])
				.with_env("HISTFILE", "")
				.spawn_pty(default())
				.unwrap();
			let mut shell = Self {
				reader: handle.reader(),
				writer: handle.writer(),
				handle,
				printed: Vec::new(),
			};
			// the quotes keep what is echoed from reading as what is printed
			shell.write("stty -echo; PS1=; echo rea''dy\n").await;
			shell.until("ready\r\n").await;
			shell
		}

		async fn write(&mut self, bytes: impl AsRef<[u8]>) {
			self.writer.write_all(bytes.as_ref()).await.unwrap();
		}

		/// Reads until what is printed since the last call holds `text`,
		/// answering that much of it.
		async fn until(&mut self, text: &str) -> String {
			let mut buffer = [0; 4096];
			loop {
				let printed =
					String::from_utf8_lossy(&self.printed).to_string();
				if let Some(start) = printed.find(text) {
					let end = start + text.len();
					self.printed = printed[end..].as_bytes().to_vec();
					return printed[..end].to_string();
				}
				let read = self.reader.read(&mut buffer).await.unwrap();
				if read == 0 {
					panic!("the shell ended before {text:?}: {printed}");
				}
				self.printed.extend_from_slice(&buffer[..read]);
			}
		}

		/// Runs `command`, answering what it prints.
		async fn run(&mut self, command: &str) -> String {
			self.write(format!("{command}; echo done\n")).await;
			self.until("done\r\n")
				.await
				.trim_end_matches("done\r\n")
				.trim()
				.to_string()
		}
	}

	/// Whether a process runs, a reaped or unreaped one having ended.
	#[cfg(target_os = "linux")]
	fn is_running(pid: u32) -> bool {
		fs_ext::read_to_string(format!("/proc/{pid}/stat"))
			.is_ok_and(|stat| !stat.contains(") Z"))
	}

	/// How many descriptors of a pseudoterminal this process holds.
	#[cfg(target_os = "linux")]
	fn terminals_held() -> usize {
		std::fs::read_dir("/proc/self/fd")
			.unwrap()
			.flatten()
			.filter_map(|entry| std::fs::read_link(entry.path()).ok())
			.filter(|target| {
				let target = target.to_string_lossy();
				target.starts_with("/dev/pts/") || target.contains("ptmx")
			})
			.count()
	}

	/// A shell sees a terminal of the size it was started with, and the size
	/// it is given after.
	#[crate::test]
	async fn is_a_terminal_of_its_size() {
		let mut shell = Shell::spawn().await;
		shell
			.run("test -t 0 && test -t 1 && test -t 2 && stty size")
			.await
			.xpect_eq("24 80");
		shell.handle.resize(PtySize::new(132, 43).unwrap()).unwrap();
		shell.run("stty size").await.xpect_eq("43 132");
	}

	/// Ctrl-C and a signal each stop the job in the foreground, leaving the
	/// shell and its background job.
	#[cfg(target_os = "linux")]
	#[crate::test]
	async fn stops_the_foreground_job_alone() {
		let mut shell = Shell::spawn().await;
		let background = shell.run("sleep 1001 & echo $!").await;
		let background =
			background.lines().last().unwrap().parse::<u32>().unwrap();
		for stop in [None, Some(JobSignal::Interrupt)] {
			shell.write("sh -c 'echo started; exec sleep 1002'\n").await;
			shell.until("started\r\n").await;
			match stop {
				None => shell.write([3]).await,
				Some(signal) => shell.handle.signal_foreground(signal).unwrap(),
			}
			shell.run("echo $?").await.xpect_eq("130");
		}
		shell
			.run("echo $$")
			.await
			.xpect_eq(shell.handle.pid().to_string());
		is_running(background).xpect_true();
	}

	/// Every byte written reaches a program reading a raw terminal as it was
	/// sent, and every byte it writes comes back so.
	#[crate::test]
	async fn carries_every_byte_unchanged() {
		let mut handle = ChildProcess::new("sh")
			.with_args(["-c", "stty raw -echo; printf r; head -c 1024"])
			.spawn_pty(default())
			.unwrap();
		let (mut reader, mut writer) = (handle.reader(), handle.writer());
		let mut ready = [0; 1];
		reader.read_exact(&mut ready).await.unwrap();
		let sent = (0..1024).map(|i| i as u8).collect::<Vec<_>>();
		writer.write_all(&sent).await.unwrap();
		let mut heard = Vec::new();
		let (read, status) =
			future::zip(reader.read_to_end(&mut heard), handle.status()).await;
		read.unwrap();
		status.unwrap().success().xpect_true();
		(heard == sent).xpect_true();
	}

	/// All a program printed is read, however much of it was still unread
	/// as it exited, though a job it left holds its terminal.
	#[crate::test]
	async fn gives_the_last_of_the_output() {
		let mut handle = ChildProcess::new("bash")
			.with_args(["-c", "sleep 1003 & seq 1 20000; printf last"])
			.spawn_pty(default())
			.unwrap();
		let mut reader = handle.reader();
		let mut heard = String::new();
		let (read, status) =
			future::zip(reader.read_to_string(&mut heard), handle.status())
				.await;
		read.unwrap();
		status.unwrap().success().xpect_true();
		heard.lines().count().xpect_eq(20001);
		heard.xpect_ends_with("20000\r\nlast");
	}

	/// Ending a terminal ends its background and stopped jobs, one ignoring
	/// a hangup too.
	#[cfg(target_os = "linux")]
	#[crate::test]
	async fn ends_every_job() {
		let mut shell = Shell::spawn().await;
		let printed = shell
			.run(
				"set +m; (trap '' HUP; exec sleep 1004) & echo $!; set -m; \
				 sleep 1005 & kill -STOP $!; echo $!",
			)
			.await;
		let pids = printed
			.lines()
			.filter_map(|line| line.trim().parse::<u32>().ok())
			.chain([shell.handle.pid()])
			.collect::<Vec<_>>();
		pids.len().xpect_eq(3);
		pids.iter().all(|pid| is_running(*pid)).xpect_true();
		let terminal = shell.handle.terminal().clone();
		let (ended, status) =
			future::zip(terminal.end(), shell.handle.status()).await;
		ended.unwrap();
		status.unwrap().success().xpect_false();
		pids.iter().any(|pid| is_running(*pid)).xpect_false();
	}

	/// Marks the child run of [`leaves_nothing_behind`].
	#[cfg(target_os = "linux")]
	const CHILD_FLAG: &str = "--pty-child";

	/// A failed spawn, a dropped handle and one dropped as its program exits
	/// each leave no process and no descriptor. Counted in a process of its
	/// own, where no other case holds a terminal.
	#[cfg(target_os = "linux")]
	#[crate::test]
	async fn leaves_nothing_behind() {
		if !env_ext::args().iter().any(|arg| arg == CHILD_FLAG) {
			let output = process_ext::this_test([
				"leaves_nothing_behind",
				"--quiet",
				CHILD_FLAG,
			])
			.unwrap()
			.output()
			.unwrap();
			String::from_utf8_lossy(&output.stdout)
				.xpect_contains("nothing left");
			return;
		}
		let held = terminals_held();
		ChildProcess::new("beet-no-such-executable")
			.spawn_pty(default())
			.map(|_| ())
			.unwrap_err()
			.to_string()
			.xpect_contains("cannot run `beet-no-such-executable`");
		terminals_held().xpect_eq(held);

		let mut pids = Vec::new();
		for i in 0..40 {
			// from dropped at once to dropped after its exit was seen
			let mut handle = ChildProcess::new("sh")
				.with_args(["-c", "sleep 1006 & exit 0"])
				.spawn_pty(default())
				.unwrap();
			pids.push(handle.pid());
			async_ext::timeout(Duration::from_micros(i * 200), handle.status())
				.await
				.ok();
		}
		terminals_held().xpect_eq(held);
		poll_ext::poll(|| {
			let left = std::fs::read_dir("/proc")?
				.flatten()
				.filter_map(|entry| {
					fs_ext::read_to_string(entry.path().join("cmdline")).ok()
				})
				.any(|line| line.contains("sleep\u{0}1006"));
			match left || pids.iter().any(|pid| is_running(*pid)) {
				true => ControlFlow::Continue(()),
				false => ControlFlow::Break(()),
			}
			.xok()
		})
		.await
		.unwrap();
		cross_log!("nothing left");
		process_ext::exit_child(0);
	}

	/// Marks the child run of [`starts_beside_a_mapping_past_memory`].
	#[cfg(target_os = "linux")]
	const MAPPED_FLAG: &str = "--pty-mapped";

	/// One private mapping past the machine's memory and swap, none of it
	/// touched, as the stacks of many threads side by side make.
	#[cfg(target_os = "linux")]
	fn map_past_memory() {
		let kilobytes = |name: &str| -> usize {
			fs_ext::read_to_string("/proc/meminfo")
				.unwrap()
				.lines()
				.find_map(|line| line.strip_prefix(name))
				.unwrap()
				.trim_matches(|char: char| !char.is_ascii_digit())
				.parse()
				.unwrap()
		};
		// a quarter past it, given in quarters since no one of them may be
		// refused, and the kernel then keeps them as one
		let quarter = ((kilobytes("MemTotal") + kilobytes("SwapTotal")) / 4)
			.next_multiple_of(1024)
			* 1024;
		// SAFETY: reserves addresses nothing else holds, then gives each part
		// of them its access
		unsafe {
			let start = libc::mmap(
				core::ptr::null_mut(),
				quarter * 5,
				libc::PROT_NONE,
				libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
				-1,
				0,
			);
			(start != libc::MAP_FAILED).xpect_true();
			for part in 0..5 {
				libc::mprotect(
					start.byte_add(part * quarter),
					quarter,
					libc::PROT_READ | libc::PROT_WRITE,
				)
				.xpect_eq(0);
			}
		}
	}

	/// REGRESSION: a program was started by a fork, which the kernel refuses
	/// where one mapping is larger than the machine's memory, so a shell
	/// failed to open with "Cannot allocate memory" on a machine with plenty.
	/// In a process of its own, whose every fork is refused.
	#[cfg(target_os = "linux")]
	#[crate::test]
	async fn starts_beside_a_mapping_past_memory() {
		if !env_ext::args().iter().any(|arg| arg == MAPPED_FLAG) {
			let output = process_ext::this_test([
				"starts_beside_a_mapping_past_memory",
				"--quiet",
				MAPPED_FLAG,
			])
			.unwrap()
			.output()
			.unwrap();
			String::from_utf8_lossy(&output.stdout)
				.xpect_contains("started and stopped");
			return;
		}
		map_past_memory();
		// the mapping is one that bites, unless this kernel was told to
		// refuse none
		if fs_ext::read_to_string("/proc/sys/vm/overcommit_memory")
			.unwrap()
			.trim() != "1"
		{
			// SAFETY: the child, were there one, exits at once
			match unsafe { libc::fork() } {
				0 => unsafe { libc::_exit(0) },
				pid => {
					pid.xpect_eq(-1);
				}
			}
		}
		let mut shell = Shell::spawn().await;
		shell.write("sh -c 'echo started; exec sleep 1007'\n").await;
		shell.until("started\r\n").await;
		shell.write([3]).await;
		shell.run("echo $?").await.xpect_eq("130");
		cross_log!("started and stopped");
		process_ext::exit_child(0);
	}

	/// A program is found on the `PATH` it is given, starts in the directory
	/// it is given and is told what is wrong where it cannot.
	#[crate::test]
	async fn starts_as_it_is_told() {
		let dir = TempDir::new().unwrap();
		let dir = AbsPath::new(dir.path()).unwrap();
		let program = dir.join("beet-greets");
		fs_ext::write(&program, "#!/bin/sh\nprintf '%s %s' \"$PWD\" \"$1\"")
			.unwrap();
		let greets = || {
			ChildProcess::new("beet-greets")
				.with_args(["beets"])
				.with_env("PATH", dir.to_string())
				.with_cwd(dir.clone())
		};
		greets()
			.spawn_pty(default())
			.map(|_| ())
			.unwrap_err()
			.to_string()
			.xpect_contains("Permission denied");
		std::fs::set_permissions(
			&program,
			std::os::unix::fs::PermissionsExt::from_mode(0o755),
		)
		.unwrap();
		let mut handle = greets().spawn_pty(default()).unwrap();
		let mut printed = String::new();
		let mut reader = handle.reader();
		let (read, status) =
			future::zip(reader.read_to_string(&mut printed), handle.status())
				.await;
		read.unwrap();
		status.unwrap().success().xpect_true();
		printed.xpect_eq(format!("{dir} beets"));
		greets()
			.with_cwd(dir.join("nowhere"))
			.spawn_pty(default())
			.map(|_| ())
			.unwrap_err()
			.to_string()
			.xpect_contains("does not exist");
	}
}
