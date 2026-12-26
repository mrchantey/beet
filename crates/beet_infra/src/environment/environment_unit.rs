use crate::prelude::*;
use beet_core::prelude::*;

/// The unit each process an environment starts runs in, named here for every
/// engine: a scope of its own beneath the [`ScopeParent`] this process runs in,
/// ie its runner's `agents-<runner>.slice`, holding the environment's memory
/// ceiling, so what the process starts is capped, accounted and killed with it,
/// and a kill at the ceiling is answered as one rather than as a bare exit 137.
///
/// `direct` and `container` start their process through `systemd-run --scope`
/// ([`wrap`](Self::wrap)), `sandbox` has hakoniwa make the scope with the
/// same parent and prefix. An environment declaring its
/// [`slice`](Environment::slice) runs there instead, ie a test proving a
/// ceiling kills runs in [`OOMTEST`](Self::OOMTEST).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnvironmentUnit {
	/// What the scope is made beneath.
	parent: ScopeParent,
	/// The scope's name before its id, ie `beet-env-rust`.
	prefix: SmolStr,
	/// The environment's ceiling in MiB, with no swap beyond it.
	memory_mib: Option<u32>,
}

/// What an [`EnvironmentUnit`]'s scope is made beneath, and by whom.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScopeParent {
	/// A slice of the user's systemd, ie `agents-r4.slice`, which makes the
	/// scope.
	Slice(SmolStr),
	/// The systemd service this process is, by its cgroup's path in the
	/// hierarchy, ie `/system.slice/beet.service`, where systemd leaves that
	/// cgroup to it, so it makes the scope itself and no user need be logged
	/// in. Such a service holds this process in a cgroup of its own beneath
	/// it, since one holding a process gives its children no limits:
	///
	/// ```ini
	/// [Service]
	/// Delegate=yes
	/// DelegateSubgroup=runtime
	/// ```
	///
	/// Only the `sandbox` engine runs here, the others being started by the
	/// user's systemd.
	Service(SmolStr),
}

impl core::fmt::Display for ScopeParent {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		match self {
			Self::Slice(slice) => f.write_str(slice),
			Self::Service(path) => {
				f.write_str(path.rsplit('/').next().unwrap_or(path))
			}
		}
	}
}

impl ScopeParent {
	/// Where the kernel's one cgroup hierarchy is mounted.
	const HIERARCHY: &str = "/sys/fs/cgroup";
	/// The slice a user's transient scope lands in when none is named.
	const APP: &str = "app.slice";

	/// What this process runs in: the deepest slice beneath the user's
	/// systemd, else the service delegated to it, else the slice a scope lands
	/// in by default.
	pub fn current() -> Self {
		let path = Self::own_cgroup().unwrap_or_default();
		Self::slice_of(&path)
			.map(Self::Slice)
			.or_else(|| {
				Self::service_of(&path)
					.filter(|path| Self::is_delegated(path))
					.map(Self::Service)
			})
			.unwrap_or(Self::Slice(Self::APP.into()))
	}

	/// The one an environment declaring `slice` has where it would otherwise
	/// have this: that slice of the user's systemd, or a cgroup of its name in
	/// the service.
	fn with_slice(self, slice: Option<SmolStr>) -> Self {
		match (self, slice) {
			(parent, None) => parent,
			(Self::Slice(_), Some(slice)) => Self::Slice(slice),
			(Self::Service(path), Some(slice)) => {
				Self::Service(format!("{path}/{slice}").into())
			}
		}
	}

	/// This process's cgroup in the unified hierarchy, ie
	/// `/user.slice/user-1000.slice/..`.
	fn own_cgroup() -> Option<SmolStr> {
		fs_ext::read_to_string("/proc/self/cgroup")
			.ok()?
			.lines()
			.find_map(|line| line.strip_prefix("0::"))
			.map(SmolStr::from)
	}

