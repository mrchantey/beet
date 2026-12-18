use crate::prelude::*;
use beet_core::prelude::*;

/// `container`: rootless podman, driven as a binary (design item 50). Its own
/// tools from an image built off the environment's fragments, the host's
/// kernel, and the host's own user inside (`--userns=keep-id`), so what it
/// writes to a share is the operator's.
#[derive(Debug, Clone, Default, Component, Reflect)]
#[reflect(Component, Default)]
#[component(on_insert = EnvironmentEngine::on_insert::<Self>)]
pub struct PodmanEngine;

impl PodmanEngine {
	/// The `podman run` arguments that start `process` in `spec`.
	pub fn run_args(
		spec: &EnvironmentSpec,
		process: &ChildProcess,
	) -> Vec<SmolStr> {
		let environment = &spec.environment;
		let mut args: Vec<SmolStr> = vec![
			"run".into(),
			"--rm".into(),
			"--interactive".into(),
			"--userns=keep-id".into(),
			// a share keeps the host's labels, never relabelled per container
			"--security-opt=label=disable".into(),
		];
		args.extend(environment.shares.iter().map(|share| {
			let mode = if share.writable { "rw" } else { "ro" };
			format!("--volume={0}:{0}:{mode}", share.path).into()
		}));
		for mask in &environment.masks {
			args.push(format!("--tmpfs={mask}").into());
		}
		for device in spec.devices() {
			args.push(format!("--device={device}").into());
		}
		if spec.devices().next().is_some() {
			// the operator's own groups (`uucp`) open a passed device
			args.push("--group-add=keep-groups".into());
		}
		if let Some(memory_mib) = environment.memory_mib {
			// a swap limit equal to the memory limit allows no swap
			args.push(format!("--memory={memory_mib}m").into());
			args.push(format!("--memory-swap={memory_mib}m").into());
		}
		match &environment.network {
			Network::Closed => args.push("--network=none".into()),
			Network::Open => args.push("--network=host".into()),
			Network::Gateway { socket } => {
				args.push(format!("--volume={socket}:{socket}:rw").into());
				args.push("--network=none".into());
			}
		}
		for (key, value) in spec.process_envs(process) {
			args.push(format!("--env={key}={value}").into());
		}
		args.push(format!("--workdir={}", spec.process_cwd(process)).into());
		args.push(spec.image_tag().into());
		args.push(process.command().clone());
		args.extend(process.args().iter().cloned());
		args
	}
}

impl EnvironmentEngineProvider for PodmanEngine {
	fn id(&self) -> &'static str { "container" }

	fn limits(&self) -> EngineLimits { EngineLimits::default() }

	fn build(&self, spec: &EnvironmentSpec) -> SendBoxedFuture<Result> {
		let name = spec.name().to_string();
		let tag = spec.image_tag();
		let containerfile = spec.containerfile();
		Box::pin(async move {
			let Some(containerfile) = containerfile else {
				bevybail!("environment {name} names no image recipe");
			};
			// `-` as the context reads the recipe from stdin, with no context dir
			ChildProcess::new("podman")
				.with_args(["build", "--quiet", "--tag", &tag, "-"])
				.run_async_stdin(containerfile)
				.await?;
			Ok(())
		})
	}

	fn start(
		&self,
		spec: &EnvironmentSpec,
		process: &ChildProcess,
	) -> SendBoxedFuture<Result<EnvironmentProcess>> {
		let process = ChildProcess::new("podman")
			.with_args(Self::run_args(spec, process));
		Box::pin(async move { HostEngine::spawn(process) })
	}
}
