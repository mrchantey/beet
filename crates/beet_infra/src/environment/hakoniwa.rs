use crate::prelude::*;
use beet_core::prelude::*;

/// `sandbox`: hakoniwa, linked (design item 50). The host's own tools read
/// only, a fresh `/dev` and `/tmp`, and writes confined to the writable
/// shares, in new user, mount and pid namespaces, and a network namespace
/// unless the network is open.
///
/// hakoniwa forks this process and sets the namespaces up before its `exec`,
/// so a process is started off the async executor.
#[derive(Debug, Clone, Default, Component, Reflect)]
#[reflect(Component, Default)]
#[component(on_insert = EnvironmentEngine::on_insert::<Self>)]
pub struct HakoniwaEngine;

impl HakoniwaEngine {
	/// The host directories the sandbox's root sees, read only.
	const ROOTFS: [&str; 7] =
		["/bin", "/etc", "/lib", "/lib64", "/lib32", "/sbin", "/usr"];

	/// The container a process starts in, declared from `spec` and the
	/// variables the process starts with.
	fn container(
		spec: &EnvironmentSpec,
		envs: &[(SmolStr, SmolStr)],
	) -> Result<hakoniwa::Container> {
		let environment = &spec.environment;
		let mut container = hakoniwa::Container::new();
		container
			.rootfs("/")
			.map_err(|err| bevyhow!("sandbox rootfs: {err}"))?
			.devfsmount("/dev")
			.tmpfsmount("/tmp")
			// a bind's remount keeps the flags its source locks, ie sysfs's
			// `nodev` and `noexec`, which a user namespace may never drop
			.runctl(hakoniwa::Runctl::MountFallback);
		for share in &environment.shares {
			let path = share.path.to_string();
			match share.writable {
				true => container.bindmount_rw(&path, &path),
				false => container.bindmount_ro(&path, &path),
			};
		}
		for dir in Self::tool_dirs(spec, envs) {
			container.bindmount_ro(&dir, &dir);
		}
		for device in spec.devices() {
			let path = device.to_string();
			container.bindmount_rw(&path, &path);
		}
		for mask in &environment.masks {
			container.tmpfsmount(&mask.to_string());
		}
		// a device is found through sysfs, ie a serial port by its usb ids
		if spec.devices().next().is_some() {
			container.bindmount_ro("/sys", "/sys");
		}
		// a cgroup of its own under the user's systemd, which kills the
		// sandbox's processes together at the ceiling rather than the machine's
		if let Some(memory_mib) = environment.memory_mib {
			let bytes = memory_mib as i64 * 1024 * 1024;
			let mut memory = hakoniwa::cgroups::Memory::default();
			memory.limit(bytes).swap(bytes);
			let mut resources = hakoniwa::cgroups::Resources::default();
			resources.memory(memory);
			container.cgroups_resources(resources);
		}
		match &environment.network {
			// `/etc/resolv.conf` links under `/run`, which is not mounted: its
			// target is bound alone
			Network::Open => {
				if let Ok(resolver) = std::fs::canonicalize("/etc/resolv.conf")
					&& !resolver.starts_with("/etc")
				{
					let resolver = resolver.to_string_lossy();
					container.bindmount_ro(&resolver, &resolver);
				}
			}
			Network::Closed => {
				container.unshare(hakoniwa::Namespace::Network);
			}
			// a socket at a path is reached through the mount namespace, so the
			// gateway is the one thing a closed network namespace still reaches
			// its directory, since hakoniwa opens a bind's target first and a
			// socket cannot be opened
			Network::Gateway { socket } => {
				container.unshare(hakoniwa::Namespace::Network);
				if let Some(dir) = socket.parent() {
					let dir = dir.to_string();
					container.bindmount_rw(&dir, &dir);
				}
			}
		}
		container.xok()
	}
}

impl HakoniwaEngine {
	/// The code hakoniwa answers where the sandbox itself failed to start.
	const SETUP_FAILURE: i32 = 125;
	/// The reason hakoniwa gives where the sandbox was killed whole, which
	/// it answers as a setup failure.
	const KILLED: &str = "container received signal SIGKILL";

