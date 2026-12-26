use crate::prelude::*;
use beet_core::prelude::*;

/// The systemd unit each process an environment starts runs in, named here
/// for every engine: a scope of its own beneath the slice this process runs
/// in, ie its runner's `agents-<runner>.slice`, holding the environment's
/// memory ceiling, so what the process starts is capped, accounted and
/// killed with it, and a kill at the ceiling is answered as one rather than
/// as a bare exit 137.
///
/// `direct` and `container` start their process through `systemd-run --scope`
/// ([`wrap`](Self::wrap)), `sandbox` has hakoniwa make the scope with the
/// same slice and prefix. An environment declaring its
/// [`slice`](Environment::slice) runs there instead, ie a test proving a
/// ceiling kills runs in [`OOMTEST`](Self::OOMTEST).
///
/// A runtime that is itself a system service, ie an appliance's, has no
/// user's systemd. Where its unit delegates it its cgroup (`Delegate=yes`),
/// the runtime in a child of it (`DelegateSubgroup=`), the slice is that
/// service's cgroup by its path, ie `/system.slice/beet-runtime.service`, and
/// `sandbox` makes the scope there itself. `direct` and `container` need the
/// user's systemd.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnvironmentUnit {
	/// The slice the scope is made beneath, ie `agents-r4.slice`, or a
	/// delegated cgroup's absolute path.
	slice: SmolStr,
	/// The scope's name before its id, ie `beet-env-rust`.
	prefix: SmolStr,
	/// The environment's ceiling in MiB, with no swap beyond it.
	memory_mib: Option<u32>,
}

impl EnvironmentUnit {
	/// The group for kills caused on purpose (arch-config, the header of
	/// `oomtest.slice`), whose units a watcher stays quiet about: each is
	/// named `oomtest-<id>`.
	pub const OOMTEST: &str = "oomtest.slice";
	/// The slice a user's transient scope lands in when none is named.
	const APP: &str = "app.slice";
	/// Where the unified hierarchy is mounted.
	const CGROUPS: &str = "/sys/fs/cgroup";

	/// The unit `spec`'s processes run in.
	pub fn new(spec: &EnvironmentSpec) -> Self {
		let declared = spec.environment.slice.clone();
		let group = match declared.as_deref() == Some(Self::OOMTEST) {
			true => "oomtest",
			false => "beet-env",
		};
		let slice = match (Self::delegated_service(), declared) {
			(Some(service), Some(slice)) => format!("{service}/{slice}").into(),
			(Some(service), None) => service,
			(None, Some(slice)) => slice,
			(None, None) => Self::current_slice().unwrap_or(Self::APP.into()),
		};
		// a unit name holds no dash of its own beyond the separators
		let name = spec
			.name()
			.chars()
			.map(|ch| match ch.is_ascii_alphanumeric() || ch == '_' {
				true => ch,
				false => '_',
			})
			.collect::<String>();
		Self {
			slice,
			prefix: format!("{group}-{name}").into(),
			memory_mib: spec.environment.memory_mib,
		}
	}

	/// The slice the scope is made beneath, an absolute path where it is a
	/// delegated cgroup.
	pub fn slice(&self) -> &str { &self.slice }

	/// The scope's name before its id.
	pub fn prefix(&self) -> &str { &self.prefix }

	/// The ceiling in MiB, `None` where the environment declares none.
	pub fn memory_mib(&self) -> Option<u32> { self.memory_mib }

	/// The scope named by `id`, `<prefix>-<id>.scope`.
	pub fn scope(&self, id: impl core::fmt::Display) -> SmolStr {
		format!("{}-{id}.scope", self.prefix).into()
	}

	/// An id unique to this process and run, `<pid>-<n>`.
	pub fn next_id() -> SmolStr {
		use std::sync::atomic::AtomicU64;
		use std::sync::atomic::Ordering;
		static RUN: AtomicU64 = AtomicU64::new(0);
		format!(
			"{}-{}",
			std::process::id(),
			RUN.fetch_add(1, Ordering::Relaxed)
		)
		.into()
	}

	/// The deepest slice this process runs in beneath the user's systemd,
	/// read from `/proc/self/cgroup`, `None` outside it.
	pub fn current_slice() -> Option<SmolStr> {
		let path = Self::current_cgroup()?;
		let mut components = path.split('/');
		components.find(|component| {
			component.starts_with("user@") && component.ends_with(".service")
		})?;
		components
			.filter(|component| component.ends_with(".slice"))
			.last()
			.map(SmolStr::from)
	}

