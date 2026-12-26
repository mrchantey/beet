use crate::prelude::*;
use beet_core::exports::async_channel;
use beet_core::prelude::*;
use beet_net::prelude::*;
use std::sync::Arc;

/// `sandbox`: hakoniwa, linked (design item 50). The machine's own tools read
/// only, a fresh `/dev`, `/tmp` and `/run`, and writes confined to the
/// writable shares, in new user, mount and pid namespaces, and a network
/// namespace unless the network is open. It carries everything an
/// environment declares, [`UserIds::Subordinate`] through `newuidmap` and
/// `newgidmap`.
///
/// Each process runs in a scope of its own, its [`EnvironmentUnit`] beneath
/// its runner's slice, which hakoniwa makes before the process starts and
/// which holds the environment's memory ceiling.
///
/// hakoniwa forks this process and sets the namespaces up before its `exec`,
/// its fork dying with the thread that made it, so each process is started
/// and waited on by a thread of its own that lives exactly as long. The
/// process is pid 1 of its namespace, so killing it, as dropping its handle
/// does, kills all it started.
#[derive(Debug, Clone, Default, Component, Reflect)]
#[reflect(Component, Default)]
#[component(on_insert = EnvironmentEngine::on_insert::<Self>)]
pub struct HakoniwaEngine;

impl HakoniwaEngine {
	/// The machine's directories the sandbox's root sees, read only.
	const ROOTFS: [&str; 7] =
		["/bin", "/etc", "/lib", "/lib64", "/lib32", "/sbin", "/usr"];

	/// The container a process starts in, declared from `spec`, the
	/// variables the process starts with and the unit it runs in.
	fn container(
		spec: &EnvironmentSpec,
		envs: &[(SmolStr, SmolStr)],
		unit: &EnvironmentUnit,
	) -> Result<hakoniwa::Container> {
		let environment = &spec.environment;
		let mut container = hakoniwa::Container::new();
		container
			.rootfs("/")
			.map_err(|err| bevyhow!("sandbox rootfs: {err}"))?
			.devfsmount("/dev")
			.tmpfsmount("/tmp")
			// the machine's `/run` is never seen, and a podman inside writes its
			// own state there
			.tmpfsmount("/run")
			// a bind's remount keeps the flags its source locks, ie sysfs's
			// `nodev` and `noexec`, which a user namespace may never drop
			.runctl(hakoniwa::Runctl::MountFallback);
		for share in &environment.shares {
			let path = share.path.to_string();
			match share.writable {
				true => container.bindmount_rw(&path, &path),
				false => container.bindmount_ro(&path, &path),
			};
		}
		for dir in Self::tool_dirs(spec, envs) {
			container.bindmount_ro(&dir, &dir);
		}
		for device in spec.devices() {
			let path = device.to_string();
			container.bindmount_rw(&path, &path);
		}
		for mask in &environment.masks {
			container.tmpfsmount(&mask.to_string());
		}
		// a device is found through sysfs, ie a serial port by its usb ids
		if spec.devices().next().is_some() {
			container.bindmount_ro("/sys", "/sys");
		}
		// the unit's scope, made whatever the ceiling, which kills the
		// sandbox's processes together at the ceiling rather than the machine's
		let mut resources = hakoniwa::cgroups::Resources::default();
		if let Some(memory_mib) = unit.memory_mib() {
			let bytes = memory_mib as i64 * 1024 * 1024;
			let mut memory = hakoniwa::cgroups::Memory::default();
			// memory and swap together, so no swap beyond it
			memory.limit(bytes).swap(bytes);
			resources.memory(memory);
		}
		container
			.cgroups_resources(resources)
			.cgroups_slice(unit.slice())
			.cgroups_scope_prefix(unit.prefix());
		// a podman inside reads which cgroup version the machine runs
		if environment.ids == UserIds::Subordinate {
			let (uid, gid) = SubordinateIds::current()?;
			container.uidmaps(&uid.maps());
			container.gidmaps(&gid.maps());
			container.bindmount_ro("/sys/fs/cgroup", "/sys/fs/cgroup");
		}
		match &environment.network {
			// `/etc/resolv.conf` links under `/run`, which is private: its
			// target is bound alone
			Network::Open => {
				if let Ok(resolver) = std::fs::canonicalize("/etc/resolv.conf")
					&& !resolver.starts_with("/etc")
				{
					let resolver = resolver.to_string_lossy();
					container.bindmount_ro(&resolver, &resolver);
				}
			}
			Network::Closed => {
				container.unshare(hakoniwa::Namespace::Network);
			}
			// a socket at a path is reached through the mount namespace, so the
			// gateway is the one thing a closed network namespace still reaches
			// its directory, since hakoniwa opens a bind's target first and a
			// socket cannot be opened
			Network::Gateway { socket } => {
				container.unshare(hakoniwa::Namespace::Network);
				if let Some(dir) = socket.parent() {
					let dir = dir.to_string();
					container.bindmount_rw(&dir, &dir);
				}
			}
		}
		container.xok()
	}
}

