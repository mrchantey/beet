use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// Where a runner's process runs: the paths, network, home and variables an
/// entity's processes see. Its engine is a component beside it or on an
/// ancestor ([`EnvironmentEngine`]), and what it includes are the
/// [`Fragment`]s beneath it, so one entity reads as the whole declaration:
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_infra::prelude::*;
/// let mut world = InfraPlugin::world();
/// let entity = world
/// 	.spawn((
/// 		Environment::new("rust", AbsPath::new_unchecked("/tmp")),
/// 		DirectEngine,
/// 		children![Fragment::rust()],
/// 	))
/// 	.id();
/// world
/// 	.with_state::<EnvironmentQuery, _>(|query| query.spec(entity))
/// 	.unwrap()
/// 	.tools()
/// 	.count()
/// 	.xpect_eq(4);
/// ```
///
/// Or as markup, each path written as any path is, workspace relative unless
/// rooted or under `~`:
///
/// ```text
/// <Environment name="sandbox" home="../../home" network=Open
/// 	shares=[{path:"../..", writable:true}, {path:"~/.rustup", writable:false}]
/// 	inherit=["PATH", "USER"] env_paths={RUSTUP_HOME:"~/.rustup"}
/// 	memory_mib=6144 {HakoniwaEngine}>
/// 	<RustFragment/>
/// </Environment>
/// ```
///
/// A path is shared at the path it has on the machine, so a runner is one tree
/// at one path in every environment and a link in a message still opens.
///
/// A [`PtySession`] opened beneath it runs in it, on its engine
/// ([`EnvironmentEngine::start_pty`]).
#[derive(Debug, Clone, Default, SetWith, Component, Reflect)]
#[reflect(Component, Default)]
#[require(PtyLauncher = Environment::pty_launcher())]
pub struct Environment {
	/// Names the environment in a refusal, and the image a built engine tags.
	#[set_with(into)]
	pub name: SmolStr,
	/// The home a process inside sees, ie a runner's `home/`.
	pub home: AbsPath,
	/// Paths on the machine visible inside, at the same path.
	#[set_with(skip)]
	pub shares: Vec<SharedPath>,
	/// Paths on the machine hidden inside by an empty directory, where an environment
	/// seeing the machine's own tree would otherwise see them, ie a config the
	/// user namespace shows owned by `nobody`, which ssh refuses.
	#[set_with(skip)]
	pub masks: Vec<AbsPath>,
	/// What it reaches of the network.
	pub network: Network,
	/// The user ids a process inside holds.
	pub ids: UserIds,
	/// The machine's variables a process inside starts with as the machine holds
	/// them, ie `PATH` or `USER`; one the machine lacks stays unset.
	#[set_with(skip)]
	pub inherit: Vec<SmolStr>,
	/// Variables every process inside starts with, over any inherited.
	#[set_with(skip)]
	pub envs: HashMap<SmolStr, SmolStr>,
	/// Variables holding a path on the machine, ie `RUSTUP_HOME`, authored as any path
	/// is so the value is absolute wherever the declaration is read.
	#[set_with(skip)]
	pub env_paths: HashMap<SmolStr, AbsPath>,
	/// The memory its processes may hold together, in MiB, squeezed as they
	/// near it and killed beyond it ([`EnvironmentUnit::squeeze_mib`]);
	/// `None` leaves them bounded by the machine alone.
	#[set_with(unwrap_option)]
	pub memory_mib: Option<u32>,
	/// The systemd slice its processes run beneath, ie
	/// [`EnvironmentUnit::OOMTEST`]; `None` runs them beneath the slice this
	/// process runs in, its runner's ([`EnvironmentUnit`]).
	#[set_with(unwrap_option, into)]
	pub slice: Option<SmolStr>,
}

/// A path on the machine visible inside an environment, at the same path.
#[derive(Debug, Clone, Default, Reflect)]
#[reflect(Default)]
pub struct SharedPath {
	/// The path, on the machine and inside.
	pub path: AbsPath,
	/// Whether a process inside may write it.
	pub writable: bool,
}

/// What an environment reaches of the network.
#[derive(Debug, Clone, Default, Reflect)]
#[reflect(Default)]
pub enum Network {
	/// Nothing.
	#[default]
	Closed,
	/// The machine's network, unfiltered.
	Open,
	/// Only the gateway, a unix socket on the machine seen inside at the same
	/// path.
	Gateway {
		/// The gateway's socket.
		socket: AbsPath,
	},
}

