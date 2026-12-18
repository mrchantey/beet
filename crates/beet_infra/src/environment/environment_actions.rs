use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// Builds the environment this route sits in where it is built, then proves
/// every tool and device it declares from inside, refusing with all that is
/// missing.
///
/// ```sh
/// beet --entry=examples/infra/environments.bsx sandbox provision
/// ```
#[action(route = "provision")]
#[derive(Default, Component, Reflect)]
#[reflect(Component, Default)]
pub async fn ProvisionEnvironment(
	cx: ActionContext<Request>,
) -> Result<Response> {
	let (spec, engine) = EnvironmentRun::resolve(&cx.caller).await?;
	let started = Instant::now();
	engine.provision(&spec).await?;
	Response::ok()
		.with_body(format!(
			"provisioned {} on {} in {:.1?}\n",
			spec.name(),
			engine.id(),
			started.elapsed()
		))
		.xok()
}

/// Runs a command in the environment this route sits in, its stdout the
/// answer, streamed as it runs, and its stderr this process's own. A command
/// exiting nonzero fails the route once its output is through.
///
/// ```sh
/// beet --entry=examples/infra/environments.bsx container run --cwd=. -- cargo test -p beet_infra
/// ```
#[action(route = "run")]
#[derive(Default, Component, Reflect)]
#[reflect(Component, Default)]
pub async fn RunInEnvironment(
	/// The directory the command starts in, a host path at the same path
	/// inside, by default the environment's home.
	#[param]
	cwd: Option<AbsPath>,
	/// The command and its arguments, everything after `--`.
	#[param]
	nested_args: Vec<String>,
	cx: ActionContext<Request>,
) -> Result<Response> {
	let Some((command, args)) = nested_args.split_first() else {
		bevybail!("a command is required after `--`, ie `run -- cargo test`");
	};
	let (spec, engine) = EnvironmentRun::resolve(&cx.caller).await?;
	let mut process = ChildProcess::new(command.as_str())
		.with_args(args.iter().map(String::as_str));
	if let Some(cwd) = cwd {
		process = process.with_cwd(cwd);
	}
	engine
		.start(&spec, &process)
		.await?
		.into_body()
		.xmap(|body| Response::ok().with_body(body))
		.xok()
}

/// The environment actions' shared resolution.
struct EnvironmentRun;

impl EnvironmentRun {
	/// The environment `caller` sits in and its engine.
	async fn resolve(
		caller: &AsyncEntity,
	) -> Result<(EnvironmentSpec, EnvironmentEngine)> {
		caller
			.with_state::<EnvironmentQuery, _>(|entity, query| {
				query.resolve(entity)
			})
			.await?
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_action::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	/// Calls `action` beneath an environment on `engine` including
	/// `fragment`.
	async fn call_on(
		engine: impl Bundle,
		environment: Environment,
		fragment: Fragment,
		action: impl Bundle,
		request: Request,
	) -> Result<Response> {
		let mut world = InfraPlugin::world();
		let environment =
			world.spawn((environment, engine, children![fragment])).id();
		world
			.spawn((action, ChildOf(environment)))
			.run_async_then(move |entity| async move {
				entity.call::<Request, Response>(request).await
			})
			.await
	}

	/// Calls `action` beneath a host environment including `fragment`.
	async fn call(
		fragment: Fragment,
		action: impl Bundle,
		request: Request,
	) -> Result<Response> {
		call_on(HostEngine, environment(), fragment, action, request).await
	}

	/// An environment in the temp dir, reaching the network, its processes
	/// finding the host's own tools.
	fn environment() -> Environment {
		Environment::new("test", AbsPath::new(std::env::temp_dir()).unwrap())
			.with_network(Network::Open)
			.with_env("PATH", "/usr/bin:/bin")
	}

	/// The answer to a command holding far more than a 64MiB ceiling.
	async fn over_the_ceiling(engine: impl Bundle) -> Result<String> {
		call_on(
			engine,
			environment().with_memory_mib(64),
			default(),
			RunInEnvironment,
			// `tail` holds a newline free input whole
			Request::from_cli_str(
				"-- sh -c 'head -c 512M /dev/zero | tail >/dev/null'",
			),
		)
		.await?
		.text()
		.await
	}

	/// Stdout is the answer, and a failing command fails the route after it.
	#[beet_core::test]
	async fn runs_a_command() {
		call(
			default(),
			RunInEnvironment,
			Request::from_cli_str("-- sh -c 'echo hi'"),
		)
		.await
		.unwrap()
		.unwrap_str()
		.await
		.xpect_eq("hi\n");
		call(
			default(),
			RunInEnvironment,
			Request::from_cli_str("-- sh -c 'echo partial; exit 3'"),
		)
		.await
		.unwrap()
		.text()
		.await
		.unwrap_err()
		.to_string()
		.xpect_contains("exited 3");
	}

	/// Provision names every tool that does not answer, at once.
	#[beet_core::test]
	async fn provision_refuses_a_missing_tool() {
		call(
			Fragment {
				name: "absent".into(),
				tools: vec![
					Tool::new("present", ["true"]),
					Tool::new("first", ["false"]),
					Tool::new("second", ["sh", "-c", "exit 2"]),
				],
				..default()
			},
			ProvisionEnvironment,
			Request::get("/"),
		)
		.await
		.unwrap_err()
		.to_string()
		.xpect_contains("lacks: tool first, tool second");
	}

	/// A command over its environment's ceiling is killed, never the machine's.
	#[beet_core::test]
	async fn kills_at_the_memory_ceiling() {
		over_the_ceiling(HostEngine)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("exited 137");
		#[cfg(all(feature = "env_sandbox", target_os = "linux"))]
		over_the_ceiling(HakoniwaEngine)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("exited 137");
	}
}