impl HakoniwaEngine {
	/// The code hakoniwa answers where the sandbox itself failed to start.
	const SETUP_FAILURE: i32 = 125;
	/// The reason hakoniwa gives where the sandbox was killed whole, which
	/// it answers as a setup failure.
	const KILLED: &str = "container received signal SIGKILL";

	/// The machine's directories holding a tool the fragments name, outside the
	/// root and the shares: where `PATH` finds it, and where that resolves
	/// to, so a toolchain installed under the home answers inside.
	fn tool_dirs(
		spec: &EnvironmentSpec,
		envs: &[(SmolStr, SmolStr)],
	) -> Vec<String> {
		use std::path::Path;
		use std::path::PathBuf;
		let visible = Self::ROOTFS
			.iter()
			.map(PathBuf::from)
			.chain(
				spec.environment
					.shares
					.iter()
					.map(|share| PathBuf::from(share.path.as_str())),
			)
			.collect::<Vec<_>>();
		let mut dirs = Vec::<PathBuf>::new();
		for program in spec.tools().map(Tool::program) {
			let found = PathBuf::from(Self::resolve(program, envs));
			if !found.is_absolute() || !found.exists() {
				continue;
			}
			let resolved = std::fs::canonicalize(&found).unwrap_or_default();
			for dir in [found.parent(), resolved.parent()]
				.into_iter()
				.flatten()
				.filter(|dir| *dir != Path::new(""))
			{
				if !visible.iter().any(|root| dir.starts_with(root))
					&& !dirs.iter().any(|known| known == dir)
				{
					dirs.push(dir.to_path_buf());
				}
			}
		}
		dirs.iter()
			.map(|dir| dir.to_string_lossy().to_string())
			.collect()
	}

	/// `program` as a path: hakoniwa calls `execve`, which searches no
	/// `PATH`, and the sandbox's `/usr` is the machine's, so the machine resolves it.
	fn resolve(program: &str, envs: &[(SmolStr, SmolStr)]) -> String {
		if program.contains('/') {
			return program.to_string();
		}
		envs.iter()
			.rev()
			.find(|(key, _)| key == "PATH")
			.map(|(_, path)| path.to_string())
			.unwrap_or_default()
			.split(':')
			.map(|dir| format!("{dir}/{program}"))
			.find(|candidate| fs_ext::exists(candidate).unwrap_or(false))
			.unwrap_or(program.to_string())
	}
}

impl EnvironmentEngineProvider for HakoniwaEngine {
	fn id(&self) -> &'static str { "sandbox" }

	fn limits(&self) -> EngineLimits { EngineLimits::default() }

	fn build(&self, _spec: &EnvironmentSpec) -> SendBoxedFuture<Result> {
		Box::pin(async { Ok(()) })
	}

	fn start(
		&self,
		spec: &EnvironmentSpec,
		process: &ChildProcess,
	) -> SendBoxedFuture<Result<EnvironmentProcess>> {
		let started = Self::launch(spec, process, None);
		Box::pin(async move {
			let Sandboxed {
				stdin,
				stdout,
				stderr,
				kill,
				scope,
				exit,
				..
			} = started.await?;
			let stdin =
				stdin.map(|pipe| Box::new(blocking::Unblock::new(pipe)) as _);
			let stdout =
				stdout.map(|pipe| Box::new(blocking::Unblock::new(pipe)) as _);
			let stderr =
				stderr.map(|pipe| Box::new(blocking::Unblock::new(pipe)) as _);
			EnvironmentProcess::new(stdin, stdout, stderr, async move {
				let answer = exit.await;
				kill.disarm();
				answer
			})
			.with_scope(scope)
			.xok()
		})
	}