/// The user ids a process inside an environment holds.
#[derive(Debug, Clone, Default, PartialEq, Eq, Reflect)]
#[reflect(Default)]
pub enum UserIds {
	/// The operator's own id alone, seen as itself.
	#[default]
	Own,
	/// The operator's own as root, and the operator's subordinate ids
	/// (`/etc/subuid`, `/etc/subgid`) beneath it, so a process inside may
	/// hand ids of its own out, ie rootless podman running a container.
	Subordinate,
}

impl Environment {
	/// Starts each PTY session opened beneath an environment in it, here or in
	/// the process holding the session.
	fn pty_launcher() -> PtyLauncher {
		let resolve = async |entity: AsyncEntity| {
			entity
				.with_state::<EnvironmentQuery, _>(|entity, query| {
					query.resolve(entity)
				})
				.await?
		};
		PtyLauncher::new(move |entity, process, size| async move {
			let (spec, engine) = resolve(entity).await?;
			engine.start_pty(&spec, &process, size).await
		})
		.described_by(move |entity| async move {
			let (spec, engine) = resolve(entity.clone()).await?;
			entity
				.world()
				.with(move |world: &mut World| {
					let registry = world.resource::<AppTypeRegistry>().read();
					let place = ResolvedEnvironment {
						spec: spec.with_inherited(&engine),
						engine: engine.describe(&registry)?.xsome(),
					};
					DescribedComponent::new(&place, &registry)?.xsome().xok()
				})
				.await
		})
	}

	/// An environment with nothing shared and the network closed.
	pub fn new(name: impl Into<SmolStr>, home: AbsPath) -> Self {
		Self::default().with_name(name).with_home(home)
	}

	/// Shares a path on the machine at the same path.
	pub fn with_share(mut self, path: AbsPath, writable: bool) -> Self {
		self.shares.push(SharedPath { path, writable });
		self
	}

	/// Hides `path` inside by an empty directory.
	pub fn with_mask(mut self, path: AbsPath) -> Self {
		self.masks.push(path);
		self
	}

	/// Passes the machine's `key` in as the machine holds it.
	pub fn with_inherit(mut self, key: impl Into<SmolStr>) -> Self {
		self.inherit.push(key.into());
		self
	}

	/// Sets a variable every process inside starts with.
	pub fn with_env(
		mut self,
		key: impl Into<SmolStr>,
		value: impl Into<SmolStr>,
	) -> Self {
		self.envs.insert(key.into(), value.into());
		self
	}

	/// Sets a variable holding a path on the machine.
	pub fn with_env_path(
		mut self,
		key: impl Into<SmolStr>,
		path: AbsPath,
	) -> Self {
		self.env_paths.insert(key.into(), path);
		self
	}
}

/// An environment as its engine runs it: its own declaration with the
/// [`Fragment`]s beneath it, in the order they are authored. Resolved from
/// the world by [`EnvironmentQuery`], then owned by the engine's futures.
#[derive(Debug, Clone, Default, Reflect)]
#[reflect(Default)]
pub struct EnvironmentSpec {
	/// The environment's own declaration.
	pub environment: Environment,
	/// The fragments it includes.
	pub fragments: Vec<Fragment>,
	/// The hosts it and everything inside it declare they reach, `None`
	/// where nothing declares any.
	pub hosts: Option<AllowedHosts>,
}

/// An [`Environment`] resolved in another process, what is started beneath its
/// entity running in it as it would there: nothing around it here is asked.
#[derive(Debug, Clone, Default, Component, Reflect)]
#[reflect(Component, Default)]
#[require(PtyLauncher = ResolvedEnvironment::pty_launcher())]
pub struct ResolvedEnvironment {
	/// The environment, each variable it inherits already read.
	pub spec: EnvironmentSpec,
	/// The component of the engine running it
	/// ([`EnvironmentEngine::describe`]), `None` for one that runs nothing.
	pub engine: Option<DescribedComponent>,
}

