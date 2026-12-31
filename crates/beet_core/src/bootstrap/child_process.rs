//! The description of a child process launch, and (on native `fs` builds) the
//! machinery that runs it.
//!
//! The DESCRIPTION compiles everywhere: a wasm consumer authors a
//! [`ChildProcess`] (ie a deploy's runtime build) it cannot itself
//! run, exactly as it authors a stack it cannot apply. Everything that touches
//! `std::process` rides the `fs` feature and native targets.
use crate::prelude::*;
#[cfg(all(feature = "fs", not(target_arch = "wasm32")))]
use std::io::ErrorKind;
#[cfg(all(feature = "fs", not(target_arch = "wasm32")))]
use std::process::Output;

/// Helper for spawning processes with
/// easy stdout collection
#[derive(Debug, Clone, Get, SetWith)]
#[get(skip)]
pub struct ChildProcess {
	/// The command to run (e.g. "ls", "cargo")
	#[get]
	command: SmolStr,
	/// Arguments to pass to the command
	#[set_with(skip)]
	#[get]
	args: Vec<SmolStr>,
	/// Environment variables to set for the child process.
	#[set_with(skip)]
	#[get]
	envs: Vec<(SmolStr, SmolStr)>,
	/// Environment variables to remove from the inherited environment, eg an
	/// `AWS_SESSION_TOKEN` that must not ride beside an explicitly handed pair.
	#[set_with(skip)]
	#[get]
	env_removals: Vec<SmolStr>,
	/// Optional working directory for the command. If `None`, uses the current directory.
	#[set_with(unwrap_option)]
	#[get]
	cwd: Option<AbsPath>,
	/// Optional error message to use if the command is not found. If `None`, uses the default error.
	#[set_with(unwrap_option)]
	not_found: Option<SmolStr>,
	/// Spawn the child into its own process group (unix only), so
	/// [`ChildHandle::kill`] takes down the whole tree: a cli that is really a
	/// wrapper script (ie `wrangler`, npm's `chromedriver`) otherwise leaves its
	/// real process running after the wrapper dies, holding inherited stdio
	/// open. A group held by a [`ChildHandle`] ends with this process too,
	/// however that ends. Opt-in because a grouped child no longer receives the
	/// terminal's Ctrl+C with the parent, only its end: right for a child the
	/// caller kills itself (ie a bounded log tail), wrong for an interactive
	/// child the user stops (ie a monitor).
	group: bool,
	/// Values that must never be printed, see [`with_secret`](Self::with_secret).
	#[set_with(skip)]
	secrets: Vec<SmolStr>,
}

impl core::fmt::Display for ChildProcess {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		write!(f, "{}", self.redact(&self.command))?;
		for arg in &self.args {
			write!(f, " {}", self.redact(arg))?;
		}
		Ok(())
	}
}

/// Handle for a long-running child process.
/// Kills the process on drop unless [`detach`](ChildHandle::detach)ed, and
/// also supports explicit [`kill`](ChildHandle::kill).
#[cfg(all(feature = "fs", not(target_arch = "wasm32")))]
#[derive(Debug)]
pub struct ChildHandle {
	inner: async_process::Child,
	/// The child leads its own process group (see [`ChildProcess::with_group`]),
	/// so kill targets the group, not just the immediate child.
	group: bool,
	/// Ends the group once this process is gone, `None` for a child leading
	/// none, or one let go of.
	#[cfg(unix)]
	guard: Option<async_process::Child>,
	/// Let go by [`detach`](Self::detach), so dropping kills nothing.
	detached: bool,
}

#[cfg(all(feature = "fs", not(target_arch = "wasm32")))]
impl ChildHandle {
	/// Kill the child process — the whole process group for a
	/// [`with_group`](ChildProcess::with_group) child, so a wrapper-script cli's
	/// real process dies with it.
	pub fn kill(&mut self) -> Result<()> {
		#[cfg(unix)]
		if self.group {
			// a group outlives its leader, and one with nobody left is no error
			// SAFETY: takes a process group, the child's own id as its leader,
			// and a signal
			unsafe {
				libc::killpg(self.inner.id() as libc::pid_t, libc::SIGKILL)
			};
			self.guard = None;
		}
		self.inner
			.kill()
			.map_err(|err| bevyhow!("failed to kill child process: {err}"))
	}

	/// Starts what ends this child's group as this process does, even killed
	/// outright, where nothing is dropped: a shell waiting on a pipe only this
	/// process holds the other end of, in a group of its own so that no
	/// Ctrl+C ends it first.
	///
	/// ## Errors
	/// Errors where the shell does not start.
	#[cfg(unix)]
	fn guard_group(&mut self) -> Result {
		use std::os::unix::process::CommandExt;
		let mut command = std::process::Command::new("/bin/sh");
		command
			.args(["-c", "read -r _; kill -s KILL -- \"-$1\"", "sh"])
			.arg(self.inner.id().to_string())
			.process_group(0);
		self.guard = async_process::Command::from(command)
			.stdin(std::process::Stdio::piped())
			.stdout(std::process::Stdio::null())
			.stderr(std::process::Stdio::null())
			.kill_on_drop(true)
			.spawn()?
			.xmap(Some);
		OK
	}