	fn start_pty(
		&self,
		spec: &EnvironmentSpec,
		process: &ChildProcess,
		size: PtySize,
	) -> SendBoxedFuture<Result<PtyProcess>> {
		let started = Pseudoterminal::open(size).map(|terminal| {
			(
				Self::launch(spec, process, Some(terminal.clone())),
				terminal,
			)
		});
		Box::pin(async move {
			let (started, terminal) = started?;
			let Sandboxed {
				pid,
				pidfd,
				kill,
				exit,
				..
			} = started.await?;
			PtyProcess {
				pid: Some(pid),
				output: Box::new(terminal.reader()),
				input: Box::new(terminal.writer()),
				control: Arc::new(SandboxTerminal { terminal, pidfd }),
				exit: Box::pin(async move {
					let answer = exit.await;
					kill.disarm();
					answer
				}),
			}
			.xok()
		})
	}
}

/// A process started in a sandbox.
struct Sandboxed {
	pid: u32,
	pidfd: Option<Arc<PidFd>>,
	stdin: Option<std::io::PipeWriter>,
	stdout: Option<std::io::PipeReader>,
	stderr: Option<std::io::PipeReader>,
	/// Kills the sandbox and all in it.
	kill: KillOnDrop,
	/// The systemd scope it runs in.
	scope: SmolStr,
	/// Resolves to its exit code.
	exit: SendBoxedFuture<Result<i32>>,
}

/// The terminal of a process in a sandbox, which ends whole.
struct SandboxTerminal {
	terminal: Pseudoterminal,
	pidfd: Option<Arc<PidFd>>,
}

impl PtyControl for SandboxTerminal {
	fn resize(&self, size: PtySize) -> Result { self.terminal.resize(size) }

	fn end(&self) -> SendBoxedFuture<Result> {
		let terminal = self.terminal.clone();
		let pidfd = self.pidfd.clone();
		Box::pin(async move {
			terminal.hangup();
			if async_ext::timeout(
				Pseudoterminal::HANGUP_GRACE,
				terminal.closed(),
			)
			.await
			.is_ok()
			{
				return OK;
			}
			match pidfd {
				Some(pidfd) => pidfd.kill(),
				None => bevybail!("this kernel kills no sandbox by its pidfd"),
			}
			terminal.closed().await;
			OK
		})
	}
}

