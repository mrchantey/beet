use crate::prelude::*;
use beet_core::exports::futures_lite::AsyncRead;
use beet_core::exports::futures_lite::AsyncReadExt;
use beet_core::exports::futures_lite::AsyncWrite;
use beet_core::exports::futures_lite::future;
use beet_core::exports::futures_lite::io;
use beet_core::prelude::bevy_ecs::error::ErrorContext;
use beet_core::prelude::bevy_reflect::TypeRegistry;
use beet_core::prelude::*;
use beet_net::exports::bytes::Bytes;
use beet_net::prelude::*;
use std::sync::Arc;

/// The engine an [`Environment`] runs on: the erased handle every engine
/// component ([`DirectEngine`], [`HakoniwaEngine`], [`PodmanEngine`]) lands on
/// its entity, resolved by ancestry as a [`BlobStore`] is, so one engine
/// declared on a runner serves every environment beneath it and a consumer
/// never names an engine.
///
/// It verifies or builds an environment, then starts a process in it with a
/// live two-way stream. Sharing a path, passing a device and reaching the
/// gateway are the environment's, each engine refusing at provision what it
/// cannot carry ([`EngineLimits`]).
#[derive(Clone, Component)]
pub struct EnvironmentEngine {
	provider: Arc<dyn EnvironmentEngineProvider>,
	describe: Arc<DescribeEngineFn>,
}

/// Describes the component an engine is.
type DescribeEngineFn =
	dyn 'static + Send + Sync + Fn(&TypeRegistry) -> Result<DescribedComponent>;

/// What an engine implements, the linked and the driven alike (design item
/// 58). Its futures own what they read, so a provider clones the
/// [`EnvironmentSpec`] parts it needs.
pub trait EnvironmentEngineProvider: 'static + Send + Sync {
	/// Names the engine, ie `direct`, `sandbox`, `container`.
	fn id(&self) -> &'static str;

	/// What this engine cannot carry, refused at provision.
	fn limits(&self) -> EngineLimits;

	/// Builds what a built engine runs: an image, nothing for `direct` and
	/// `sandbox`.
	fn build(&self, spec: &EnvironmentSpec) -> SendBoxedFuture<Result>;

	/// Starts `process` inside `spec`, its stdio piped.
	fn start(
		&self,
		spec: &EnvironmentSpec,
		process: &ChildProcess,
	) -> SendBoxedFuture<Result<EnvironmentProcess>>;

	/// Starts `process` inside `spec` on a pseudoterminal of `size`, its
	/// controlling terminal, never asked of an engine whose limits say it
	/// carries none ([`EngineLimits::no_terminal`]).
	fn start_pty(
		&self,
		spec: &EnvironmentSpec,
		process: &ChildProcess,
		size: PtySize,
	) -> SendBoxedFuture<Result<PtyProcess>>;
}

impl core::fmt::Debug for EnvironmentEngine {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.debug_struct("EnvironmentEngine")
			.field("provider", &self.provider.id())
			.finish()
	}
}

impl EnvironmentEngine {
	/// The erased handle over `provider`.
	pub fn new<
		T: Clone + Reflect + TypePath + Component + EnvironmentEngineProvider,
	>(
		provider: T,
	) -> Self {
		let component = provider.clone();
		Self {
			provider: Arc::new(provider),
			describe: Arc::new(move |registry| {
				DescribedComponent::new(&component, registry)
			}),
		}
	}

	/// Component hook landing the handle over an engine component on its
	/// entity: `#[component(on_insert = EnvironmentEngine::on_insert::<Self>)]`.
	pub fn on_insert<
		T: Clone + Reflect + TypePath + Component + EnvironmentEngineProvider,
	>(
		mut world: DeferredWorld,
		cx: HookContext,
	) {
		match world.entity(cx.entity).get_or_else::<T>().cloned() {
			Ok(provider) => {
				world
					.commands()
					.entity(cx.entity)
					.insert(EnvironmentEngine::new(provider));
			}
			Err(err) => {
				world.fallback_error_handler()(err, ErrorContext::Command {
					name: core::any::type_name_of_val(
						&EnvironmentEngine::on_insert::<T>,
					)
					.into(),
				});
			}
		}
	}

	/// The engine's component, for another process of this machine to land the
	/// same one on an entity of its own.
	pub fn describe(
		&self,
		registry: &TypeRegistry,
	) -> Result<DescribedComponent> {
		(self.describe)(registry)
	}

	/// The engine's name.
	pub fn id(&self) -> &'static str { self.provider.id() }