impl ResolvedEnvironment {
	fn pty_launcher() -> PtyLauncher {
		PtyLauncher::new(|entity, process, size| async move {
			let (spec, engine) = entity
				.with_world(|world, entity| -> Result<_> {
					let mut entity = world.get_entity_mut(entity)?;
					let Self { spec, engine } =
						entity.get_or_else::<Self>()?.clone();
					engine
						.ok_or_else(|| {
							bevyhow!(
								"no engine runs environment {}",
								spec.name()
							)
						})?
						.insert(&mut entity)?;
					// its hook lands the handle by command
					entity.world_scope(World::flush);
					let engine =
						entity.get_or_else::<EnvironmentEngine>()?.clone();
					(spec, engine).xok()
				})
				.await??;
			engine.start_pty(&spec, &process, size).await
		})
	}
}

impl EnvironmentSpec {
	/// This with each variable a process of `engine`'s would have of this
	/// runtime read now, for a process holding others of the same names.
	fn with_inherited(mut self, engine: &EnvironmentEngine) -> Self {
		let mut inherited = core::mem::take(&mut self.environment.inherit);
		if engine.limits().no_closed_variables {
			// but this launch's own, which no process of its is given
			inherited.extend(
				ChildProcess::new("")
					.without_launch_env()
					.inherited_envs()
					.into_iter()
					.map(|(key, _)| key),
			);
		}
		for key in inherited {
			if let Ok(value) = env_ext::var(&key) {
				self.environment.envs.entry(key).or_insert(value.into());
			}
		}
		self
	}

	/// The environment's name.
	pub fn name(&self) -> &str { &self.environment.name }

	/// Refuses a closed environment whose declarations reach any host,
	/// naming each. An open one reaches them, and one behind the gateway
	/// reaches what the gateway enforces, which is this declaration.
	pub fn refuse_unreachable_hosts(&self) -> Result {
		match (&self.environment.network, &self.hosts) {
			(Network::Closed, Some(hosts)) => AllowedHosts::default()
				.with_ports(AllowedPorts(Vec::new()))
				.refuse_beyond(hosts)
				.map_err(|err| {
					bevyhow!("environment {} is closed, yet {err}", self.name())
				}),
			_ => Ok(()),
		}
	}

	/// Every tool its fragments name.
	pub fn tools(&self) -> impl Iterator<Item = &Tool> {
		self.fragments
			.iter()
			.flat_map(|fragment| fragment.tools.iter())
	}

	/// Every device its fragments pass in.
	pub fn devices(&self) -> impl Iterator<Item = &AbsPath> {
		self.fragments
			.iter()
			.flat_map(|fragment| fragment.devices.iter())
	}

	/// The image recipe its fragments compose, `None` when none names one.
	pub fn containerfile(&self) -> Option<String> {
		Fragment::compose(&self.fragments)
	}

	/// The image tag a built engine runs, see [`Fragment::image_tag`].
	pub fn image_tag(&self) -> String {
		Fragment::image_tag(self.name(), &self.fragments)
	}

	/// The variables a process inside starts with, each over the last: the
	/// machine's it inherits, its own, its paths, `HOME`, then the process's.
	pub fn process_envs(
		&self,
		process: &ChildProcess,
	) -> Vec<(SmolStr, SmolStr)> {
		let environment = &self.environment;
		let mut envs = environment
			.inherit
			.iter()
			.filter_map(|key| {
				env_ext::var(key).ok().map(|value| (key.clone(), value))
			})
			.chain(environment.envs.clone())
			.chain(
				environment
					.env_paths
					.iter()
					.map(|(key, path)| (key.clone(), path.to_string().into())),
			)
			.chain(core::iter::once((
				"HOME".into(),
				environment.home.to_string().into(),
			)))
			.chain(process.envs().iter().cloned())
			.collect::<Vec<_>>();
		// the last of each key holds, as a shell's `env` would set them
		let mut seen = HashSet::<SmolStr>::default();
		envs.reverse();
		envs.retain(|(key, _)| seen.insert(key.clone()));
		envs.reverse();
		envs
	}

	/// The value a process inside sees for `key`, see
	/// [`process_envs`](Self::process_envs).
	pub fn process_env(
		&self,
		process: &ChildProcess,
		key: &str,
	) -> Option<SmolStr> {
		self.process_envs(process)
			.into_iter()
			.find(|(existing, _)| existing == key)
			.map(|(_, value)| value)
	}

	/// The directory a process starts in: its own, else the home.
	pub fn process_cwd(&self, process: &ChildProcess) -> AbsPath {
		process
			.cwd()
			.clone()
			.unwrap_or(self.environment.home.clone())
	}
}