impl HakoniwaEngine {
	/// Starts `process` in the sandbox `spec` declares, its stdio piped or
	/// all of it `terminal`, the controlling terminal of a session it leads.
	fn launch(
		spec: &EnvironmentSpec,
		process: &ChildProcess,
		terminal: Option<Pseudoterminal>,
	) -> SendBoxedFuture<Result<Sandboxed>> {
		let envs = spec.process_envs(process);
		let unit = EnvironmentUnit::new(spec);
		let container = Self::container(spec, &envs, &unit);
		let cwd = spec.process_cwd(process);
		let program = Self::resolve(process.command(), &envs);
		let args = process
			.args()
			.iter()
			.map(|arg| arg.to_string())
			.collect::<Vec<_>>();
		Box::pin(async move {
			let mut container = container?;
			if terminal.is_some() {
				container.runctl(hakoniwa::Runctl::NewSession);
			}
			let stdio = || -> Result<hakoniwa::Stdio> {
				match &terminal {
					Some(terminal) => terminal.program_side()?.into(),
					None => hakoniwa::Stdio::piped(),
				}
				.xok()
			};
			let (stdin, stdout, stderr) = (stdio()?, stdio()?, stdio()?);
			let terminal = terminal.clone();
			let (spawned_send, spawned) = async_channel::bounded(1);
			let (exited_send, exited) = async_channel::bounded(1);
			std::thread::Builder::new()
				.name("beet-sandbox".into())
				.spawn(move || {
					let mut command = container.command(&program);
					command
						.args(&args)
						.current_dir(cwd.to_string())
						.stdin(stdin)
						.stdout(stdout)
						.stderr(stderr);
					for (key, value) in &envs {
						command.env(key, value);
					}
					let mut child = match command.spawn() {
						Ok(child) => child,
						Err(err) => {
							spawned_send.send_blocking(Err(err)).ok();
							return;
						}
					};
					// opened before the wait below reaps it, so the kill can
					// never reach another process given the same pid
					let pidfd = PidFd::open(child.id());
					let pipes = (
						child.stdin.take(),
						child.stdout.take(),
						child.stderr.take(),
					);
					let scope = unit.scope(child.id());
					spawned_send
						.send_blocking(Ok((
							child.id(),
							pipes,
							pidfd,
							scope.clone(),
						)))
						.ok();
					// the scope is delegated, which systemd watches no memory of,
					// so its kills are read as they happen until the exit
					let kills = MemoryEvents::open(&unit, &scope)
						.zip(PidFd::open(child.id()))
						.map(|(events, exit)| events.kills_until(&exit))
						.unwrap_or_default();
					let answer = child
						.wait()
						.map_err(|err| bevyhow!("sandbox wait: {err}"))
						.and_then(Self::exit_code)
						.and_then(|code| match kills {
							0 => Ok(code),
							_ => Err(unit.killed(&scope)),
						});
					// what it printed is read to its end from here, whoever is
					// left to ask how it ended
					if let Some(terminal) = terminal {
						terminal.close();
					}
					exited_send.send_blocking(answer).ok();
				})?;
			let (pid, (stdin, stdout, stderr), pidfd, scope) = spawned
				.recv()
				.await
				.map_err(|_| bevyhow!("sandbox spawn: its thread ended"))?
				.map_err(|err| bevyhow!("sandbox spawn: {err}"))?;
			let pidfd = pidfd.map(Arc::new);
			let kill = match pidfd.clone() {
				Some(pidfd) => KillOnDrop::new(move || pidfd.kill()),
				None => KillOnDrop::new(|| {}),
			};
			Sandboxed {
				pid,
				pidfd,
				stdin,
				stdout,
				stderr,
				kill,
				scope,
				exit: Box::pin(async move {
					exited.recv().await.map_err(|_| {
						bevyhow!("sandbox wait: its thread ended")
					})?
				}),
			}
			.xok()
		})
	}

	/// The code a finished sandbox answers.
	fn exit_code(status: hakoniwa::ExitStatus) -> Result<i32> {
		match status.exit_code {
			Some(code) => Ok(code),
			// the whole sandbox killed, ie at its memory ceiling or by its
			// dropped handle, its process with it
			None if status.reason == Self::KILLED => Ok(128 + 9),
			// a setup failure inside never ran the program
			None if status.code == Self::SETUP_FAILURE => {
				bevybail!("sandbox: {}", status.reason)
			}
			// a signal, 128 + its number
			None => Ok(status.code),
		}
	}
}

/// A process's pidfd, which signals that process alone however long it is
/// held, unlike its pid, which is free for reuse once it is reaped.
struct PidFd(std::os::fd::OwnedFd);

impl PidFd {
	/// Opens `pid`'s pidfd, `None` where the kernel has none (before 5.3).
	fn open(pid: u32) -> Option<Self> {
		use std::os::fd::FromRawFd;
		// SAFETY: `pidfd_open` takes a pid and no flags, and answers a new
		// file descriptor this process owns, or -1
		let fd = unsafe {
			libc::syscall(libc::SYS_pidfd_open, pid as libc::pid_t, 0)
		};
		// SAFETY: a nonnegative answer is a descriptor no one else holds
		(fd >= 0).then(|| {
			Self(unsafe { std::os::fd::OwnedFd::from_raw_fd(fd as i32) })
		})
	}

	/// Sends `SIGKILL`, a no-op once the process is reaped.
	fn kill(&self) {
		use std::os::fd::AsRawFd;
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
}

/// A cgroup's `memory.events`, which the kernel bumps and wakes a poller on
/// as it kills in the cgroup for want of memory.
struct MemoryEvents(std::fs::File);

impl MemoryEvents {
	/// `scope`'s, `None` where it has no cgroup.
	fn open(unit: &EnvironmentUnit, scope: &str) -> Option<Self> {
		let path = unit.cgroup(scope)?.join("memory.events");
		std::fs::File::open(path).ok().map(Self)
	}

