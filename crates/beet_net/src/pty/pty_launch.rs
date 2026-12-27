//! [`PtyLaunch`], how to start a PTY session's program from another process.
use super::PtyLauncher;
use super::PtyProcess;
use beet_core::prelude::*;
use bevy::ecs::reflect::ReflectComponent;
use bevy::reflect::TypeRegistry;

/// A program to start on a terminal, as another process of this machine may
/// start it: everything it would have had of the process asking.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PtyLaunch {
	/// The program, a bare name looked for on the `PATH` it is given.
	pub command: SmolStr,
	/// What it is given.
	pub args: Vec<SmolStr>,
	/// Where it starts, `None` for wherever its [`place`](Self::place) starts
	/// one.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub cwd: Option<AbsPath>,
	/// The variables it is given: on the machine as it is all it has, the
	/// process starting it adding none of its own, and in a
	/// [`place`](Self::place) those set beside what the place gives.
	pub envs: Vec<(SmolStr, SmolStr)>,
	/// Its terminal's size.
	pub size: PtySize,
	/// Where it runs, a component making the entity it is on one whose
	/// [`PtyLauncher`] starts programs there, `None` for the machine as it is.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub place: Option<DescribedComponent>,
}

/// A reflected component of one process, as another of the same machine may put
/// it on an entity of its own.
#[derive(Debug, Clone, PartialEq, Reflect, Serialize, Deserialize)]
pub struct DescribedComponent {
	/// Its type.
	pub name: ReflectName,
	/// Its value.
	pub value: Value,
}

impl DescribedComponent {
	/// `component`, described.
	///
	/// ## Errors
	/// Errors where it has no serialized form.
	pub fn new<T: Reflect + TypePath + Component>(
		component: &T,
		registry: &TypeRegistry,
	) -> Result<Self> {
		let name = ReflectName::of::<T>();
		let value = reflect_value_ext::reflect_to_value(
			component.as_partial_reflect(),
			registry,
		)
		.ok_or_else(|| bevyhow!("`{}` cannot be described", name.as_str()))?;
		Self { name, value }.xok()
	}

	/// Puts it on `entity`.
	///
	/// ## Errors
	/// Errors where this runtime has no such component, ie one of a build
	/// without the feature the other has.
	pub fn insert(&self, entity: &mut EntityWorldMut) -> Result {
		let name = self.name.as_str();
		let registry = entity.world().resource::<AppTypeRegistry>().clone();
		let registry = registry.read();
		let registration = self
			.name
			.registration(&registry)
			.ok_or_else(|| bevyhow!("no `{name}` is known here"))?;
		let component = registration
			.data::<ReflectComponent>()
			.ok_or_else(|| bevyhow!("`{name}` is no component"))?;
		let value = reflect_value_ext::value_to_reflect(
			&self.value,
			Some(registration.type_id()),
			&registry,
		)?
		.ok_or_else(|| bevyhow!("`{name}` is of another version here"))?;
		component.insert(entity, value.as_ref(), &registry);
		OK
	}
}

impl PtyLaunch {
	/// How the launcher nearest above `entity` would start `process`, for
	/// another process to do so.
	///
	/// ## Errors
	/// Errors where that launcher is one only this process has
	/// ([`PtyLauncher::described_by`]).
	pub async fn describe(
		entity: &AsyncEntity,
		process: &ChildProcess,
		size: PtySize,
	) -> Result<Self> {
		let place = PtyLauncher::describe(entity).await?;
		// a place says itself what it lets in of this process's own
		let mut envs = match place {
			Some(_) => default(),
			None => process
				.inherited_envs()
				.into_iter()
				.collect::<HashMap<_, _>>(),
		};
		envs.extend(process.envs().iter().cloned());
		let mut envs = envs.into_iter().collect::<Vec<_>>();
		envs.sort();
		Self {
			command: process.command().clone(),
			args: process.args().clone(),
			cwd: match (process.cwd(), &place) {
				(Some(cwd), _) => Some(cwd.clone()),
				(None, Some(_)) => None,
				(None, None) => Some(AbsPath::new(".")?),
			},
			envs,
			size,
			place,
		}
		.xok()
	}

	/// Start it here.
	pub async fn start(&self, world: &AsyncWorld) -> Result<PtyProcess> {
		let process = ChildProcess::new(self.command.clone())
			.with_args(self.args.iter().cloned())
			// what this process holds of its own is no part of what was asked
			.with_only_envs(self.envs.iter().cloned());
		let process = match &self.cwd {
			Some(cwd) => process.with_cwd(cwd.clone()),
			None => process,
		};
		let place = self.place.clone();
		let entity = world
			.with(move |world: &mut World| -> Result<Entity> {
				let mut entity = world.spawn_empty();
				let placed =
					place.map(|place| place.insert(&mut entity)).transpose();
				let id = entity.id();
				if let Err(err) = placed {
					entity.despawn();
					return Err(err);
				}
				id.xok()
			})
			.await?;
		let entity = world.entity(entity);
		let started = PtyLauncher::launch(&entity, process, self.size).await;
		entity.despawn().await.ok();
		started
	}
}