	/// What the engine cannot carry.
	pub fn limits(&self) -> EngineLimits { self.provider.limits() }

	/// Builds `spec` where it is built.
	pub async fn build(&self, spec: &EnvironmentSpec) -> Result {
		self.provider.build(spec).await
	}

	/// Starts `process` inside `spec`, refusing what the engine cannot carry.
	pub async fn start(
		&self,
		spec: &EnvironmentSpec,
		process: &ChildProcess,
	) -> Result<EnvironmentProcess> {
		self.limits().refuse(spec)?;
		self.provider.start(spec, process).await
	}

	/// Starts `process` inside `spec` on a pseudoterminal of `size`, ie a
	/// shell, refusing what the engine cannot carry, a terminal among it.
	pub async fn start_pty(
		&self,
		spec: &EnvironmentSpec,
		process: &ChildProcess,
		size: PtySize,
	) -> Result<PtyProcess> {
		let limits = self.limits();
		limits.refuse(spec)?;
		if limits.no_terminal {
			bevybail!(
				"environment {} asks what its engine cannot carry: a terminal",
				spec.name()
			);
		}
		self.provider.start_pty(spec, process, size).await
	}

	/// Builds `spec` where it is built, then proves every tool and device it
	/// declares by probing from inside, refusing first a closed network its
	/// declarations reach past, installing a tool into the
	/// environment's home where it declares how, and refusing with all that
	/// is still missing.
	pub async fn provision(&self, spec: &EnvironmentSpec) -> Result {
		self.limits().refuse(spec)?;
		spec.refuse_unreachable_hosts()?;
		self.build(spec).await?;
		let mut missing = Vec::new();
		for device in spec.devices() {
			if !fs_ext::exists(device)? {
				missing.push(format!("device {device}"));
			}
		}
		for tool in spec.tools() {
			if self.answers(spec, tool.probe_process()).await? {
				continue;
			}
			let installed = match tool.install_process() {
				Some(install) => {
					self.answers(spec, install).await?
						&& self.answers(spec, tool.probe_process()).await?
				}
				None => false,
			};
			if !installed {
				missing.push(format!("tool {}", tool.name));
			}
		}
		match missing.is_empty() {
			true => Ok(()),
			false => bevybail!(
				"environment {} lacks: {}",
				spec.name(),
				missing.join(", ")
			),
		}
	}

	/// Whether `process` exits zero inside `spec`, its stderr logged where it
	/// does not.
	async fn answers(
		&self,
		spec: &EnvironmentSpec,
		process: ChildProcess,
	) -> Result<bool> {
		let output =
			self.provider.start(spec, &process).await?.output().await?;
		if output.status != 0 {
			debug!(
				"{process} in {} exited {}: {}",
				spec.name(),
				output.status,
				String::from_utf8_lossy(&output.stderr).trim()
			);
		}
		(output.status == 0).xok()
	}
}

/// What an engine cannot carry. Named, never papered over: an environment
/// asking for one is refused before anything starts, naming each. Only
/// [`no_closed_variables`](Self::no_closed_variables) is told and never
/// refused, being so of every environment there.
#[derive(Debug, Clone, Default)]
pub struct EngineLimits {
	/// The network cannot be closed, so neither `Closed` nor `Gateway` holds.
	pub no_closed_network: bool,
	/// A share cannot be held read only.
	pub no_read_only_share: bool,
	/// A path cannot be masked.
	pub no_mask: bool,
	/// A device cannot be passed in.
	pub no_device: bool,
	/// Subordinate ids cannot be mapped ([`UserIds::Subordinate`]).
	pub no_subordinate_ids: bool,
	/// A process cannot be started on a pseudoterminal
	/// ([`EnvironmentEngine::start_pty`]).
	pub no_terminal: bool,
	/// The runtime's own variables cannot be kept from a process, which starts
	/// with each its environment does not set, whatever its
	/// [`inherit`](Environment::inherit) names.
	pub no_closed_variables: bool,
}