	/// Ask the child to stop (`SIGTERM`), so a wrapper-script cli passes it on
	/// to its real process, and [`kill`](Self::kill) it where it has not exited
	/// within `grace`: for a child left in this process's group, where a
	/// terminal's Ctrl+C reaches it too.
	///
	/// ## Errors
	/// Errors where its status is not known, or it cannot be killed.
	#[cfg(unix)]
	pub async fn terminate(&mut self, grace: Duration) -> Result {
		if self.try_status()?.is_some() {
			return OK;
		}
		// one gone since is reaped below
		// SAFETY: takes a process id, held by the child until it is reaped, and
		// a signal
		unsafe { libc::kill(self.id() as libc::pid_t, libc::SIGTERM) };
		let start = Instant::now();
		while self.try_status()?.is_none() {
			if start.elapsed() > grace {
				return self.kill();
			}
			time_ext::sleep_millis(50).await;
		}
		OK
	}

	/// The child's process id.
	pub fn id(&self) -> u32 { self.inner.id() }

	/// Wait for the child process to complete and return its exit status.
	pub async fn status(&mut self) -> Result<std::process::ExitStatus> {
		self.inner
			.status()
			.await
			.map_err(|err| bevyhow!("child process failed: {err}"))
	}

	/// The child's exit status if it has exited, `None` while it runs.
	pub fn try_status(&mut self) -> Result<Option<std::process::ExitStatus>> {
		self.inner
			.try_status()
			.map_err(|err| bevyhow!("child process failed: {err}"))
	}

	/// Let the child outlive this handle, ie a desktop opener (`xdg-open`)
	/// that hands a url to the browser and must not die with the process
	/// that asked. The child is still reaped when it exits.
	pub fn detach(mut self) {
		// ended before it is dropped, which closes the pipe it waits on: a
		// guard still running takes that for this process's end, and ends the
		// group being let go of
		#[cfg(unix)]
		if let Some(guard) = &mut self.guard {
			guard.kill().ok();
		}
		self.detached = true;
	}

	/// Take the child's piped stdin, `None` unless spawned with
	/// [`spawn_piped`](ChildProcess::spawn_piped) or already taken.
	pub fn take_stdin(&mut self) -> Option<async_process::ChildStdin> {
		self.inner.stdin.take()
	}

	/// Take the child's piped stdout, `None` unless spawned with
	/// [`spawn_piped`](ChildProcess::spawn_piped) or already taken.
	pub fn take_stdout(&mut self) -> Option<async_process::ChildStdout> {
		self.inner.stdout.take()
	}

	/// Take the child's piped stderr, `None` unless spawned with
	/// [`spawn_piped`](ChildProcess::spawn_piped) or already taken.
	pub fn take_stderr(&mut self) -> Option<async_process::ChildStderr> {
		self.inner.stderr.take()
	}
}

#[cfg(all(feature = "fs", not(target_arch = "wasm32")))]
impl Drop for ChildHandle {
	fn drop(&mut self) {
		if !self.detached {
			self.kill().ok();
		}
	}
}

impl ChildProcess {
	/// Creates a new process with the given command and optional arguments.
	pub fn new(command: impl Into<SmolStr>) -> Self {
		Self {
			command: command.into(),
			args: Vec::new(),
			envs: Vec::new(),
			env_removals: Vec::new(),
			cwd: None,
			not_found: None,
			group: false,
			secrets: Vec::new(),
		}
	}

	/// Declare a value this invocation carries that must never be printed.
	///
	/// A failed command reports its own argv (which is how a reader knows what
	/// failed), so a password passed as an argument would otherwise land in the
	/// deploy log, the terminal scrollback and whatever ingests either. Every
	/// occurrence is replaced in the command's [`Display`] and in the error a
	/// non-zero exit raises, including inside the child's own stderr, which is
	/// where a cli is most likely to echo an argument back.
	///
	/// This is about what gets WRITTEN DOWN. The argument is still in the
	/// process's argv, exactly as `tofu apply -var` has always been.
	pub fn with_secret(mut self, secret: impl Into<SmolStr>) -> Self {
		let secret = secret.into();
		if !secret.is_empty() {
			self.secrets.push(secret);
		}
		self
	}

	/// `text` with every declared secret replaced.
	fn redact(&self, text: &str) -> String {
		self.secrets.iter().fold(text.to_string(), |text, secret| {
			text.replace(secret.as_str(), Self::REDACTED)
		})
	}

