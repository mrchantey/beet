use crate::prelude::*;
use beet_core::exports::futures_lite::AsyncRead;
use beet_core::exports::futures_lite::AsyncReadExt;
use beet_core::exports::futures_lite::AsyncWrite;
use beet_core::exports::futures_lite::future;
use beet_core::exports::futures_lite::io;
use beet_core::prelude::bevy_ecs::error::ErrorContext;
use beet_core::prelude::*;
use beet_net::exports::bytes::Bytes;
use beet_net::prelude::*;
use std::sync::Arc;

/// The engine an [`Environment`] runs on: the erased handle every engine
/// component ([`HostEngine`], [`HakoniwaEngine`], [`PodmanEngine`]) lands on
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
}

/// What an engine implements, the linked and the driven alike (design item
/// 58). Its futures own what they read, so a provider clones the
/// [`EnvironmentSpec`] parts it needs.
pub trait EnvironmentEngineProvider: 'static + Send + Sync {
	/// Names the engine, ie `host`, `sandbox`, `container`.
	fn id(&self) -> &'static str;

	/// What this engine cannot carry, refused at provision.
	fn limits(&self) -> EngineLimits;

	/// Builds what a built engine runs: an image, nothing for `host` and
	/// `sandbox`.
	fn build(&self, spec: &EnvironmentSpec) -> SendBoxedFuture<Result>;

	/// Starts `process` inside `spec`, its stdio piped.
	fn start(
		&self,
		spec: &EnvironmentSpec,
		process: &ChildProcess,
	) -> SendBoxedFuture<Result<EnvironmentProcess>>;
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
	pub fn new(provider: impl EnvironmentEngineProvider) -> Self {
		Self {
			provider: Arc::new(provider),
		}
	}

	/// Component hook landing the handle over an engine component on its
	/// entity: `#[component(on_insert = EnvironmentEngine::on_insert::<Self>)]`.
	pub fn on_insert<T: Component + Clone + EnvironmentEngineProvider>(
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

	/// Builds `spec` where it is built, then proves every tool and device it
	/// declares by probing from inside, refusing with all that is missing.
	pub async fn provision(&self, spec: &EnvironmentSpec) -> Result {
		self.limits().refuse(spec)?;
		self.build(spec).await?;
		let mut missing = Vec::new();
		for device in spec.devices() {
			if !fs_ext::exists(device)? {
				missing.push(format!("device {device}"));
			}
		}
		for tool in spec.tools() {
			let output = self
				.provider
				.start(spec, &tool.probe_process())
				.await?
				.output()
				.await?;
			if output.status != 0 {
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
}

/// What an engine cannot carry. Named, never papered over: an environment
/// asking for one is refused before anything starts.
#[derive(Debug, Clone, Default)]
pub struct EngineLimits {
	/// The network cannot be closed, so neither `Closed` nor `Gateway` holds.
	pub no_closed_network: bool,
}

impl EngineLimits {
	/// Refuses `spec` where it asks for what this engine cannot carry.
	pub fn refuse(&self, spec: &EnvironmentSpec) -> Result {
		match (&spec.environment.network, self) {
			(Network::Open, _) => Ok(()),
			(
				_,
				Self {
					no_closed_network: true,
				},
			) => bevybail!(
				"environment {} closes the network, which its engine cannot",
				spec.name()
			),
			_ => Ok(()),
		}
	}
}

/// A boxed stdin.
type ProcessWriter = Box<dyn AsyncWrite + Send + Unpin>;
/// A boxed stdout or stderr.
type ProcessReader = Box<dyn AsyncRead + Send + Unpin>;

/// A process running in an environment: its stdio as async streams and its
/// exit, the same whatever engine started it.
pub struct EnvironmentProcess {
	/// Writes to the process's stdin; dropping it closes stdin.
	pub stdin: Option<ProcessWriter>,
	/// Reads the process's stdout.
	pub stdout: Option<ProcessReader>,
	/// Reads the process's stderr.
	pub stderr: Option<ProcessReader>,
	/// Resolves to the exit code once the process has exited, 128 and the
	/// signal's number for a process killed by one.
	exit: SendBoxedFuture<Result<i32>>,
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
	/// A process from its streams and its exit.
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
		}
	}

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

	/// Closes stdin and streams stdout as a response body, live, its stderr
	/// copied to this process's own: a body ending in an error naming the
	/// exit code where the process fails, so a one-shot exits nonzero after
	/// printing all it was given.
	pub fn into_body(mut self) -> Body {
		self.stdin.take();
		let (send, recv) =
			beet_core::exports::async_channel::unbounded::<Result<Bytes>>();
		let stdout = self.stdout.take();
		let stderr = self.stderr.take();
		async_ext::spawn(async move {
			let pump = async {
				if let Some(mut stdout) = stdout {
					let mut buffer = vec![0u8; 64 * 1024];
					loop {
						let read = stdout.read(&mut buffer).await?;
						if read == 0 {
							break;
						}
						let chunk = Bytes::copy_from_slice(&buffer[..read]);
						if send.send(Ok(chunk)).await.is_err() {
							break;
						}
					}
				}
				Ok::<_, BevyError>(())
			};
			let copy_stderr = async {
				if let Some(stderr) = stderr {
					io::copy(stderr, blocking::Unblock::new(std::io::stderr()))
						.await?;
				}
				Ok::<_, BevyError>(())
			};
			let (pumped, copied) = future::zip(pump, copy_stderr).await;
			let exit = match (pumped, copied, self.exit.await) {
				(Err(err), _, _) | (_, Err(err), _) | (_, _, Err(err)) => {
					Err(err)
				}
				(_, _, Ok(0)) => Ok(()),
				(_, _, Ok(code)) => Err(bevyhow!("the process exited {code}")),
			};
			if let Err(err) = exit {
				send.send(Err(err)).await.ok();
			}
		})
		.detach();
		Body::stream(recv)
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