impl EngineLimits {
	/// Refuses `spec` where it asks for what this engine cannot carry,
	/// naming all of it at once.
	pub fn refuse(&self, spec: &EnvironmentSpec) -> Result {
		let environment = &spec.environment;
		let mut refused = Vec::<String>::new();
		match &environment.network {
			Network::Open => {}
			_ if !self.no_closed_network => {}
			Network::Closed => refused.push("a closed network".into()),
			Network::Gateway { socket } => {
				refused.push(format!("a network reaching {socket} alone"))
			}
		}
		if self.no_read_only_share {
			refused.extend(
				environment
					.shares
					.iter()
					.filter(|share| !share.writable)
					.map(|share| format!("the read only share {}", share.path)),
			);
		}
		if self.no_mask {
			refused.extend(
				environment
					.masks
					.iter()
					.map(|mask| format!("the mask {mask}")),
			);
		}
		if self.no_device {
			refused.extend(
				spec.devices().map(|device| format!("the device {device}")),
			);
		}
		if self.no_subordinate_ids && environment.ids == UserIds::Subordinate {
			refused.push("subordinate ids".into());
		}
		match refused.is_empty() {
			true => Ok(()),
			false => bevybail!(
				"environment {} asks what its engine cannot carry: {}",
				spec.name(),
				refused.join(", ")
			),
		}
	}
}

/// Kills what an engine started when dropped, unless
/// [`disarm`](Self::disarm)ed: held by a process's exit, so a process
/// whose handle drops leaves nothing running.
#[must_use = "dropping it kills at once"]
pub struct KillOnDrop(Option<KillAction>);

/// What a [`KillOnDrop`] does when it fires.
enum KillAction {
	/// Runs in this process, so it never runs if this process is killed.
	Inline(Box<dyn FnOnce() + Send>),
	/// The write end of a sentinel's pipe, which runs the kill once the pipe
	/// closes, however this process ends.
	#[cfg(not(target_arch = "wasm32"))]
	Sentinel(std::io::PipeWriter),
}

impl KillOnDrop {
	/// What the sentinel reads to let go without killing.
	#[cfg(not(target_arch = "wasm32"))]
	const DISARM: &[u8] = b"disarm\n";

	/// A guard running `kill` when dropped, in this process: right for what
	/// dies with it anyway, ie a sandbox, which hakoniwa ties to the thread
	/// that forked it.
	pub fn new(kill: impl 'static + Send + FnOnce()) -> Self {
		Self(Some(KillAction::Inline(Box::new(kill))))
	}

	/// A guard running `process` when dropped, or once this process ends
	/// however it ends, a signal included, for what outlives it otherwise,
	/// ie a systemd scope or a container. A sentinel started now waits on a
	/// pipe the guard holds, in a process group of its own so a terminal's
	/// Ctrl+C never reaches it, and runs `process` with its stdio closed once
	/// the pipe closes, unless [`disarm`](Self::disarm)ed.
	#[cfg(not(target_arch = "wasm32"))]
	pub fn command(process: ChildProcess) -> Result<Self> {
		let (reader, writer) = std::io::pipe()?;
		let mut sentinel = ChildProcess::new("sh")
			.with_args(
				[
					"-c".into(),
					"IFS= read -r word; [ \"$word\" = disarm ] || exec \"$@\""
						.into(),
					"beet-kill-sentinel".into(),
					process.command().clone(),
				]
				.into_iter()
				.chain(process.args().iter().cloned()),
			)
			.with_group(true)
			.into_command_async();
		sentinel
			.stdin(std::process::Stdio::from(reader))
			.stdout(std::process::Stdio::null())
			.stderr(std::process::Stdio::null());
		// a dropped async child is reaped in the background
		sentinel.spawn()?;
		Self(Some(KillAction::Sentinel(writer))).xok()
	}

	/// `first` then `second` as one process, for a guard whose kill takes
	/// two steps, ie a scope killed then a container's record removed.
	#[cfg(not(target_arch = "wasm32"))]
	pub fn then(first: ChildProcess, second: ChildProcess) -> ChildProcess {
		// each word single quoted, a quote inside closed, escaped and reopened
		let line = |process: &ChildProcess| {
			core::iter::once(process.command())
				.chain(process.args())
				.map(|word| format!("'{}'", word.replace('\'', r"'\''")))
				.collect::<Vec<_>>()
				.join(" ")
		};
		ChildProcess::new("sh").with_args([
			"-c".into(),
			SmolStr::from(format!("{}; exec {}", line(&first), line(&second))),
		])
	}

	/// Lets go without killing, ie once the process has exited.
	pub fn disarm(mut self) {
		match self.0.take() {
			#[cfg(not(target_arch = "wasm32"))]
			Some(KillAction::Sentinel(mut writer)) => {
				use std::io::Write;
				writer.write_all(Self::DISARM).ok();
			}
			_ => {}
		}
	}
}

impl Drop for KillOnDrop {
	fn drop(&mut self) {
		match self.0.take() {
			Some(KillAction::Inline(kill)) => kill(),
			// closing the pipe is the signal
			#[cfg(not(target_arch = "wasm32"))]
			Some(KillAction::Sentinel(writer)) => drop(writer),
			None => {}
		}
	}
}