	/// What a declared secret prints as.
	pub const REDACTED: &'static str = "<redacted>";

	/// Sets the arguments to pass to the command, replacing any set before;
	/// [`with_arg`](Self::with_arg) adds one.
	pub fn with_args(
		mut self,
		args: impl IntoIterator<Item = impl Into<SmolStr>>,
	) -> Self {
		self.args = args.into_iter().map(Into::into).collect();
		self
	}

	/// Adds one argument, after those already set.
	pub fn with_arg(mut self, arg: impl Into<SmolStr>) -> Self {
		self.args.push(arg.into());
		self
	}

	/// Sets environment variables for the child process, replacing any set
	/// before; [`with_env`](Self::with_env) adds one.
	pub fn with_envs(
		mut self,
		envs: impl IntoIterator<Item = (impl Into<SmolStr>, impl Into<SmolStr>)>,
	) -> Self {
		self.envs = envs
			.into_iter()
			.map(|(k, v)| (k.into(), v.into()))
			.collect();
		self
	}

	/// Starts it with `envs` and none of this process's own variables.
	pub fn with_only_envs(
		self,
		envs: impl IntoIterator<Item = (impl Into<SmolStr>, impl Into<SmolStr>)>,
	) -> Self {
		let mut process = self.with_envs(envs);
		let removals = process
			.inherited_envs()
			.into_iter()
			.map(|(key, _)| key)
			.filter(|key| !process.envs.iter().any(|(kept, _)| kept == key))
			.collect::<Vec<_>>();
		process.env_removals.extend(removals);
		process
	}

	/// The variables of this process's own that it is started with, beside
	/// those [set](Self::with_envs) on it.
	pub fn inherited_envs(&self) -> Vec<(SmolStr, SmolStr)> {
		env_ext::vars()
			.into_iter()
			.filter(|(key, _)| !self.env_removals.contains(key))
			.collect()
	}

	/// Adds one environment variable for the child process.
	pub fn with_env(
		mut self,
		key: impl Into<SmolStr>,
		value: impl Into<SmolStr>,
	) -> Self {
		self.envs.push((key.into(), value.into()));
		self
	}

	/// Remove an environment variable from the inherited environment for the child
	/// process. Needed when an inherited var is actively harmful, eg an
	/// `AWS_SESSION_TOKEN` beside an explicitly handed long-lived pair, which
	/// then authenticates as nobody.
	pub fn without_env(mut self, key: impl Into<SmolStr>) -> Self {
		self.env_removals.push(key.into());
		self
	}

	/// Deliver `config` to a beet child process: scrub every inherited `BEET_*`
	/// var from its environment, then append the config's argv.
	///
	/// When beet spawns beet, ambient config inheritance is a bug class rather
	/// than a convenience: the parent constructs the child's config field by
	/// field and this hands it over, so a leak is unrepresentable and propagation
	/// is code you can read.
	///
	/// ```ignore
	/// let child = BootstrapConfig {
	///     package: config.package.clone(), // deliberate inheritance
	///     ..default()                  // everything else: not inherited
	/// };
	/// ChildProcess::new("beet").with_bootstrap(&child)?
	/// ```
	///
	/// Only `BEET_*` names are scrubbed, so SDK-convention secrets
	/// (`AWS_ACCESS_KEY_ID`, …) still inherit where a child legitimately needs
	/// them. A variable the launch shares with its children
	/// ([`env_ext::share_with_children`], ie a runtime key) is handed over
	/// as it is set, since parent and child are one runtime: never config,
	/// so never argv.
	pub fn with_bootstrap(mut self, config: &BootstrapConfig) -> Result<Self> {
		self = self.scrub_beet_env();
		// with no `std` there is no environment to share
		#[cfg(feature = "std")]
		self.envs.extend(env_ext::shared_with_children());
		self.args.extend(config.to_argv()?);
		self.xok()
	}

	/// Remove every inherited `BEET_*` variable, the prefix rule both
	/// [`with_bootstrap`](Self::with_bootstrap) and
	/// [`without_launch_env`](Self::without_launch_env) start from, see
	/// [`env_ext::beet_var_names`].
	fn scrub_beet_env(mut self) -> Self {
		self.env_removals.extend(env_ext::beet_var_names());
		self
	}

