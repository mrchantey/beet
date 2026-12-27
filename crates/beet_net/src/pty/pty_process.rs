use super::DescribedComponent;
use super::PtyAnswer;
use beet_core::prelude::*;
use futures_lite::AsyncRead;
use futures_lite::AsyncWrite;
use std::sync::Arc;

/// A program running on a pseudoterminal, however it was started: what it
/// prints, what is typed to it, its size and its end, the same for a program
/// of this machine, one in an environment and a test's with no program at
/// all. Dropped before it exits, it ends the program and every job the
/// program started, by whatever its [`exit`](Self::new) holds.
pub struct PtyProcess {
	/// The process id of the program, or of the sandbox around it, `None`
	/// where it is no process of this machine.
	pub pid: Option<u32>,
	/// What the program prints, ended once it has exited and all it printed
	/// is read, which may be only while [`exit`](Self::exit) is polled too.
	pub output: Box<dyn AsyncRead + Send + Unpin>,
	/// What is typed to the program.
	pub input: Box<dyn AsyncWrite + Send + Unpin>,
	/// The terminal's size, and its end.
	pub control: Arc<dyn PtyControl>,
	/// Resolves to the program's exit code, 128 and the signal's number where
	/// one killed it, once every job it started has gone too.
	pub exit: SendBoxedFuture<Result<i32>>,
}

/// What a [`PtyProcess`] is told beside what is typed to it.
pub trait PtyControl: 'static + Send + Sync {
	/// Give the terminal `size`, telling the program, and `answer` once it has
	/// it.
	fn resize(&self, size: PtySize, answer: PtyAnswer) -> Result;

	/// End the program and every job it started, hung up and then killed,
	/// resolving once none is left.
	fn end(&self) -> SendBoxedFuture<Result>;
}

impl PtyProcess {
	/// Starts `process` on this machine, on a pseudoterminal of `size`.
	///
	/// ## Errors
	/// Errors where the program does not start, and on a target with no
	/// pseudoterminals, every one but unix.
	pub fn spawn(process: ChildProcess, size: PtySize) -> Result<Self> {
		cfg_if! {
			if #[cfg(all(feature = "fs", unix))] {
				Self::from(process.spawn_pty(size)?).xok()
			} else {
				let _ = size;
				bevybail!(
					"cannot run `{}` on a pseudoterminal of {}, which has none",
					process.command(),
					match cfg!(target_arch = "wasm32") {
						true => "wasm",
						false => std::env::consts::OS,
					}
				)
			}
		}
	}
}

cfg_if! {
	if #[cfg(all(feature = "fs", unix))] {
		impl PtyControl for Pseudoterminal {
			fn resize(&self, size: PtySize, answer: PtyAnswer) -> Result {
				Pseudoterminal::resize(self, size)?;
				answer.tell(Ok(()));
				OK
			}

			fn end(&self) -> SendBoxedFuture<Result> {
				let terminal = self.clone();
				Box::pin(async move { terminal.end().await })
			}
		}

		impl From<PtyHandle> for PtyProcess {
			fn from(mut handle: PtyHandle) -> Self {
				Self {
					pid: Some(handle.pid()),
					output: Box::new(handle.reader()),
					input: Box::new(handle.writer()),
					control: Arc::new(handle.terminal().clone()),
					exit: Box::pin(async move {
						handle.status().await?.xmap(process_ext::exit_code).xok()
					}),
				}
			}
		}
	}
}

/// What starts the program of each [`PtySession`](super::PtySession) opened
/// beneath its entity, resolved by ancestry: an environment puts one on
/// itself, so what is opened in it runs in it. With none above, a program
/// runs on this machine as it is ([`PtyProcess::spawn`]).
#[derive(Clone, Component)]
pub struct PtyLauncher {
	launch: Arc<LaunchFn>,
	describe: Arc<DescribeFn>,
}

/// Describes where a launcher starts programs for the entity asking.
type DescribeFn = dyn 'static
	+ Send
	+ Sync
	+ Fn(AsyncEntity) -> SendBoxedFuture<Result<Option<DescribedComponent>>>;

/// Starts a process on a terminal for the entity asking.
type LaunchFn = dyn 'static
	+ Send
	+ Sync
	+ Fn(
		AsyncEntity,
		ChildProcess,
		PtySize,
	) -> SendBoxedFuture<Result<PtyProcess>>;

impl Default for PtyLauncher {
	/// Starts each on this machine.
	fn default() -> Self {
		Self::new(
			|_, process, size| async move { PtyProcess::spawn(process, size) },
		)
		.described_by(|_| async { None.xok() })
	}
}

impl PtyLauncher {
	/// Starts each by `launch`, handed the entity asking.
	pub fn new<Fut>(
		launch: impl 'static
		+ Send
		+ Sync
		+ Fn(AsyncEntity, ChildProcess, PtySize) -> Fut,
	) -> Self
	where
		Fut: 'static + Send + Future<Output = Result<PtyProcess>>,
	{
		Self {
			launch: Arc::new(move |entity, process, size| {
				Box::pin(launch(entity, process, size))
			}),
			describe: Arc::new(|_| {
				Box::pin(async {
					bevybail!(
						"what runs a program here is this process's alone, so no \
						 other can start one the same way"
					)
				})
			}),
		}
	}

	/// Tells by `describe` where it starts programs, `None` for the machine as
	/// it is, for another process to start one there ([`PtyLaunch`]). One that
	/// does not refuses to be asked.
	pub fn described_by<Fut>(
		mut self,
		describe: impl 'static + Send + Sync + Fn(AsyncEntity) -> Fut,
	) -> Self
	where
		Fut: 'static
			+ Send
			+ Future<Output = Result<Option<DescribedComponent>>>,
	{
		self.describe = Arc::new(move |entity| Box::pin(describe(entity)));
		self
	}

	/// Where the launcher nearest above `entity` starts programs.
	pub(super) async fn describe(
		entity: &AsyncEntity,
	) -> Result<Option<DescribedComponent>> {
		let launcher = Self::above(entity).await?;
		(launcher.describe)(entity.clone()).await
	}

	/// The launcher nearest above `entity`.
	async fn above(entity: &AsyncEntity) -> Result<Self> {
		entity
			.with_state::<AncestorQuery<&PtyLauncher>, _>(|entity, query| {
				query.get(entity).ok().cloned()
			})
			.await?
			.unwrap_or_default()
			.xok()
	}

	/// Starts `process` for `entity`, by the launcher nearest above it.
	pub async fn launch(
		entity: &AsyncEntity,
		process: ChildProcess,
		size: PtySize,
	) -> Result<PtyProcess> {
		let launcher = Self::above(entity).await?;
		(launcher.launch)(entity.clone(), process, size).await
	}
}