/// A boxed stdin.
type ProcessWriter = Box<dyn AsyncWrite + Send + Unpin>;
/// A boxed stdout or stderr.
type ProcessReader = Box<dyn AsyncRead + Send + Unpin>;

/// A process running in an environment: its stdio as async streams and its
/// exit, the same whatever engine started it. Dropped before it exits, it
/// kills the process and all it started, the engine's [`KillOnDrop`] held
/// by its exit.
pub struct EnvironmentProcess {
	/// Writes to the process's stdin; dropping it closes stdin.
	pub stdin: Option<ProcessWriter>,
	/// Reads the process's stdout.
	pub stdout: Option<ProcessReader>,
	/// Reads the process's stderr.
	pub stderr: Option<ProcessReader>,
	/// Resolves to the exit code once the process has exited, 128 and the
	/// signal's number for a process killed by one. Holds the engine's
	/// [`KillOnDrop`], so dropping it unresolved kills the process.
	exit: SendBoxedFuture<Result<i32>>,
	/// The systemd scope it runs in, its [`EnvironmentUnit`]'s, where it has
	/// one.
	scope: Option<SmolStr>,
}

/// Why the stdout pump stopped early.
enum PumpStop {
	/// The response body was dropped, so the process is killed.
	CallerGone,
	/// Reading the process or feeding it failed.
	Failed(BevyError),
}

impl From<std::io::Error> for PumpStop {
	fn from(err: std::io::Error) -> Self { Self::Failed(err.into()) }
}

/// A finished process's exit code and collected output.
#[derive(Debug, Clone)]
pub struct EnvironmentOutput {
	/// The exit code, 128 and the signal's number for a process killed by
	/// one, as a shell reports it.
	pub status: i32,
	/// Everything it wrote to stdout.
	pub stdout: Vec<u8>,
	/// Everything it wrote to stderr.
	pub stderr: Vec<u8>,
}

impl EnvironmentProcess {
	/// A process from its streams and its exit, which owns the engine's
	/// [`KillOnDrop`].
	pub fn new(
		stdin: Option<ProcessWriter>,
		stdout: Option<ProcessReader>,
		stderr: Option<ProcessReader>,
		exit: impl 'static + Send + Future<Output = Result<i32>>,
	) -> Self {
		Self {
			stdin,
			stdout,
			stderr,
			exit: Box::pin(exit),
			scope: None,
		}
	}

	/// Names the systemd scope it runs in.
	pub fn with_scope(mut self, scope: impl Into<SmolStr>) -> Self {
		self.scope = Some(scope.into());
		self
	}

	/// The systemd scope it runs in, ie for its accounting, `None` where its
	/// engine makes none.
	pub fn scope(&self) -> Option<&str> { self.scope.as_deref() }

	/// Waits for the exit code, leaving the streams to their takers.
	pub async fn wait(self) -> Result<i32> { self.exit.await }

	/// Closes stdin, collects stdout and stderr, and waits for the exit.
	pub async fn output(mut self) -> Result<EnvironmentOutput> {
		self.stdin.take();
		let (stdout, stderr) = future::zip(
			Self::read_all(self.stdout.take()),
			Self::read_all(self.stderr.take()),
		)
		.await;
		EnvironmentOutput {
			status: self.exit.await?,
			stdout: stdout?,
			stderr: stderr?,
		}
		.xok()
	}