	/// Strip this launch's own configuration from the child's environment:
	/// every `BEET_*` name and `BEET_WORKSPACE_ROOT`, which is the whole of what
	/// beet itself reads at launch (`BootstrapConfig::env_names`).
	///
	/// The opposite of [`with_bootstrap`](Self::with_bootstrap), and for the
	/// opposite child. A FOREIGN tool inheriting `BEET_WORKSPACE_ROOT` or
	/// `BEET_PACKAGE` is not configured, it is rebound: a beet binary of another
	/// repo run this way resolves this repo's workspace and addresses this
	/// repo's stacks. A beet child that *does* belong to this launch is
	/// [`with_bootstrap`](Self::with_bootstrap)'s job, which constructs the
	/// child's config field by field.
	///
	/// A variable another tool owns is left alone however much it shapes a
	/// launch: `HOME`, `XDG_CONFIG_HOME`, `CARGO_TARGET_DIR`, `RUST_LOG` and
	/// the `AWS_*` SDK conventions are what the foreign child is there to
	/// read.
	pub fn without_launch_env(mut self) -> Self {
		self = self.scrub_beet_env();
		self.env_removals
			.extend(BootstrapConfig::env_names().map(SmolStr::from));
		self
	}
}

/// Running the described process: native-only, since the description alone is
/// what a wasm consumer holds.
#[cfg(all(feature = "fs", not(target_arch = "wasm32")))]
impl ChildProcess {
	/// This same binary as a child that IS this launch serving another route:
	/// this launch's own knobs, then `args` (a route and its params), so a
	/// knob `args` repeats wins, the last occurrence of a param being the one
	/// read, and every other one carries over. How a
	/// verb that holds a credential for one command runs it, ie
	/// `beet admin -- shared/plan`: the route resolves the same workspace,
	/// entry and stage, and the environment is inherited, credential and all.
	///
	/// The binary rather than `args[0]` on `PATH`: the args name a route this
	/// binary serves, not a program, and most machines never installed `beet`
	/// onto `PATH`.
	pub fn this_launch(
		args: impl IntoIterator<Item = impl Into<SmolStr>>,
	) -> Result<Self> {
		let args = BootstrapConfig::get()
			.to_argv()?
			.into_iter()
			.chain(args.into_iter().map(Into::into))
			.collect::<Vec<SmolStr>>();
		Self::new(Self::running_binary()?).with_args(args).xok()
	}

	/// The binary this process runs, though its file was since replaced, ie by
	/// a build or an update.
	fn running_binary() -> Result<String> {
		let binary = std::env::current_exe().map_err(|err| {
			bevyhow!("cannot find this binary to run it again: {err}")
		})?;
		match binary.exists() || !cfg!(target_os = "linux") {
			true => binary.to_string_lossy().to_string(),
			false => format!("/proc/{}/exe", std::process::id()),
		}
		.xok()
	}

	/// The configured command: program, args, cwd, env additions and removals,
	/// and the unix process group when requested. The single place that
	/// translation happens, so every run/spawn variant below is only a choice of
	/// how to drive it.
	///
	/// Built as a `std` command because the unix process-group extension applies
	/// there and `async_process`'s sealed `CommandExt` does not expose it; an
	/// async caller converts with `async_process::Command::from`.
	pub(super) fn into_command_std(&self) -> std::process::Command {
		let mut cmd = std::process::Command::new(self.command.as_str());
		// removals first, so an explicit value beats a blanket strip: a
		// `without_launch_env` child still receives a document record that
		// happens to be named like a launch variable.
		for key in &self.env_removals {
			cmd.env_remove(key.as_str());
		}
		for (key, val) in &self.envs {
			cmd.env(key.as_str(), val.as_str());
		}
		if let Some(dir) = &self.cwd {
			cmd.current_dir(dir);
		}
		cmd.args(self.args.iter().map(SmolStr::as_str));
		#[cfg(unix)]
		if self.group {
			use std::os::unix::process::CommandExt;
			// pgid 0 = a fresh group led by the child, so kill can target `-pid`.
			cmd.process_group(0);
		}
		cmd
	}

