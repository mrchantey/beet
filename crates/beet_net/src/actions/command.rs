//! Run an arbitrary external process as a behavior-tree leaf.
use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::prelude::*;

/// Runs an external process as a behavior-tree step, streaming its stdout/stderr
/// live to the terminal and failing (propagating an error) on a non-zero exit.
///
/// A BSX-authorable leaf: `exe` is required, `args`/`cwd`/`env`/`hosts_env` are
/// optional, so a bare `<Command exe=".."/>` is enough to make the entity
/// runnable. A relative `cwd` resolves against the entity's nearest
/// [`BlobStore`], or its [`SourceDirectory`] in a dependency's document, which
/// must be a local one, so a document's commands run where its package is.
///
/// Output streams live because the child inherits the parent's stdio (see
/// [`ChildProcess::spawn`]), which suits multi-minute builds where you want to
/// watch progress rather than wait for a buffered dump.
///
/// # Example
/// ```bsx
/// <Command exe="cargo" args=["build","--release"] cwd="crates/foo" env=["RUST_LOG=info"]/>
/// ```
///
/// ## Errors
/// - Errors if `exe` is empty.
/// - Errors if a relative `cwd` has no local ancestor store to resolve against.
/// - Errors if the process fails to spawn or exits non-zero.
#[action]
#[derive(Debug, Component, Reflect)]
#[reflect(Component, Default)]
pub async fn Command(
	/// The executable to run, eg `"cargo"` or `"sh"`. Required; an empty `exe`
	/// errors when the action runs.
	#[field]
	exe: SmolStr,
	/// Arguments passed to `exe`, authored as `args=["build","--release"]`.
	#[field]
	args: Vec<SmolStr>,
	/// Working directory for the child. Empty inherits the current directory; a
	/// relative path resolves against the nearest ancestor [`BlobStore`], an
	/// absolute path is used as-is.
	#[field]
	cwd: SmolStr,
	/// Environment variables to set, each `"KEY=VALUE"`, authored as
	/// `env=["KEY=val"]`. These are added to (not replacing) the inherited env.
	#[field]
	env: Vec<SmolStr>,
	/// A variable to set to the hosts the entity this acts on ([`ActionOf`])
	/// reaches, its [`AllowedHosts::host_list`], ie a gateway's settings
	/// written from what it encloses. Empty sets none.
	#[field]
	hosts_env: SmolStr,
	cx: ActionContext,
) -> Result<Outcome> {
	if exe.is_empty() {
		bevybail!("`Command` requires a non-empty `exe`");
	}

	// build the process, parsing each `KEY=VALUE` env entry (an entry without a
	// `=` sets the key to an empty value).
	let mut proc =
		ChildProcess::new(exe.clone()).with_args(args.iter().cloned());
	if !env.is_empty() {
		proc = proc.with_envs(env.iter().map(
			|entry| match entry.split_once('=') {
				Some((key, val)) => (key.to_string(), val.to_string()),
				None => (entry.to_string(), String::new()),
			},
		));
	}

	if !hosts_env.is_empty() {
		let hosts = Command::reached_hosts(&cx.caller).await?;
		proc = proc.with_envs([(hosts_env.to_string(), hosts.host_list())]);
	}

	if !cwd.is_empty() {
		proc = proc.with_cwd(Command::resolve_cwd(&cx.caller, &cwd).await?);
	}

	// spawn (inherits parent stdio, so output streams live) and wait.
	info!("running: {proc}");
	let mut handle = proc.spawn()?;
	let status = handle.status().await?;
	if !status.success() {
		bevybail!("`{exe}` exited with {status}");
	}
	Outcome::PASS.xok()
}

impl Command {
	/// The hosts the entity `caller` acts on reaches, refused where it
	/// reaches none, so a gateway is never written an empty list.
	async fn reached_hosts(caller: &AsyncEntity) -> Result<AllowedHosts> {
		caller
			.with_state::<(ActionOfQuery, AllowedHostsQuery), _>(
				|entity, (actions, hosts)| {
					let target = actions.entity(entity);
					hosts.reached_by(target).ok_or_else(|| {
						bevyhow!(
							"`hosts_env` needs the entity {target} acts on to reach a host, and it declares none"
						)
					})
				},
			)
			.await?
	}

	/// `cwd` as an absolute path: as-is when absolute, else against the
	/// directory of the document that wrote it ([`SourceDirectoryQuery`]),
	/// which must be local.
	async fn resolve_cwd(caller: &AsyncEntity, cwd: &str) -> Result<AbsPath> {
		let cwd = SmolPath::new(cwd);
		if cwd.is_absolute() {
			return AbsPath::new_unchecked(cwd.as_str()).xok();
		}
		let store = caller
			.with_state::<SourceDirectoryQuery, _>(|entity, directories| {
				directories.get(entity)
			})
			.await?
			.ok_or_else(|| {
				bevyhow!(
					"relative cwd `{cwd}` needs an ancestor store to resolve against"
				)
			})?;
		store
			.local_path(&FwdPath::new(cwd.as_str())?)
			.ok_or_else(|| {
				bevyhow!(
					"relative cwd `{cwd}` needs a local store, not {}",
					store.describe()
				)
			})
	}