	/// The user's systemd that the process in the cgroup at `path` runs under,
	/// by its own cgroup's path, `None` outside one.
	fn manager_of(path: &str) -> Option<&str> {
		let start = path.find("/user@")?;
		let end = path[start..].find(".service")? + start + ".service".len();
		matches!(path[end..].chars().next(), None | Some('/'))
			.then(|| &path[..end])
	}

	/// The deepest slice at `path` beneath the user's systemd.
	fn slice_of(path: &str) -> Option<SmolStr> {
		path.strip_prefix(Self::manager_of(path)?)?
			.split('/')
			.filter(|component| component.ends_with(".slice"))
			.last()
			.map(SmolStr::from)
	}

	/// The service whose cgroup holds the one at `path`, by its path.
	fn service_of(path: &str) -> Option<SmolStr> {
		let (service, _) = path.rsplit_once('/')?;
		service.ends_with(".service").then(|| service.into())
	}

	/// Whether this process may move another into the cgroup at `path`, asked
	/// by opening what it would write.
	fn is_delegated(path: &str) -> bool {
		std::fs::OpenOptions::new()
			.write(true)
			.open(format!("{}{path}/cgroup.procs", Self::HIERARCHY))
			.is_ok()
	}

	/// `scope`'s cgroup directory for a process in the cgroup at `path`,
	/// `None` for a slice where no user's systemd is above it.
	fn cgroup(&self, path: &str, scope: &str) -> Option<std::path::PathBuf> {
		let parent = match self {
			Self::Service(service) => service.to_string(),
			Self::Slice(slice) => {
				// one nests beneath each dash's prefix, `a-b.slice` in `a.slice`
				let stem = slice.trim_end_matches(".slice");
				stem.match_indices('-')
					.map(|(i, _)| format!("{}.slice", &stem[..i]))
					.chain([slice.to_string()])
					.fold(
						Self::manager_of(path)?.to_string(),
						|parent, slice| format!("{parent}/{slice}"),
					)
			}
		};
		format!("{}{parent}/{scope}", Self::HIERARCHY)
			.xmap(std::path::PathBuf::from)
			.xsome()
	}
}

impl EnvironmentUnit {
	/// The group for kills caused on purpose (arch-config, the header of
	/// `oomtest.slice`), whose units a watcher stays quiet about: each is
	/// named `oomtest-<id>`.
	pub const OOMTEST: &str = "oomtest.slice";