	/// Start the command to run on however this process ends, leading a session
	/// of its own with no terminal, its stdin empty and what it prints added to
	/// the file at `log`. What this answers resolves as it exits, where this
	/// process is still here to be told, and dropped leaves it running.
	///
	/// ## Errors
	/// Errors where it does not start.
	#[cfg(unix)]
	pub fn spawn_apart(
		self,
		log: impl AsRef<std::path::Path>,
	) -> Result<
		impl 'static + Send + Future<Output = Result<std::process::ExitStatus>>,
	> {
		let command = self.into_command_std();
		let output = std::fs::OpenOptions::new()
			.create(true)
			.append(true)
			.open(log)?;
		cfg_if! {
			if #[cfg(target_os = "linux")] {
				let mut leader = super::session_leader::SessionLeader::spawn_apart(
					&command,
					output.into(),
				)
				.map_err(|err| self.map_spawn_error(err))?;
				async move { leader.status().await }.xok()
			} else {
				use std::os::unix::process::CommandExt;
				let mut command = command;
				command
					.stdin(std::process::Stdio::null())
					.stdout(output.try_clone()?)
					.stderr(output);
				// SAFETY: runs between fork and exec, making only the system
				// calls `lead_session` names, each safe there
				unsafe {
					command.pre_exec(Self::lead_session);
				}
				let mut child = async_process::Command::from(command)
					.spawn()
					.map_err(|err| self.map_spawn_error(err))?;
				async move { child.status().await?.xok() }.xok()
			}
		}
	}

	/// What does what it does by default in a program leading a session: every
	/// signal a terminal sends and a broken pipe, any of which this process, or
	/// the script's background it was started in, may ignore.
	#[cfg(unix)]
	pub(super) const LEADER_SIGNALS: [libc::c_int; 10] = [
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
	];

	/// Between fork and exec, makes the child lead a session of its own, with
	/// no terminal until it is given one and the default action for each of
	/// [`LEADER_SIGNALS`](Self::LEADER_SIGNALS).
	#[cfg(all(unix, not(target_os = "linux")))]
	pub(super) fn lead_session() -> std::io::Result<()> {
		// SAFETY: `signal` and `setsid` are safe between fork and exec, and
		// take no pointer
		unsafe {
			for signal in Self::LEADER_SIGNALS {
				libc::signal(signal, libc::SIG_DFL);
			}
			match libc::setsid() {
				-1 => Err(std::io::Error::last_os_error()),
				_ => Ok(()),
			}
		}
	}

	/// This same binary with `args` alone, none of this launch's own knobs, ie
	/// a runtime of its own beside this one.
	///
	/// ## Errors
	/// Errors where this process's binary is not known.
	pub fn this_binary(
		args: impl IntoIterator<Item = impl Into<SmolStr>>,
	) -> Result<Self> {
		Self::new(Self::running_binary()?)
			.with_args(args.into_iter().map(Into::into))
			.without_launch_env()
			.xok()
	}

	/// Run the command, collecting stdout
	#[track_caller]
	pub fn run(self) -> Result<Output> {
		self.into_command_std()
			.output()
			.xmap(|result| self.map_result(result))?
			.xmap(|output| self.map_output(output))
	}

	/// Run the command, collecting stdout
	#[track_caller]
	pub fn run_stdout(self) -> Result<String> {
		self.run()
			.map(|output| String::from_utf8_lossy(&output.stdout).to_string())
	}

	/// Convert this `ChildProcess` into an `async_process::Command` without
	/// running it.
	pub fn into_command_async(self) -> async_process::Command {
		self.into_command_std().into()
	}

	/// Run the command asynchronously using `async_process`, collecting stdout.
	pub async fn run_async(self) -> Result<Output> {
		async_process::Command::from(self.into_command_std())
			.output()
			.await
			.xmap(|result| self.map_result(result))?
			.xmap(|output| self.map_output(output))
	}

	/// Run the command asynchronously with `input` written to its stdin, which
	/// is then closed, collecting stdout.
	///
	/// The shape a filter takes: a value handed to a tool and its answer read
	/// back, with nothing landing on disk in between. That matters when the
	/// value is a private key, which is why this exists rather than a temporary
	/// file and two invocations.
	pub async fn run_async_stdin(
		self,
		input: impl AsRef<[u8]>,
	) -> Result<Output> {
		use futures_lite::AsyncWriteExt;
		let mut cmd = async_process::Command::from(self.into_command_std());
		cmd.stdin(std::process::Stdio::piped())
			.stdout(std::process::Stdio::piped())
			.stderr(std::process::Stdio::piped());
		let mut child = cmd.spawn().map_err(|err| self.map_spawn_error(err))?;
		let mut stdin = child
			.stdin
			.take()
			.ok_or_else(|| bevyhow!("{self}: stdin was not piped"))?;
		stdin.write_all(input.as_ref()).await?;
		// the child reads to EOF, so the pipe must close before the wait below
		drop(stdin);
		child
			.output()
			.await
			.xmap(|result| self.map_result(result))?
			.xmap(|output| self.map_output(output))
	}

	/// Run the command, collecting stdout
	pub async fn run_async_stdout(self) -> Result<String> {
		self.run_async()
			.await
			.map(|output| String::from_utf8_lossy(&output.stdout).to_string())
	}

	/// Run the command asynchronously, answering its output whatever its exit
	/// status, for a tool that reports its failure on stdout, ie `tofu -json`.
	/// Every declared secret is redacted from both streams.
	pub async fn run_async_unchecked(self) -> Result<Output> {
		let output = async_process::Command::from(self.into_command_std())
			.output()
			.await
			.xmap(|result| self.map_result(result))?;
		Output {
			status: output.status,
			stdout: self.redact_bytes(output.stdout),
			stderr: self.redact_bytes(output.stderr),
		}
		.xok()
	}

	/// Spawn the command as a long-running child process, sharing the parent's
	/// stdio. Returns a [`ChildHandle`] that kills the process on drop.
	pub fn spawn(self) -> Result<ChildHandle> {
		self.spawn_with(async_process::Command::from(self.into_command_std()))
	}

	/// Spawn the command as [`spawn`](Self::spawn) does, what it prints going
	/// to stderr: a child whose banner and log are a log, never the answer.
	pub fn spawn_logged(self) -> Result<ChildHandle> {
		let mut cmd = async_process::Command::from(self.into_command_std());
		cmd.stdout(std::io::stderr());
		self.spawn_with(cmd)
	}

	/// Spawn the command with stdin, stdout and stderr piped, so the caller
	/// writes the child's input and reads its output instead of the child
	/// sharing the terminal.
	///
	/// The shape a protocol-speaking child needs: a request written to
	/// [`take_stdin`](ChildHandle::take_stdin), an event stream read from
	/// [`take_stdout`](ChildHandle::take_stdout).
	pub fn spawn_piped(self) -> Result<ChildHandle> {
		let mut cmd = async_process::Command::from(self.into_command_std());
		cmd.stdin(std::process::Stdio::piped())
			.stdout(std::process::Stdio::piped())
			.stderr(std::process::Stdio::piped());
		self.spawn_with(cmd)
	}

	/// A failure to start the process, naming what was missing, since a bare
	/// `NotFound` names neither the working directory nor the executable: a
	/// missing [`cwd`](Self::with_cwd) says so, and a missing executable maps
	/// onto the configured [`not_found`](Self::with_not_found) message.
	pub(super) fn map_spawn_error(&self, err: std::io::Error) -> BevyError {
		if err.kind() != ErrorKind::NotFound {
			return err.into();
		}
		if let Some(dir) = self
			.cwd
			.as_ref()
			.filter(|dir| matches!(fs_ext::exists(dir), Ok(false)))
		{
			return bevyhow!(
				"cannot run `{}`: its working directory {dir} does not exist",
				self.command
			);
		}
		match &self.not_found {
			Some(msg) => bevyhow!("{msg}"),
			None => bevyhow!("cannot run `{}`: {err}", self.command),
		}
	}

	/// Spawn a prepared command, mapping a missing executable onto the
	/// configured [`not_found`](Self::with_not_found) message.
	pub(super) fn spawn_with(
		&self,
		mut cmd: async_process::Command,
	) -> Result<ChildHandle> {
		let child = cmd.spawn().map_err(|err| self.map_spawn_error(err))?;
		#[cfg_attr(not(unix), allow(unused_mut))]
		let mut handle = ChildHandle {
			inner: child,
			group: self.group,
			#[cfg(unix)]
			guard: None,
			detached: false,
		};
		#[cfg(unix)]
		if self.group {
			handle.guard_group()?;
		}
		handle.xok()
	}

	fn map_result(
		&self,
		result: Result<Output, std::io::Error>,
	) -> Result<Output> {
		result.map_err(|err| self.map_spawn_error(err))
	}

	/// A stream with every declared secret replaced, its bytes as they were
	/// when none is declared.
	fn redact_bytes(&self, bytes: Vec<u8>) -> Vec<u8> {
		match self.secrets.is_empty() {
			true => bytes,
			false => self.redact(&String::from_utf8_lossy(&bytes)).into_bytes(),
		}
	}
	#[track_caller]
	fn map_output(&self, output: Output) -> Result<Output> {
		if output.status.success() {
			output.xok()
		} else {
			bevybail!(
				"process failed: {}
exited with non-zero status: {}
{}",
				self,
				output.status,
				self.redact(&String::from_utf8_lossy(&output.stderr))
			)
		}
	}
}

