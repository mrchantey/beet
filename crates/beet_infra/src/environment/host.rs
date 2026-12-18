use crate::prelude::*;
use beet_core::prelude::*;

/// `host`: no isolation, the machine as arch-config provisions it. Outside the
/// gateway (design item 60), so it carries every share and device, and can
/// never close the network.
#[derive(Debug, Clone, Default, Component, Reflect)]
#[reflect(Component, Default)]
#[component(on_insert = EnvironmentEngine::on_insert::<Self>)]
pub struct HostEngine;

impl EnvironmentEngineProvider for HostEngine {
	fn id(&self) -> &'static str { "host" }

	fn limits(&self) -> EngineLimits {
		EngineLimits {
			// a host process holds the machine's network whatever it declares
			no_closed_network: true,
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
		let process = Self::scoped(spec, process)
			.with_envs(spec.process_envs(process))
			.with_cwd(spec.process_cwd(process));
		Box::pin(async move { Self::spawn(process) })
	}
}

impl HostEngine {
	/// Spawns `process` as it is, its stdio piped: how every engine driven as
	/// a binary starts that binary.
	pub fn spawn(process: ChildProcess) -> Result<EnvironmentProcess> {
		let mut handle = process.spawn_piped()?;
		let stdin = handle.take_stdin().map(|pipe| Box::new(pipe) as _);
		let stdout = handle.take_stdout().map(|pipe| Box::new(pipe) as _);
		let stderr = handle.take_stderr().map(|pipe| Box::new(pipe) as _);
		EnvironmentProcess::new(stdin, stdout, stderr, async move {
			let status = handle.status().await?;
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

	/// `process`, inside a transient systemd scope holding the environment's
	/// memory ceiling where it declares one, so the scope's processes are
	/// killed together rather than the machine's.
	fn scoped(spec: &EnvironmentSpec, process: &ChildProcess) -> ChildProcess {
		let Some(memory_mib) = spec.environment.memory_mib else {
			return ChildProcess::new(process.command().clone())
				.with_args(process.args().iter().cloned());
		};
		ChildProcess::new("systemd-run").with_args(
			[
				"--user".into(),
				"--scope".into(),
				"--quiet".into(),
				format!("--property=MemoryMax={memory_mib}M").into(),
				"--property=MemorySwapMax=0".into(),
				"--".into(),
				process.command().clone(),
			]
			.into_iter()
			.chain(process.args().iter().cloned()),
		)
	}
}