	/// Streams `input` into stdin, closing it once `input` ends, and stdout
	/// out as a response body, both live, its stderr copied to this
	/// process's own: a body ending in an error naming the exit code where
	/// the process fails, so a one-shot exits nonzero after printing all it
	/// was given. Dropping the body kills the process.
	pub fn into_body(mut self, input: Body) -> Body {
		use beet_core::exports::async_channel;
		use beet_core::exports::futures_lite::StreamExt;
		let (send, recv) = async_channel::unbounded::<Result<Bytes>>();
		// never sent on: its receiver wakes once the body holding it drops
		let (held, dropped) = async_channel::bounded::<()>(1);
		let stdin = self.stdin.take();
		let stdout = self.stdout.take();
		let stderr = self.stderr.take();
		async_ext::spawn(async move {
			let caller_gone = || {
				let dropped = dropped.clone();
				async move {
					dropped.recv().await.ok();
					PumpStop::CallerGone
				}
			};
			let feed_stdin = async {
				Self::feed(stdin, input).await.map_err(PumpStop::Failed)
			};
			let pump_stdout = async {
				let Some(mut stdout) = stdout else {
					return Ok(());
				};
				let mut buffer = vec![0u8; 64 * 1024];
				loop {
					let read = stdout.read(&mut buffer).await?;
					if read == 0 {
						return Ok(());
					}
					let chunk = Bytes::copy_from_slice(&buffer[..read]);
					if send.send(Ok(chunk)).await.is_err() {
						return Err(PumpStop::CallerGone);
					}
				}
			};
			let copy_stderr = async {
				if let Some(stderr) = stderr {
					io::copy(stderr, blocking::Unblock::new(std::io::stderr()))
						.await?;
				}
				Ok::<_, PumpStop>(())
			};
			// the run is through once stdout and stderr end, whatever input is
			// still to come; a failed feed or a dropped body stops it early
			let outputs = future::try_zip(pump_stdout, copy_stderr);
			let feed = async {
				feed_stdin.await?;
				future::pending::<Result<((), ()), PumpStop>>().await
			};
			let gone = async { Err::<((), ()), _>(caller_gone().await) };
			let pumped = future::or(future::or(outputs, feed), gone).await;
			// returning early drops the exit unresolved, which kills the
			// process and all it started
			let exit = match pumped {
				Err(PumpStop::CallerGone) => return,
				Err(PumpStop::Failed(err)) => Err(err),
				Ok(_) => {
					let exited = async { Ok::<_, PumpStop>(self.exit.await) };
					let gone = async { Err(caller_gone().await) };
					match future::or(exited, gone).await {
						Err(_) => return,
						Ok(Ok(0)) => Ok(()),
						Ok(Ok(code)) => {
							Err(bevyhow!("the process exited {code}"))
						}
						Ok(Err(err)) => Err(err),
					}
				}
			};
			if let Err(err) = exit {
				send.send(Err(err)).await.ok();
			}
		})
		.detach();
		Body::stream(recv.map(move |chunk| {
			let _held = &held;
			chunk
		}))
	}

	/// Writes `input` to `stdin` as it arrives, then closes it. A process
	/// that stops reading early, ie `head -1`, is not a failure.
	async fn feed(stdin: Option<ProcessWriter>, mut input: Body) -> Result {
		use beet_core::exports::futures_lite::AsyncWriteExt;
		let Some(mut stdin) = stdin else {
			return Ok(());
		};
		let written = async {
			while let Some(chunk) = input.next().await? {
				stdin.write_all(&chunk).await?;
				stdin.flush().await?;
			}
			stdin.close().await?;
			Ok::<_, BevyError>(())
		}
		.await;
		match written {
			Err(err)
				if err.downcast_ref::<std::io::Error>().is_some_and(
					|err| err.kind() == std::io::ErrorKind::BrokenPipe,
				) =>
			{
				Ok(())
			}
			other => other,
		}
	}

	/// Everything `stream` yields, empty where there is none.
	async fn read_all(stream: Option<ProcessReader>) -> Result<Vec<u8>> {
		let mut bytes = Vec::new();
		if let Some(mut stream) = stream {
			stream.read_to_end(&mut bytes).await?;
		}
		bytes.xok()
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// An engine refuses all it cannot carry at once, each by name.
	#[beet_core::test]
	fn refuses_all_it_cannot_carry() {
		let spec = EnvironmentSpec {
			environment: Environment::new(
				"wide",
				AbsPath::new_unchecked("/tmp"),
			)
			.with_share(AbsPath::new_unchecked("/srv"), false)
			.with_mask(AbsPath::new_unchecked("/etc/ssh"))
			.with_ids(UserIds::Subordinate),
			fragments: vec![Fragment::devices("board", [
				AbsPath::new_unchecked("/dev/ttyACM0"),
			])],
			hosts: None,
		};
		DirectEngine
			.limits()
			.refuse(&spec)
			.unwrap_err()
			.to_string()
			.xpect_contains(
				"environment wide asks what its engine cannot carry: a closed \
			 network, the read only share /srv, the mask /etc/ssh",
			);
		PodmanEngine
			.limits()
			.refuse(&spec)
			.unwrap_err()
			.to_string()
			.xpect_contains(
				"environment wide asks what its engine cannot carry: \
				 subordinate ids\n",
			);
		EngineLimits {
			no_device: true,
			..default()
		}
		.refuse(&spec)
		.unwrap_err()
		.to_string()
		.xpect_contains("the device /dev/ttyACM0");
	}
}