#[cfg(all(test, feature = "fs", not(target_arch = "wasm32")))]
mod test {
	use crate::prelude::*;

	/// A route run as this launch runs THIS binary, with the route after the
	/// launch's knobs so a knob it repeats wins.
	///
	/// REGRESSION: `beet admin -- <verb>` once spawned the first argument as a
	/// program, so the AWS mint verb (since folded into the elevated deploy)
	/// died on `No such file or directory` AFTER the mfa code had been typed
	/// and spent: the expensive kind of bug, since the cost is a credential
	/// rather than a retry.
	#[crate::test]
	fn this_launch_runs_this_binary() {
		let rendered =
			ChildProcess::this_launch(["mail/deploy", "--stage=prod"])
				.unwrap()
				.to_string();
		let (binary, args) = rendered.split_once(' ').unwrap();
		std::path::Path::new(binary).is_file().xpect_true();
		args.xpect_ends_with("mail/deploy --stage=prod");
	}

	/// A child leading a group and starting a job, whose pid it writes to
	/// `told`.
	#[cfg(target_os = "linux")]
	fn starting_a_job(told: impl core::fmt::Display) -> ChildProcess {
		ChildProcess::new("sh")
			.with_args([
				"-c",
				"sleep 1031 & echo $! > \"$1\"; wait",
				"sh",
				&told.to_string(),
			])
			.with_group(true)
	}

