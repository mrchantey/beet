use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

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
			no_closed_variables: true,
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
		let placed = Self::place(spec, process);
		Box::pin(async move {
			let (process, kill, scope) = placed?;
			Self::spawn(process, kill, true, scope)
		})
	}

	fn start_pty(
		&self,
		spec: &EnvironmentSpec,
		process: &ChildProcess,
		size: PtySize,
	) -> SendBoxedFuture<Result<PtyProcess>> {
		let placed = Self::place(spec, process);
		Box::pin(async move {
			let (process, kill, scope) = placed?;
			let mut process = PtyProcess::spawn(process, size)?;
			process.exit =
				Box::pin(Self::answer(process.exit, kill, true, scope));
			process.xok()
		})
	}
}

/// The unit a process runs in and its scope's name.
type UnitScope = (EnvironmentUnit, SmolStr);

impl DirectEngine {
	/// `process` as it is started in `spec`, with what kills all it started
	/// and the scope it runs in. A scope execs in place, so it starts with
	/// the variables and the directory the process does.
	fn place(
		spec: &EnvironmentSpec,
		process: &ChildProcess,
	) -> Result<(ChildProcess, KillOnDrop, Option<UnitScope>)> {
		cfg_if! {
			if #[cfg(target_os = "linux")] {
				let unit = EnvironmentUnit::new(spec);
				let scope = unit.scope(EnvironmentUnit::next_id());
				let started = unit.wrap(&scope, process)?;
				let kill = KillOnDrop::command(EnvironmentUnit::kill(&scope))?;
				let scope = Some((unit, scope));
			} else {
				let started = ChildProcess::new(process.command().clone())
					.with_args(process.args().iter().cloned());
				let kill = KillOnDrop::new(|| {});
				let scope = None;
			}
		}
		let started = process
			.env_removals()
			.iter()
			.cloned()
			.fold(started, ChildProcess::without_env)
			.with_envs(spec.process_envs(process))
			.with_cwd(spec.process_cwd(process));
		(started, kill, scope).xok()
	}

	/// The answer of a process whose `exit` resolves to its code, holding its
	/// `kill` until then: that code, or its unit's
	/// [`answer`](EnvironmentUnit::answer) where it runs in a scope. With
	/// `sweep`, `kill` also runs then, taking what it left running.
	async fn answer(
		exit: impl Future<Output = Result<i32>>,
		kill: KillOnDrop,
		sweep: bool,
		scope: Option<UnitScope>,
	) -> Result<i32> {
		let code = exit.await?;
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
	}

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
		scope: Option<UnitScope>,
	) -> Result<EnvironmentProcess> {
		let scope_name = scope.as_ref().map(|(_, scope)| scope.clone());
		let mut handle = process.spawn_piped()?;
		let stdin = handle.take_stdin().map(|pipe| Box::new(pipe) as _);
		let stdout = handle.take_stdout().map(|pipe| Box::new(pipe) as _);
		let stderr = handle.take_stderr().map(|pipe| Box::new(pipe) as _);
		let exit =
			async move { handle.status().await.map(process_ext::exit_code) };
		EnvironmentProcess::new(
			stdin,
			stdout,
			stderr,
			Self::answer(exit, kill, sweep, scope),
		)
		.xmap(|process| match scope_name {
			Some(scope) => process.with_scope(scope),
			None => process,
		})
		.xok()
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// A variable a process does without is absent from it in its scope too,
	/// which starts with this process's own.
	#[beet_core::test]
	fn keeps_what_a_process_does_without() {
		let spec = EnvironmentSpec {
			environment: Environment::new(
				"apart",
				AbsPath::new_unchecked("/tmp"),
			)
			.with_env("SHARED", "yes"),
			fragments: default(),
			hosts: None,
		};
		let process = ChildProcess::new("env").without_env("BEET_TEST_OWN");
		let (placed, kill, _) = DirectEngine::place(&spec, &process).unwrap();
		kill.disarm();
		placed
			.env_removals()
			.iter()
			.any(|key| key == "BEET_TEST_OWN")
			.xpect_true();
	}
}