	/// The unit `spec`'s processes run in.
	pub fn new(spec: &EnvironmentSpec) -> Self {
		let slice = spec.environment.slice.clone();
		let group = match slice.as_deref() == Some(Self::OOMTEST) {
			true => "oomtest",
			false => "beet-env",
		};
		let parent = ScopeParent::current().with_slice(slice);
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
			parent,
			prefix: format!("{group}-{name}").into(),
			memory_mib: spec.environment.memory_mib,
		}
	}

	/// What the scope is made beneath.
	pub fn parent(&self) -> &ScopeParent { &self.parent }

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

	/// `scope`'s cgroup directory, `None` for one of the user's systemd where
	/// this process runs outside it.
	pub fn cgroup(&self, scope: &str) -> Option<std::path::PathBuf> {
		self.parent.cgroup(&ScopeParent::own_cgroup()?, scope)
	}

	/// The failure of a process systemd or the kernel killed in `scope` for
	/// want of memory.
	pub fn killed(&self, scope: &str) -> BevyError {
		match self.memory_mib {
			Some(memory_mib) => bevyhow!(
				"killed at its memory ceiling of {memory_mib}MiB, the unit {scope} \
				 in {} having held it all",
				self.parent
			),
			None => bevyhow!(
				"killed by the kernel out of memory, the unit {scope} in {}",
				self.parent
			),
		}
	}

	/// `process` started in `scope` by the user's systemd, beneath the slice
	/// and holding the ceiling. Left loaded once done, so its result is read
	/// by [`answer`](Self::answer), which unloads it.
	///
	/// ## Errors
	/// Errors where no user's systemd is there to start it, this process being
	/// a service of the machine's.
	pub fn wrap(
		&self,
		scope: &str,
		process: &ChildProcess,
	) -> Result<ChildProcess> {
		let ScopeParent::Slice(slice) = &self.parent else {
			bevybail!(
				"`{}` runs in {}, a service of the machine's, where no user's \
				 systemd starts it: declare its environment `sandbox`",
				process.command(),
				self.parent
			);
		};
		let ceiling = self.memory_mib.map(|memory_mib| {
			[
				format!("--property=MemoryMax={memory_mib}M").into(),
				"--property=MemorySwapMax=0".into(),
			]
		});
		ChildProcess::new("systemd-run")
			.with_args(
				[
					"--user".into(),
					"--scope".into(),
					"--quiet".into(),
					format!("--slice={slice}").into(),
					format!("--unit={scope}").into(),
				]
				.into_iter()
				.chain(ceiling.into_iter().flatten())
				.chain(["--".into(), process.command().clone()])
				.chain(process.args().iter().cloned()),
			)
			.xok()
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
		unit.parent()
			.xpect_eq(ScopeParent::Slice("agents-r4.slice".into()));
		unit.scope(7).xpect_eq("beet-env-example_env-7.scope");
		// a planned kill's unit is named for its group
		EnvironmentUnit::new(&spec(
			Environment::new("test", home).with_slice(EnvironmentUnit::OOMTEST),
		))
		.scope(7)
		.xpect_eq("oomtest-test-7.scope");
	}

	#[beet_core::test]
	fn finds_its_cgroup() {
		// a runner's harness, in a slice of its user's systemd
		let user = "/user.slice/user-1000.slice/user@1000.service";
		let runner = format!("{user}/agents.slice/agents-r4.slice/beet.scope");
		ScopeParent::slice_of(&runner)
			.unwrap()
			.xpect_eq("agents-r4.slice");
		let cgroup = |parent: ScopeParent, path: &str| {
			parent
				.cgroup(path, "beet-env-test-7.scope")
				.map(|dir| dir.to_string_lossy().to_string())
		};
		cgroup(ScopeParent::Slice("agents-r4.slice".into()), &runner)
			.unwrap()
			.xpect_eq(format!(
				"/sys/fs/cgroup{user}/agents.slice/agents-r4.slice/beet-env-test-7.scope"
			));

		// a service of the machine's, holding this process beneath it
		let service = "/system.slice/beet-runtime.service";
		let runtime = format!("{service}/runtime");
		ScopeParent::slice_of(&runtime).xpect_none();
		ScopeParent::service_of(&runtime).unwrap().xpect_eq(service);
		cgroup(ScopeParent::Service(service.into()), &runtime)
			.unwrap()
			.xpect_eq(format!("/sys/fs/cgroup{service}/beet-env-test-7.scope"));
		// a slice declared is a cgroup of its own in the service
		ScopeParent::Service(service.into())
			.with_slice(Some("oomtest.slice".into()))
			.xpect_eq(ScopeParent::Service(
				format!("{service}/oomtest.slice").into(),
			));
		// one holding it directly, and a slice with no user's systemd
		ScopeParent::service_of(service).xpect_none();
		cgroup(ScopeParent::Slice("app.slice".into()), service).xpect_none();
	}

	/// What the user's systemd starts is refused in a service, by name.
	#[beet_core::test]
	fn refuses_a_service_with_no_systemd_of_a_users() {
		EnvironmentUnit {
			parent: ScopeParent::Service("/system.slice/beet.service".into()),
			prefix: "beet-env-test".into(),
			memory_mib: None,
		}
		.wrap("beet-env-test-7.scope", &ChildProcess::new("bash"))
		.unwrap_err()
		.to_string()
		.xpect_contains("`bash` runs in beet.service");
	}
}