	/// The pid of the job, once it is written to `told`.
	#[cfg(target_os = "linux")]
	async fn job_started(told: &AbsPath) -> u32 {
		poll_ext::poll_async(async || {
			match fs_ext::read_to_string(told)
				.unwrap_or_default()
				.trim()
				.parse::<u32>()
			{
				Ok(job) => ControlFlow::Break(job),
				Err(_) => ControlFlow::Continue(()),
			}
			.xok()
		})
		.await
		.unwrap()
	}

	#[cfg(target_os = "linux")]
	async fn until_ended(pid: u32) {
		poll_ext::poll_async(async || {
			match process_ext::is_running(pid) {
				true => ControlFlow::Continue(()),
				false => ControlFlow::Break(()),
			}
			.xok()
		})
		.await
		.unwrap();
	}

	/// A child leading a group takes what it started with it, and one that has
	/// gone already leaves nothing to end.
	#[cfg(target_os = "linux")]
	#[crate::test]
	async fn kills_all_its_group() {
		let dir = TempDir::new().unwrap();
		let told = dir.path().join("pid");
		let mut child = starting_a_job(&told).spawn().unwrap();
		let guard = child.guard.as_ref().unwrap().id();
		let job = job_started(&told).await;
		process_ext::is_running(job).xpect_true();
		for _ in 0..2 {
			child.kill().unwrap();
			until_ended(job).await;
			until_ended(guard).await;
		}
	}

	/// A group let go of outlives its handle, nothing left to end it.
	#[cfg(target_os = "linux")]
	#[crate::test]
	async fn a_detached_group_has_no_guard() {
		let dir = TempDir::new().unwrap();
		let told = dir.path().join("pid");
		let child = starting_a_job(&told).spawn().unwrap();
		let (group, guard) = (child.id(), child.guard.as_ref().unwrap().id());
		let job = job_started(&told).await;
		child.detach();
		until_ended(guard).await;
		process_ext::is_running(job).xpect_true();
		// SAFETY: takes the group started above, whose leader still runs, and
		// a signal
		unsafe { libc::killpg(group as libc::pid_t, libc::SIGKILL) };
		until_ended(job).await;
	}

	/// Marks the child run of [`a_group_ends_with_its_holder`], followed by
	/// where the job's pid is written.
	#[cfg(target_os = "linux")]
	const HOLDER_FLAG: &str = "--group-told=";

	/// A group ends with the process holding it, though that is killed outright
	/// and drops nothing.
	#[cfg(target_os = "linux")]
	#[crate::test]
	async fn a_group_ends_with_its_holder() {
		if let Some(told) = env_ext::args()
			.iter()
			.find_map(|arg| arg.strip_prefix(HOLDER_FLAG))
		{
			let _held = starting_a_job(told).spawn().unwrap();
			return core::future::pending().await;
		}
		let dir = TempDir::new().unwrap();
		let told = dir.path().join("pid");
		let mut holder = process_ext::this_test([
			"a_group_ends_with_its_holder",
			"--quiet",
			&format!("{HOLDER_FLAG}{told}"),
		])
		.unwrap()
		.spawn()
		.unwrap();
		let job = job_started(&told).await;
		process_ext::is_running(job).xpect_true();
		holder.kill().unwrap();
		holder.wait().unwrap();
		until_ended(job).await;
	}

	/// A child asked to stop ends in its own way, and one that will not is
	/// killed.
	#[cfg(target_os = "linux")]
	#[crate::test]
	async fn terminates_or_kills() {
		for (on_term, grace, code) in [
			("exit 3", Duration::from_secs(60), 3),
			("", Duration::from_millis(100), 128 + libc::SIGKILL),
		] {
			let dir = TempDir::new().unwrap();
			let ready = dir.path().join("ready");
			let mut child = ChildProcess::new("sh")
				.with_args([
					"-c",
					&format!(
						"trap '{on_term}' TERM; echo > {ready}; \
						 while :; do sleep 0.05; done"
					),
				])
				.spawn()
				.unwrap();
			poll_ext::poll_async(async || {
				match fs_ext::exists(&ready)? {
					true => ControlFlow::Break(()),
					false => ControlFlow::Continue(()),
				}
				.xok()
			})
			.await
			.unwrap();
			child.terminate(grace).await.unwrap();
			process_ext::exit_code(child.status().await.unwrap())
				.xpect_eq(code);
		}
	}

	/// A failed process reports its own argv, which is how a reader knows what
	/// failed and also how a password reaches a deploy log. A declared secret
	/// is gone from every rendering of the command.
	#[crate::test]
	fn a_declared_secret_never_prints() {
		ChildProcess::new("aws")
			.with_args(["ssm", "put-parameter", "--value", "hunter2"])
			.with_secret("hunter2")
			.to_string()
			.xpect_eq("aws ssm put-parameter --value <redacted>");
	}

