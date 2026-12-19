use crate::prelude::*;
use beet_core::prelude::*;

/// `host`: no isolation, the machine as arch-config provisions it. Outside the
/// gateway (design item 60), so it carries every device and the operator's
/// own subordinate ids, and can never close the network, hold a share read
/// only or mask a path.
///
/// On Linux each process runs in a transient systemd user scope of its own,
/// which holds the environment's memory ceiling and is killed whole when the
/// process exits or its handle drops, so nothing it started outlives it.
#[derive(Debug, Clone, Default, Component, Reflect)]
#[reflect(Component, Default)]
#[component(on_insert = EnvironmentEngine::on_insert::<Self>)]
pub struct HostEngine;

impl EnvironmentEngineProvider for HostEngine {
	fn id(&self) -> &'static str { "host" }

	fn limits(&self) -> EngineLimits {
		// a host process holds the machine's network and every path the
		// operator can write, whatever it declares
		EngineLimits {
			no_closed_network: true,
			no_read_only_share: true,
			no_mask: true,
			..default()
		}
	}

	fn build(&self, _spec: &EnvironmentSpec) -> SendBoxedFuture<Result> {
		Box::pin(async { Ok(()) })
	}

	fn start(
		&self,
		spec: &EnvironmentSpec,
		process: &ChildProcess,
	) -> SendBoxedFuture<Result<EnvironmentProcess>> {
		let scoped = Self::scoped(spec, process).map(|(scoped, kill)| {
			let scoped = scoped
				.with_envs(spec.process_envs(process))
				.with_cwd(spec.process_cwd(process));
			(scoped, kill)
		});
		Box::pin(async move {
			let (process, kill) = scoped?;
			Self::spawn(process, kill, true)
		})
	}
}

impl HostEngine {
	/// Spawns `process` as it is, its stdio piped, `kill` held by its exit
	/// beside the process itself: how every engine driven as a binary starts
	/// that binary. With `sweep`, `kill` also runs once the process exits,
	/// taking what it left running.
	pub fn spawn(
		process: ChildProcess,
		kill: KillOnDrop,
		sweep: bool,
	) -> Result<EnvironmentProcess> {
		let mut handle = process.spawn_piped()?;
		let stdin = handle.take_stdin().map(|pipe| Box::new(pipe) as _);
		let stdout = handle.take_stdout().map(|pipe| Box::new(pipe) as _);
		let stderr = handle.take_stderr().map(|pipe| Box::new(pipe) as _);
		EnvironmentProcess::new(stdin, stdout, stderr, async move {
			let status = handle.status().await?;
			match sweep {
				true => drop(kill),
				false => kill.disarm(),
			}
			// a process killed by a signal answers 128 and its number, as a
			// shell's `$?` does
			let signal = || {
				cfg_if! {
					if #[cfg(unix)] {
						use std::os::unix::process::ExitStatusExt;
						status.signal().map(|signal| 128 + signal)
					} else {
						None
					}
				}
			};
			status.code().or_else(signal).unwrap_or(-1).xok()
		})
		.xok()
	}

	/// `process` inside a transient systemd scope of its own on Linux,
	/// holding the environment's memory ceiling where it declares one, and
	/// the guard killing the scope whole, even once this process is killed. Elsewhere `process` as it is, its
	/// handle killing it alone.
	fn scoped(
		spec: &EnvironmentSpec,
		process: &ChildProcess,
	) -> Result<(ChildProcess, KillOnDrop)> {
		cfg_if! {
			if #[cfg(target_os = "linux")] {
				let unit = Self::unit_name(spec);
				let ceiling = spec.environment.memory_mib.map(|memory_mib| {
					[
						format!("--property=MemoryMax={memory_mib}M").into(),
						"--property=MemorySwapMax=0".into(),
					]
				});
				let scoped = ChildProcess::new("systemd-run").with_args(
					[
						"--user".into(),
						"--scope".into(),
						"--quiet".into(),
						// unloaded once done, even killed at its ceiling
						"--collect".into(),
						SmolStr::from(format!("--unit={unit}")),
					]
					.into_iter()
					.chain(ceiling.into_iter().flatten())
					.chain(["--".into(), process.command().clone()])
					.chain(process.args().iter().cloned()),
				);
				let kill = KillOnDrop::command(
					ChildProcess::new("systemctl").with_args([
						"--user",
						"kill",
						"--signal=SIGKILL",
						"--kill-whom=all",
						&unit,
					]),
				)?;
				(scoped, kill).xok()
			} else {
				let unscoped = ChildProcess::new(process.command().clone())
					.with_args(process.args().iter().cloned());
				(unscoped, KillOnDrop::new(|| {})).xok()
			}
		}
	}

	/// A scope unit's name, unique to this process and run: the
	/// environment's name with what a unit name refuses replaced.
	#[cfg(target_os = "linux")]
	fn unit_name(spec: &EnvironmentSpec) -> String {
		use std::sync::atomic::AtomicU64;
		use std::sync::atomic::Ordering;
		static RUN: AtomicU64 = AtomicU64::new(0);
		let name = spec
			.name()
			.chars()
			.map(|ch| match ch.is_ascii_alphanumeric() || ch == '_' {
				true => ch,
				false => '_',
			})
			.collect::<String>();
		format!(
			"beet-env-{name}-{}-{}.scope",
			std::process::id(),
			RUN.fetch_add(1, Ordering::Relaxed)
		)
	}
}