	/// This process's cgroup in the unified hierarchy, ie `/user.slice/..`.
	fn current_cgroup() -> Option<String> {
		fs_ext::read_to_string("/proc/self/cgroup")
			.ok()?
			.lines()
			.find_map(|line| line.strip_prefix("0::"))
			.map(str::to_string)
	}

	/// The cgroup of the system service this process runs in, where it is
	/// delegated to this process's user.
	fn delegated_service() -> Option<SmolStr> {
		cfg_if! {
			if #[cfg(target_os = "linux")] {
				use std::os::unix::fs::MetadataExt;
				let path = Self::current_cgroup()?;
				let service = Self::service_above(&path)?;
				let owner = |path: &str| {
					std::fs::metadata(path).ok().map(|meta| meta.uid())
				};
				(owner(&format!("{}{service}", Self::CGROUPS))?
					== owner("/proc/self")?)
				.then(|| service.into())
			} else {
				None
			}
		}
	}

	/// The system service a process at cgroup `path` runs in a child of, ie
	/// `/system.slice/beet-runtime.service` for its `/runtime`. A cgroup
	/// holding a process itself can cap no child, so its own service is none,
	/// nor is one beneath a user's systemd, which makes its scopes.
	fn service_above(path: &str) -> Option<&str> {
		let end = path.find(".service/")? + ".service".len();
		let service = &path[..end];
		(!service.rsplit('/').next()?.starts_with("user@")).then_some(service)
	}

	/// `scope`'s cgroup directory, beneath the delegated service or the user's
	/// systemd this process runs under, `None` outside both.
	pub fn cgroup(&self, scope: &str) -> Option<std::path::PathBuf> {
		let mut dir = std::path::PathBuf::from(Self::CGROUPS);
		if let Some(delegated) = self.slice.strip_prefix('/') {
			return dir.join(delegated).join(scope).xsome();
		}
		let path = Self::current_cgroup()?;
		let end = path.find(".service/").or_else(|| {
			path.ends_with(".service")
				.then(|| path.len() - ".service".len())
		})?;
		let manager = &path[..end + ".service".len()];
		manager
			.rsplit('/')
			.next()
			.filter(|name| name.starts_with("user@"))?;
		// a slice nests beneath each dash's prefix, `a-b.slice` in `a.slice`
		let stem = self.slice.trim_end_matches(".slice");
		let slices = stem
			.match_indices('-')
			.map(|(i, _)| format!("{}.slice", &stem[..i]))
			.chain([self.slice.to_string()]);
		dir.push(manager.trim_start_matches('/'));
		for slice in slices {
			dir.push(slice);
		}
		dir.push(scope);
		dir.xsome()
	}

	/// The failure of a process systemd or the kernel killed in `scope` for
	/// want of memory.
	pub fn killed(&self, scope: &str) -> BevyError {
		match self.memory_mib {
			Some(memory_mib) => bevyhow!(
				"killed at its memory ceiling of {memory_mib}MiB, the unit {scope} \
				 in {} having held it all",
				self.slice
			),
			None => bevyhow!(
				"killed by the kernel out of memory, the unit {scope} in {}",
				self.slice
			),
		}
	}

	/// `process` started in `scope` by the user's systemd, beneath the slice
	/// and holding the ceiling. Left loaded once done, so its result is read
	/// by [`answer`](Self::answer), which unloads it.
	pub fn wrap(&self, scope: &str, process: &ChildProcess) -> ChildProcess {
		let ceiling = self.memory_mib.map(|memory_mib| {
			[
				format!("--property=MemoryMax={memory_mib}M").into(),
				"--property=MemorySwapMax=0".into(),
			]
		});
		ChildProcess::new("systemd-run").with_args(
			[
				"--user".into(),
				"--scope".into(),
				"--quiet".into(),
				format!("--slice={}", self.slice).into(),
				format!("--unit={scope}").into(),
			]
			.into_iter()
			.chain(ceiling.into_iter().flatten())
			.chain(["--".into(), process.command().clone()])
			.chain(process.args().iter().cloned()),
		)
	}

	/// Kills everything in `scope`.
	pub fn kill(scope: &str) -> ChildProcess {
		ChildProcess::new("systemctl").with_args([
			"--user",
			"kill",
			"--signal=SIGKILL",
			"--kill-whom=all",
			scope,
		])
	}

	/// The answer of a process in `scope` that exited with `code`: the code,
	/// or a failure naming the scope and the ceiling where systemd killed it
	/// there. A failed scope is unloaded once read.
	pub async fn answer(&self, scope: &str, code: i32) -> Result<i32> {
		if code == 0 {
			return code.xok();
		}
		let state = UnitState::settled(scope, code).await;
		if state.active == "failed" {
			ChildProcess::new("systemctl")
				.with_args(["--user", "reset-failed", scope])
				.run_async_unchecked()
				.await
				.ok();
		}
		match state.result.as_str() {
			"oom-kill" => Err(self.killed(scope)),
			_ => code.xok(),
		}
	}
}