	/// An undeclared value prints, which is the whole reason declaring is
	/// explicit: this type cannot guess which argument is the password.
	#[crate::test]
	fn an_undeclared_value_prints() {
		ChildProcess::new("echo")
			.with_args(["hunter2"])
			.to_string()
			.xpect_eq("echo hunter2");
	}

	/// A strip and a set of the same name is not a contradiction: the set is
	/// the deliberate one, so it wins. `secrets/exec` depends on it, since a
	/// document may hold a record named like a launch variable
	/// (`BEET_SSH_HOST_KEY`).
	#[crate::test]
	fn an_explicit_value_beats_a_strip() {
		ChildProcess::new("sh")
			.with_args(["-c", "printf %s \"$BEET_TEST_ORDER\""])
			.without_env("BEET_TEST_ORDER")
			.with_env("BEET_TEST_ORDER", "kept")
			.run_stdout()
			.unwrap()
			.xpect_eq("kept");
	}

	/// A beet child is stripped of the launch's `BEET_*` variables but for
	/// the ones it shares with its children.
	#[crate::test]
	fn a_bootstrapped_child_keeps_shared_variables() {
		// SAFETY: test-only, names no other test reads
		unsafe {
			env_ext::set_var("BEET_TEST_SHARED", "shared").unwrap();
			env_ext::set_var("BEET_TEST_UNSHARED", "unshared").unwrap();
		}
		env_ext::share_with_children("BEET_TEST_SHARED");
		ChildProcess::new("sh")
			.with_args([
				"-c",
				"printf %s \"$BEET_TEST_SHARED,$BEET_TEST_UNSHARED\"",
			])
			.with_bootstrap(&default())
			.unwrap()
			.run_stdout()
			.unwrap()
			.xpect_eq("shared,");
		unsafe {
			env_ext::remove_var("BEET_TEST_SHARED").unwrap();
			env_ext::remove_var("BEET_TEST_UNSHARED").unwrap();
		}
	}

	/// The child's own stderr is where a cli is most likely to echo an argument
	/// back, so the redaction has to reach the error text too.
	#[crate::test]
	async fn a_secret_echoed_back_is_redacted() {
		let err = ChildProcess::new("sh")
			.with_args(["-c", "echo hunter2 >&2; exit 1"])
			.with_secret("hunter2")
			.run_async()
			.await
			.unwrap_err()
			.to_string();
		err.contains("hunter2").xpect_false();
		err.xpect_contains("<redacted>");
	}

	/// A failed run still answers its output, for a tool reporting its failure
	/// on stdout, redacted as an error would be.
	#[crate::test]
	async fn an_unchecked_run_answers_a_failure() {
		let output = ChildProcess::new("sh")
			.with_args(["-c", "echo hunter2 failed; exit 3"])
			.with_secret("hunter2")
			.run_async_unchecked()
			.await
			.unwrap();
		output.status.code().xpect_eq(Some(3));
		String::from_utf8(output.stdout)
			.unwrap()
			.xpect_eq("<redacted> failed\n");
	}

	/// A spawn into a directory that is gone names the directory, where the
	/// os error alone reads like a missing executable.
	#[crate::test]
	async fn a_missing_working_directory_is_named() {
		let dir = TempDir::new().unwrap();
		let absent = dir.path().join("absent");
		ChildProcess::new("sh")
			.with_cwd(absent.clone())
			.run_async()
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains(&format!(
				"working directory {absent} does not exist"
			));
	}

	/// A dropped handle kills its child, a detached one lets it finish: what
	/// a desktop opener needs, since `xdg-open` killed on the spot opens no
	/// browser.
	#[crate::test]
	async fn a_detached_child_outlives_its_handle() {
		let dir = TempDir::new().unwrap();
		let spawn_touching = |name: &str| {
			ChildProcess::new("sh")
				.with_args([
					"-c",
					&format!("sleep 0.2; touch {}", dir.path().join(name)),
				])
				.spawn()
				.unwrap()
		};
		drop(spawn_touching("killed"));
		spawn_touching("detached").detach();
		// both sleep alike, so once the detached one lands the killed one
		// would have too; a fixed wait loses that race on a loaded machine
		poll_ext::poll(|| {
			match fs_ext::exists(dir.path().join("detached"))? {
				true => ControlFlow::Break(()),
				false => ControlFlow::Continue(()),
			}
			.xok()
		})
		.await
		.unwrap();
		fs_ext::exists(dir.path().join("killed"))
			.unwrap()
			.xpect_false();
	}

	/// A missing executable with no configured message still names itself.
	#[crate::test]
	fn a_missing_executable_is_named() {
		ChildProcess::new("beet-no-such-executable")
			.run()
			.unwrap_err()
			.to_string()
			.xpect_contains("cannot run `beet-no-such-executable`");
	}
}
