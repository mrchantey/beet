use crate::prelude::*;
use beet_core::prelude::*;

/// `direct`: no isolation, its processes started directly on the machine as
/// arch-config provisions it. Outside the gateway (design item 60), so it
/// carries every device and the operator's own subordinate ids, and can never
/// close the network, hold a share read only or mask a path.
///
/// On Linux each process runs in a transient systemd user scope of its own,
/// its [`EnvironmentUnit`], which holds the environment's memory ceiling
/// beneath its runner's slice and is killed whole when the process exits or
/// its handle drops, so nothing it started outlives it.
#[derive(Debug, Clone, Default, Component, Reflect)]
#[reflect(Component, Default)]
#[component(on_insert = EnvironmentEngine::on_insert::<Self>)]
pub struct DirectEngine;

impl EnvironmentEngineProvider for DirectEngine {
	fn id(&self) -> &'static str { "direct" }

	fn limits(&self) -> EngineLimits {
		// a direct process holds the machine's network and every path the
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
		// a scope execs in place, so it starts with the variables and the
		// directory the process does
		let place = |started: ChildProcess| {
			started
				.with_envs(spec.process_envs(process))
				.with_cwd(spec.process_cwd(process))
		};
		cfg_if! {
			if #[cfg(target_os = "linux")] {
				let unit = EnvironmentUnit::new(spec);
				let scope = unit.scope(EnvironmentUnit::next_id());
				let process = place(unit.wrap(&scope, process));
				let kill = KillOnDrop::command(EnvironmentUnit::kill(&scope));
				Box::pin(async move {
					Self::spawn(process, kill?, true, Some((unit, scope)))
				})
			} else {
				let process = place(
					ChildProcess::new(process.command().clone())
						.with_args(process.args().iter().cloned()),
				);
				Box::pin(async move {
					Self::spawn(process, KillOnDrop::new(|| {}), true, None)
				})
			}
		}
	}
}

impl DirectEngine {
	/// Spawns `process` as it is, its stdio piped, `kill` held by its exit
	/// beside the process itself: how every engine driven as a binary starts
	/// that binary. With `sweep`, `kill` also runs once the process exits,
	/// taking what it left running. Started in a unit's scope, the exit is
	/// that unit's [`answer`](EnvironmentUnit::answer), a kill at its ceiling
	/// failing as one.
	pub fn spawn(
		process: ChildProcess,
		kill: KillOnDrop,
		sweep: bool,
		scope: Option<(EnvironmentUnit, SmolStr)>,
	) -> Result<EnvironmentProcess> {
		let scope_name = scope.as_ref().map(|(_, scope)| scope.clone());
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
			let code = status.code().or_else(signal).unwrap_or(-1);
			// read before the sweep, which would leave the scope killed
			let answer = match scope {
				Some((unit, scope)) => unit.answer(&scope, code).await,
				None => code.xok(),
			};
			match sweep {
				true => drop(kill),
				false => kill.disarm(),
			}
			answer
		})
		.xmap(|process| match scope_name {
			Some(scope) => process.with_scope(scope),
			None => process,
		})
		.xok()
	}
}