	/// How many processes the kernel has killed in it, `None` once the
	/// cgroup is removed.
	fn kills(&self) -> Option<u64> {
		use std::os::unix::fs::FileExt;
		let mut buffer = [0u8; 512];
		let read = self.0.read_at(&mut buffer, 0).ok()?;
		String::from_utf8_lossy(&buffer[..read])
			.lines()
			.find_map(|line| line.strip_prefix("oom_kill "))
			.and_then(|count| count.trim().parse().ok())
	}

	/// Blocks until `process` exits, answering the most kills read: each is
	/// read as the kernel announces it, while the cgroup still stands.
	fn kills_until(&self, process: &PidFd) -> u64 {
		use std::os::fd::AsRawFd;
		let mut kills = self.kills().unwrap_or_default();
		loop {
			let mut fds = [
				libc::pollfd {
					fd: process.0.as_raw_fd(),
					events: libc::POLLIN,
					revents: 0,
				},
				libc::pollfd {
					fd: self.0.as_raw_fd(),
					events: libc::POLLPRI,
					revents: 0,
				},
			];
			// SAFETY: two valid descriptors, waiting with no timeout
			let ready = unsafe { libc::poll(fds.as_mut_ptr(), 2, -1) };
			kills = kills.max(self.kills().unwrap_or_default());
			// a pidfd reads once its process has exited
			let exited = fds[0].revents & libc::POLLIN != 0;
			let interrupted = ready < 0
				&& std::io::Error::last_os_error().kind()
					== std::io::ErrorKind::Interrupted;
			if exited || (ready < 0 && !interrupted) {
				return kills;
			}
		}
	}
}

/// The operator's subordinate range of one kind of id, `/etc/subuid` or
/// `/etc/subgid`, and the operator's own id, which maps to root beside it.
struct SubordinateIds {
	/// The operator's own id.
	own: u32,
	/// The first subordinate id.
	start: u32,
	/// How many subordinate ids follow it.
	count: u32,
}

impl SubordinateIds {
	/// The operator's user and group ranges.
	fn current() -> Result<(Self, Self)> {
		// SAFETY: `getuid` and `getgid` never fail
		let (uid, gid) = unsafe { (libc::getuid(), libc::getgid()) };
		let name = Self::user_name(uid)?;
		(
			Self::read("/etc/subuid", uid, &name)?,
			Self::read("/etc/subgid", gid, &name)?,
		)
			.xok()
	}

	/// The maps a user namespace takes, `(inside, outside, count)`: the
	/// operator as root, and the subordinate range from 1.
	fn maps(&self) -> [(u32, u32, u32); 2] {
		[(0, self.own, 1), (1, self.start, self.count)]
	}

	/// The first range `path` grants `own` by id or by `name`.
	fn read(path: &str, own: u32, name: &str) -> Result<Self> {
		fs_ext::read_to_string(path)?
			.lines()
			.filter_map(|line| {
				let mut fields = line.trim().split(':');
				let (owner, start, count) =
					(fields.next()?, fields.next()?, fields.next()?);
				(owner == name || owner == own.to_string()).then_some(())?;
				Self {
					own,
					start: start.parse().ok()?,
					count: count.parse().ok()?,
				}
				.xsome()
			})
			.next()
			.ok_or_else(|| {
				bevyhow!(
					"{path} grants {name} no subordinate ids, which an \
					environment mapping them needs"
				)
			})
	}

	/// The name `/etc/passwd` gives `uid`.
	fn user_name(uid: u32) -> Result<String> {
		fs_ext::read_to_string("/etc/passwd")?
			.lines()
			.find_map(|line| {
				let fields = line.split(':').collect::<Vec<_>>();
				(fields.get(2)? == &uid.to_string())
					.then(|| fields[0].to_string())
			})
			.ok_or_else(|| bevyhow!("/etc/passwd names no user {uid}"))
	}
}