/// What systemd says of a unit: its state and how it last ended.
#[derive(Debug, Default)]
struct UnitState {
	/// `active`, `deactivating`, `failed`, `inactive`..
	active: String,
	/// `success`, `oom-kill`..
	result: String,
}

impl UnitState {
	/// How long systemd is given to settle a unit whose process has exited.
	const SETTLE_MILLIS: u64 = 1000;

	/// `scope`'s state once systemd has handled its process's exit: a
	/// process killed outright may exit before systemd has read the kill, so
	/// a still active scope is read again until it settles or the time is up.
	async fn settled(scope: &str, code: i32) -> Self {
		let killed = code == 128 + 9;
		let start = Instant::now();
		loop {
			let state = Self::read(scope).await;
			let settling =
				matches!(state.active.as_str(), "activating" | "deactivating")
					|| (killed && state.active == "active");
			if !settling
				|| start.elapsed().as_millis() as u64 >= Self::SETTLE_MILLIS
			{
				return state;
			}
			time_ext::sleep_millis(20).await;
		}
	}

	/// `scope`'s state now, empty where systemd has unloaded it.
	async fn read(scope: &str) -> Self {
		let Ok(output) = ChildProcess::new("systemctl")
			.with_args([
				"--user",
				"show",
				"--property=ActiveState",
				"--property=Result",
				scope,
			])
			.run_async_unchecked()
			.await
		else {
			return default();
		};
		let mut state = Self::default();
		for line in String::from_utf8_lossy(&output.stdout).lines() {
			match line.split_once('=') {
				Some(("ActiveState", value)) => state.active = value.into(),
				Some(("Result", value)) => state.result = value.into(),
				_ => {}
			}
		}
		state
	}
}

#[cfg(test)]
mod test {
	use super::*;

	fn spec(environment: Environment) -> EnvironmentSpec {
		EnvironmentSpec {
			environment,
			fragments: default(),
			hosts: None,
		}
	}

	#[beet_core::test]
	fn names_its_scope() {
		let home = AbsPath::new_unchecked("/tmp");
		let unit = EnvironmentUnit::new(&spec(
			Environment::new("example env", home.clone())
				.with_slice("agents-r4.slice"),
		));
		unit.slice().xpect_eq("agents-r4.slice");
		unit.scope(7).xpect_eq("beet-env-example_env-7.scope");
		// a planned kill's unit is named for its group
		EnvironmentUnit::new(&spec(
			Environment::new("test", home).with_slice(EnvironmentUnit::OOMTEST),
		))
		.scope(7)
		.xpect_eq("oomtest-test-7.scope");
	}

	#[beet_core::test]
	fn finds_the_service_above() {
		EnvironmentUnit::service_above(
			"/system.slice/beet-runtime.service/runtime",
		)
		.xpect_eq(Some("/system.slice/beet-runtime.service"));
		// the service itself, a user's systemd and a bare container
		for path in [
			"/system.slice/beet-runtime.service",
			"/user.slice/user-1000.slice/user@1000.service/app.slice/foo.scope",
			"/",
		] {
			EnvironmentUnit::service_above(path).xpect_none();
		}
	}

	#[beet_core::test]
	fn finds_a_delegated_cgroup() {
		EnvironmentUnit {
			slice: "/system.slice/beet-runtime.service".into(),
			prefix: "beet-env-client".into(),
			memory_mib: None,
		}
		.cgroup("beet-env-client-7.scope")
		.unwrap()
		.to_string_lossy()
		.to_string()
		.xpect_eq(
			"/sys/fs/cgroup/system.slice/beet-runtime.service/beet-env-client-7.scope",
		);
	}

	#[beet_core::test]
	fn finds_its_cgroup() {
		// outside a user's systemd, ie a bare container, there is none
		if EnvironmentUnit::current_slice().is_none() {
			return;
		}
		EnvironmentUnit::new(&spec(
			Environment::new("test", AbsPath::new_unchecked("/tmp"))
				.with_slice("agents-r4.slice"),
		))
		.cgroup("beet-env-test-7.scope")
		.unwrap()
		.to_string_lossy()
		.to_string()
		.xpect_contains(
			".service/agents.slice/agents-r4.slice/beet-env-test-7.scope",
		)
		.xpect_starts_with("/sys/fs/cgroup/");
	}
}