	/// The host directories holding a tool the fragments name, outside the
	/// root and the shares: where `PATH` finds it, and where that resolves
	/// to, so a host toolchain installed under the home answers inside.
	fn tool_dirs(
		spec: &EnvironmentSpec,
		envs: &[(SmolStr, SmolStr)],
	) -> Vec<String> {
		use std::path::Path;
		use std::path::PathBuf;
		let visible = Self::ROOTFS
			.iter()
			.map(PathBuf::from)
			.chain(
				spec.environment
					.shares
					.iter()
					.map(|share| PathBuf::from(share.path.as_str())),
			)
			.collect::<Vec<_>>();
		let mut dirs = Vec::<PathBuf>::new();
		for program in spec.tools().map(Tool::program) {
			let found = PathBuf::from(Self::resolve(program, envs));
			if !found.is_absolute() || !found.exists() {
				continue;
			}
			let resolved = std::fs::canonicalize(&found).unwrap_or_default();
			for dir in [found.parent(), resolved.parent()]
				.into_iter()
				.flatten()
				.filter(|dir| *dir != Path::new(""))
			{
				if !visible.iter().any(|root| dir.starts_with(root))
					&& !dirs.iter().any(|known| known == dir)
				{
					dirs.push(dir.to_path_buf());
				}
			}
		}
		dirs.iter()
			.map(|dir| dir.to_string_lossy().to_string())
			.collect()
	}

	/// `program` as a path: hakoniwa calls `execve`, which searches no
	/// `PATH`, and the sandbox's `/usr` is the host's, so the host resolves it.
	fn resolve(program: &str, envs: &[(SmolStr, SmolStr)]) -> String {
		if program.contains('/') {
			return program.to_string();
		}
		envs.iter()
			.rev()
			.find(|(key, _)| key == "PATH")
			.map(|(_, path)| path.to_string())
			.unwrap_or_default()
			.split(':')
			.map(|dir| format!("{dir}/{program}"))
			.find(|candidate| fs_ext::exists(candidate).unwrap_or(false))
			.unwrap_or(program.to_string())
	}
}

impl EnvironmentEngineProvider for HakoniwaEngine {
	fn id(&self) -> &'static str { "sandbox" }

	fn limits(&self) -> EngineLimits { EngineLimits::default() }

	fn build(&self, _spec: &EnvironmentSpec) -> SendBoxedFuture<Result> {
		Box::pin(async { Ok(()) })
	}

	fn start(
		&self,
		spec: &EnvironmentSpec,
		process: &ChildProcess,
	) -> SendBoxedFuture<Result<EnvironmentProcess>> {
		let envs = spec.process_envs(process);
		let container = Self::container(spec, &envs);
		let cwd = spec.process_cwd(process);
		let program = Self::resolve(process.command(), &envs);
		let args = process
			.args()
			.iter()
			.map(|arg| arg.to_string())
			.collect::<Vec<_>>();
		Box::pin(async move {
			let container = container?;
			let mut child = blocking::unblock(move || {
				let mut command = container.command(&program);
				command
					.args(&args)
					.current_dir(cwd.to_string())
					.stdin(hakoniwa::Stdio::piped())
					.stdout(hakoniwa::Stdio::piped())
					.stderr(hakoniwa::Stdio::piped());
				for (key, value) in &envs {
					command.env(key, value);
				}
				command.spawn()
			})
			.await
			.map_err(|err| bevyhow!("sandbox spawn: {err}"))?;
			let stdin = child
				.stdin
				.take()
				.map(|pipe| Box::new(blocking::Unblock::new(pipe)) as _);
			let stdout = child
				.stdout
				.take()
				.map(|pipe| Box::new(blocking::Unblock::new(pipe)) as _);
			let stderr = child
				.stderr
				.take()
				.map(|pipe| Box::new(blocking::Unblock::new(pipe)) as _);
			EnvironmentProcess::new(stdin, stdout, stderr, async move {
				let status = blocking::unblock(move || child.wait())
					.await
					.map_err(|err| bevyhow!("sandbox wait: {err}"))?;
				match status.exit_code {
					Some(code) => Ok(code),
					// the whole sandbox killed, ie at its memory ceiling, its
					// process with it
					None if status.reason == Self::KILLED => Ok(128 + 9),
					// a setup failure inside never ran the program
					None if status.code == Self::SETUP_FAILURE => {
						bevybail!("sandbox: {}", status.reason)
					}
					// a signal, 128 + its number
					None => Ok(status.code),
				}
			})
			.xok()
		})
	}
}