	/// Create a command for the given executable, with no args/cwd/env.
	pub fn new(exe: impl Into<SmolStr>) -> Self {
		Self {
			exe: exe.into(),
			..default()
		}
	}

	/// Set `var` to the hosts the entity this acts on reaches.
	pub fn with_hosts_env(mut self, var: impl Into<SmolStr>) -> Self {
		self.hosts_env = var.into();
		self
	}

	/// Set the arguments passed to the executable.
	pub fn with_args(
		mut self,
		args: impl IntoIterator<Item = impl Into<SmolStr>>,
	) -> Self {
		self.args = args.into_iter().map(Into::into).collect();
		self
	}

	/// Set the working directory, relative to the nearest ancestor store.
	pub fn with_cwd(mut self, cwd: impl Into<SmolStr>) -> Self {
		self.cwd = cwd.into();
		self
	}

	/// Set the environment variables, each `"KEY=VALUE"`.
	pub fn with_env(
		mut self,
		env: impl IntoIterator<Item = impl Into<SmolStr>>,
	) -> Self {
		self.env = env.into_iter().map(Into::into).collect();
		self
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[beet_core::test]
	async fn runs_and_passes() {
		AsyncPlugin::world()
			.spawn(Command::new("true"))
			.call::<(), Outcome>(())
			.await
			.unwrap()
			.xpect_eq(Outcome::PASS);
	}

	#[beet_core::test]
	async fn non_zero_exit_errors() {
		AsyncPlugin::world()
			.spawn(Command::new("false"))
			.call::<(), Outcome>(())
			.await
			.xpect_err();
	}

	#[beet_core::test]
	async fn empty_exe_errors() {
		AsyncPlugin::world()
			.spawn(Command::default())
			.call::<(), Outcome>(())
			.await
			.xpect_err();
	}

	#[beet_core::test]
	async fn relative_cwd_resolves_against_the_store() {
		let dir = TempDir::new().unwrap();
		fs_ext::create_dir_all(dir.path().join("sub")).unwrap();
		let mut world = AsyncPlugin::world();
		let store = world
			.spawn(BlobStore::new(FsStore::new(dir.path().clone())))
			.id();
		// `test -d ../sub` holds only from inside the store's `sub`
		world
			.spawn((
				ChildOf(store),
				Command::new("sh")
					.with_args(["-c", "test -d ../sub"])
					.with_cwd("sub"),
			))
			.call::<(), Outcome>(())
			.await
			.unwrap()
			.xpect_eq(Outcome::PASS);
	}

	/// A gateway's write reads what the unit it encloses reaches: the
	/// unit's own declaration with every one beneath it.
	#[beet_core::test]
	async fn hosts_env_reads_the_reach_of_what_it_acts_on() {
		let mut world = AsyncPlugin::world();
		let frame = world
			.spawn(AllowedHosts::new([AllowedHost::new("example.org")]))
			.id();
		world.spawn((
			ChildOf(frame),
			AllowedHosts::new([AllowedHost::new("*.example.com:8443")]),
		));
		world
			.spawn((
				ActionOf(frame),
				Command::new("sh")
					.with_args([
						"-c",
						r#"test "$ALLOWED_HOSTS" = "example.org,*.example.com:8443""#,
					])
					.with_hosts_env("ALLOWED_HOSTS"),
			))
			.call::<(), Outcome>(())
			.await
			.unwrap()
			.xpect_eq(Outcome::PASS);
	}

	#[beet_core::test]
	async fn hosts_env_refuses_a_unit_reaching_none() {
		let mut world = AsyncPlugin::world();
		let frame = world.spawn_empty().id();
		world
			.spawn((
				ActionOf(frame),
				Command::new("true").with_hosts_env("ALLOWED_HOSTS"),
			))
			.call::<(), Outcome>(())
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("declares none");
	}

	#[beet_core::test]
	async fn relative_cwd_needs_a_store() {
		AsyncPlugin::world()
			.spawn(Command::new("true").with_cwd("sub"))
			.call::<(), Outcome>(())
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("ancestor store");
	}

	#[beet_core::test]
	async fn args_and_env_resolve() {
		// `sh -c 'test "$FOO" = bar'` exits 0 only when the env arrived.
		AsyncPlugin::world()
			.spawn(
				Command::new("sh")
					.with_args(["-c", r#"test "$FOO" = bar"#])
					.with_env(["FOO=bar"]),
			)
			.call::<(), Outcome>(())
			.await
			.unwrap()
			.xpect_eq(Outcome::PASS);
	}
}
