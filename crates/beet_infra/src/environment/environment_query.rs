use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// Resolves the environment an entity runs in: the nearest [`Environment`]
/// at or above it, the [`Fragment`]s beneath that environment, the hosts it
/// and everything inside it declare ([`AllowedHostsQuery`]), its
/// [`ImageBuildDir`], and the [`EnvironmentEngine`] at or above it.
#[derive(SystemParam)]
pub struct EnvironmentQuery<'w, 's> {
	environments: AncestorQuery<'w, 's, (Entity, &'static Environment)>,
	engines: AncestorQuery<'w, 's, &'static EnvironmentEngine>,
	children: Query<'w, 's, &'static Children>,
	fragments: Query<'w, 's, &'static Fragment>,
	nested: Query<'w, 's, (), With<Environment>>,
	build_dirs: Query<'w, 's, &'static ImageBuildDir>,
	hosts: AllowedHostsQuery<'w, 's>,
}

impl EnvironmentQuery<'_, '_> {
	/// The environment `entity` runs in, with every fragment beneath it.
	pub fn spec(&self, entity: Entity) -> Result<EnvironmentSpec> {
		let (root, environment) = self
			.environments
			.get(entity)
			.map_err(|_| bevyhow!("{entity} is in no environment"))?;
		let mut fragments = Vec::new();
		self.collect(root, &mut fragments);
		let mut environment = environment.clone();
		if let Ok(build_dir) = self.build_dirs.get(root) {
			environment.env_paths.insert(
				"CARGO_BUILD_BUILD_DIR".into(),
				build_dir.path(&fragments),
			);
		}
		EnvironmentSpec {
			environment,
			fragments,
			hosts: self.hosts.reached_by(root),
		}
		.xok()
	}

	/// The environment `entity` runs in and the engine that runs it.
	pub fn resolve(
		&self,
		entity: Entity,
	) -> Result<(EnvironmentSpec, EnvironmentEngine)> {
		let spec = self.spec(entity)?;
		let engine = self.engines.get(entity).map_err(|_| {
			bevyhow!("environment {} has no engine", spec.name())
		})?;
		(spec, engine.clone()).xok()
	}

	/// The fragments beneath `entity` in authored order, never descending
	/// into an environment nested inside it, which includes its own.
	fn collect(&self, entity: Entity, fragments: &mut Vec<Fragment>) {
		let Ok(children) = self.children.get(entity) else {
			return;
		};
		for child in children
			.iter()
			.filter(|child| !self.nested.contains(*child))
		{
			if let Ok(fragment) = self.fragments.get(child) {
				fragments.push(fragment.clone());
			}
			self.collect(child, fragments);
		}
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	/// An environment includes the fragments beneath it in authored order,
	/// and a nested environment keeps its own.
	#[beet_core::test]
	fn folds_the_fragments_beneath() {
		let mut world = InfraPlugin::world();
		let root = world
			.spawn((
				Environment::new("outer", AbsPath::new_unchecked("/tmp")),
				DirectEngine,
				children![
					Fragment::rust(),
					Fragment::infra(),
					(
						Environment::new(
							"inner",
							AbsPath::new_unchecked("/tmp")
						),
						children![Fragment::gateway()]
					)
				],
			))
			.id();
		let (spec, engine) = world
			.with_state::<EnvironmentQuery, _>(|query| query.resolve(root))
			.unwrap();
		engine.id().xpect_eq("direct");
		spec.fragments
			.iter()
			.map(|fragment| fragment.name.as_str())
			.collect::<Vec<_>>()
			.xpect_eq(vec!["rust", "infra"]);
		spec.containerfile()
			.unwrap()
			.xpect_contains("rustup")
			.xpect_contains("tofu");
	}

	/// An environment authors from markup, every path as any path is, and
	/// an image's build directory joins its variables.
	#[beet_core::test]
	fn authors_from_markup() {
		use beet_scene::prelude::*;
		let mut world =
			(AsyncPlugin, ScenePlugin, RecordPlugin, InfraPlugin).into_world();
		BsxParser::spawn(
			&mut world,
			r#"<Environment name="container" home="../home" network=Open
				shares=[{path:"/srv", writable:true}]
				masks=["/etc/ssh/ssh_config.d"]
				inherit=["USER"]
				envs={CARGO_BUILD_JOBS:"4"}
				env_paths={RUSTUP_HOME:"~/.rustup"}
				memory_mib=512
				{(PodmanEngine, ImageBuildDir{root:"/srv/build"})}>
				<RustFragment/>
				<InfraFragment/>
			</Environment>"#,
		)
		.unwrap();
		world.flush();
		let root = world
			.query_filtered::<Entity, With<Environment>>()
			.single(&world)
			.unwrap();
		let (spec, engine) = world
			.with_state::<EnvironmentQuery, _>(|query| query.resolve(root))
			.unwrap();
		engine.id().xpect_eq("container");
		let environment = &spec.environment;
		environment
			.home
			.xpect_eq(AbsPath::workspace_root().join("../home"));
		environment.shares[0]
			.path
			.xpect_eq(AbsPath::new_unchecked("/srv"));
		environment.shares[0].writable.xpect_true();
		environment.memory_mib.xpect_eq(Some(512));
		matches!(environment.network, Network::Open).xpect_true();
		let process = ChildProcess::new("true");
		spec.process_env(&process, "CARGO_BUILD_JOBS")
			.xpect_eq(Some("4".into()));
		spec.process_env(&process, "RUSTUP_HOME").xpect_eq(Some(
			AbsPath::new(fs_ext::home_dir().unwrap())
				.unwrap()
				.join(".rustup")
				.to_string()
				.into(),
		));
		spec.process_env(&process, "CARGO_BUILD_BUILD_DIR")
			.xpect_eq(Some(
				format!("/srv/build-{}", Fragment::digest(&spec.fragments))
					.into(),
			));
		spec.fragments.len().xpect_eq(2);
	}

	/// A closed environment is refused where something inside it declares a
	/// host, naming each, and an open one reaches them.
	#[beet_core::test]
	fn a_closed_environment_reaches_no_declared_host() {
		let mut world = InfraPlugin::world();
		let spawn = |world: &mut World, network: Network| {
			world
				.spawn((
					Environment::new("frame", AbsPath::new_unchecked("/tmp"))
						.with_network(network),
					children![(Fragment::rust(), children![
						AllowedHosts::new([HostPattern::new("example.org")])
					])],
				))
				.id()
		};
		let closed = spawn(&mut world, Network::Closed);
		let open = spawn(&mut world, Network::Open);
		let (closed, open) = world.with_state::<EnvironmentQuery, _>(|query| {
			(query.spec(closed).unwrap(), query.spec(open).unwrap())
		});
		closed
			.refuse_unreachable_hosts()
			.unwrap_err()
			.to_string()
			.xpect_contains(
				"environment frame is closed, yet reaches hosts its gateway refuses: example.org",
			);
		open.refuse_unreachable_hosts().xpect_ok();
	}
}
