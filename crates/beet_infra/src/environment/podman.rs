use crate::prelude::*;
use beet_core::prelude::*;

/// `container`: rootless podman, driven as a binary (design item 50). Its own
/// tools from an image built off the environment's fragments, the host's
/// kernel, and the host's own user inside (`--userns=keep-id`), so what it
/// writes to a share is the operator's. It cannot map subordinate ids, which
/// a rootless podman inside would need.
///
/// Each process runs in a container named for it, removed whole when the
/// process's handle drops or this process is killed, since killing the
/// `podman run` client alone leaves the container running under its
/// monitor.
#[derive(Debug, Clone, Default, Component, Reflect)]
#[reflect(Component, Default)]
#[component(on_insert = EnvironmentEngine::on_insert::<Self>)]
pub struct PodmanEngine;

impl PodmanEngine {
	/// The `podman run` arguments that start `process` in `spec`, in the
	/// container `name`.
	pub fn run_args(
		spec: &EnvironmentSpec,
		process: &ChildProcess,
		name: &str,
	) -> Vec<SmolStr> {
		let environment = &spec.environment;
		let mut args: Vec<SmolStr> = vec![
			"run".into(),
			"--rm".into(),
			format!("--name={name}").into(),
			"--interactive".into(),
			"--userns=keep-id".into(),
			// a share keeps the host's labels, never relabelled per container
			"--security-opt=label=disable".into(),
		];
		args.extend(environment.shares.iter().map(|share| {
			let mode = if share.writable { "rw" } else { "ro" };
			format!("--volume={0}:{0}:{mode}", share.path).into()
		}));
		// an anonymous volume, empty and removed with the container: a
		// `--tmpfs` is mounted before the shares, so one beneath a share is
		// hidden by it
		for mask in &environment.masks {
			args.push(format!("--mount=type=volume,destination={mask}").into());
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

impl PodmanEngine {
	/// A container's name, unique to this process and run.
	fn container_name(spec: &EnvironmentSpec) -> String {
		use std::sync::atomic::AtomicU64;
		use std::sync::atomic::Ordering;
		static RUN: AtomicU64 = AtomicU64::new(0);
		let name = spec
			.name()
			.chars()
			.map(|ch| match ch.is_ascii_alphanumeric() {
				true => ch,
				false => '-',
			})
			.collect::<String>();
		format!(
			"beet-env-{name}-{}-{}",
			std::process::id(),
			RUN.fetch_add(1, Ordering::Relaxed)
		)
	}
}

impl EnvironmentEngineProvider for PodmanEngine {
	fn id(&self) -> &'static str { "container" }

	fn limits(&self) -> EngineLimits {
		EngineLimits {
			no_subordinate_ids: true,
			..default()
		}
	}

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
		let name = Self::container_name(spec);
		let process = ChildProcess::new("podman")
			.with_args(Self::run_args(spec, process, &name));
		let kill = KillOnDrop::command(
			ChildProcess::new("podman")
				.with_args(["rm", "--force", "--time=0", &name]),
		);
		// `--rm` removes a container whose process exited
		Box::pin(async move { HostEngine::spawn(process, kill?, false) })
	}
}
