//! [`InsertInstance`], an action inserting an instance of a document under its entity.
use crate::prelude::*;
use beet_action::prelude::*;

/// An action inserting an [`Instance`] of `document` as the last child of its
/// entity, passing once the instance has built, so a [`Tween`] after it
/// finds the instance's entities. Its entity is the one [`ActionOf`]
/// relates it to, else its tree's agent ([`AgentQuery`]), as a tween's is.
///
/// ```bsx
/// <InsertInstance document="Seed.bsx" props={{ripe: true}} {ActionOf($entity:logo)}/>
/// ```
///
/// The instance is keyed beside its entity in the scene that keys both it
/// and the action, by [`ScenePatch::spawn_key`], so each insert of a run has
/// a place and two bakes of one document key alike: the third insert of a
/// loop is `logo/~<the action's id>.2`, and an entity its document builds is
/// entered through it, `logo/~<id>.2>bottom`. A bake records each as an
/// insert of that one entity holding its [`Instance`], its document's scene
/// kept beside the timeline to sample it over, and calls the instance's own
/// [`RunOnReady`] entities as it inserts it, as a live run runs them on its
/// ready, the timeline ending once they end too. Loading the document is work
/// that settles, so a bake allows it.
///
/// ## Errors
/// Fails its call where the instance cannot build, naming the document.
#[action]
#[derive(Debug, Clone, Component, Reflect)]
#[reflect(Component, Default)]
pub async fn InsertInstance(
	/// The document an instance of is inserted.
	#[field(required)]
	document: DocPath,
	/// The props the instance passes, as an [`Instance`] takes them.
	#[field]
	props: Option<Value>,
	cx: ActionContext,
) -> Result<Outcome> {
	let action = cx.caller.id();
	let world = cx.world();
	let label = document.to_string();
	let instance = Instance { document, props };
	let inserted = world
		.with(move |world: &mut World| {
			InsertInstance::insert(world, action, instance)
		})
		.await?;
	// built once it activated and nothing it loads is pending
	while !world
		.with(move |world: &mut World| InsertInstance::built(world, inserted))
		.await
		.map_err(|err| bevyhow!("the instance of `{label}` {err}"))?
	{
		time_ext::sleep_millis(1).await;
	}
	world
		.with(move |world: &mut World| {
			InsertInstance::record(world, action, inserted)
		})
		.await?;
	Outcome::PASS.xok()
}

/// How many times an [`InsertInstance`] has inserted, the count its next key
/// takes.
#[derive(Debug, Default, Clone, Copy, Component)]
#[component(storage = "SparseSet", clone_behavior = Ignore)]
struct InstanceInserts(u32);

impl InsertInstance {
	/// Inserts an instance of `document` passing nothing.
	pub fn new(document: impl Into<DocPath>) -> Self {
		Self {
			document: Some(document.into()),
			props: None,
		}
	}

	/// Registers inserts.
	pub(crate) fn register(app: &mut App) { app.register_type::<Self>(); }

	/// Inserts `instance` as the last child of the agent of `action`, keyed
	/// beside it where the scene keying it keys `action` too, recording the
	/// insert where the player at the action's clock records.
	fn insert(
		world: &mut World,
		action: Entity,
		instance: Instance,
	) -> Result<Entity> {
		let agent =
			world.with_state::<AgentQuery, _>(|agents| agents.entity(action));
		let after = Self::last_keyed_child(world, agent);
		let components = EntityBody::default().with_typed(&instance)?;
		let inserted = world.spawn(ChildOf(agent)).id();
		if let (Some((site, parent)), Some((_, action_key))) = (
			SceneTarget::keyed_at(world, agent),
			SceneTarget::keyed_at(world, action),
		) {
			let mut entity = world.entity_mut(action);
			let mut inserts = entity.entry::<InstanceInserts>().or_default();
			let mut inserts = inserts.get_mut();
			let count = inserts.0;
			inserts.0 += 1;
			let key = ScenePatch::spawn_key(&parent, &action_key, count);
			SceneTarget::insert_key(world, site, &key, inserted)?;
		}
		let clock =
			world.with_state::<ClockQuery, _>(|clocks| clocks.clock(action))?;
		if TimelinePlayer::records(world, clock) {
			let edit = TimelinePlayer::place(world, clock, action, inserted)
				.map(|target| TimelineEdit::Patch {
					target,
					op: PatchOp::Insert { after, components },
				});
			TimelinePlayer::record(world, clock, edit);
		}
		world.entity_mut(inserted).insert(instance);
		world.flush();
		inserted.xok()
	}

	/// The key of the last child of `agent` that the scene keying `agent`
	/// keys, the sibling an insert follows, `None` where it has none.
	fn last_keyed_child(world: &World, agent: Entity) -> Option<EntityKey> {
		let (site, _) = SceneTarget::keyed_at(world, agent)?;
		world
			.get::<Children>(agent)?
			.iter()
			.rev()
			.find_map(|child| {
				SceneTarget::keyed_at(world, child)
					.filter(|(scene, _)| *scene == site)
					.map(|(_, key)| key)
			})
	}

	/// Whether the instance at `inserted` has built: activated, nothing it
	/// loads still pending.
	///
	/// # Errors
	/// Errors where it was removed or failed to build.
	fn built(world: &mut World, inserted: Entity) -> Result<bool> {
		world.flush();
		let Ok(entity) = world.get_entity(inserted) else {
			bevybail!("was removed before it built");
		};
		if let Some(err) = entity.get::<TemplateError>() {
			bevybail!("did not build: {}", err.error);
		}
		let pending = entity
			.get::<TemplatePending>()
			.is_some_and(|pending| !pending.is_empty());
		(entity.contains::<Activation>() && !pending).xok()
	}

	/// Where the player at the clock of `action` records, holds the scenes
	/// the instance at `inserted` was built from, so its timeline is sampled
	/// over them whether or not the run keeps it, and calls its
	/// [`RunOnReady`] entities.
	fn record(world: &mut World, action: Entity, inserted: Entity) -> Result {
		let clock =
			world.with_state::<ClockQuery, _>(|clocks| clocks.clock(action))?;
		if !TimelinePlayer::records(world, clock) {
			return Ok(());
		}
		let document = world
			.get::<Activation>(inserted)
			.map(|activation| activation.instance.document.clone())
			.ok_or_else(|| {
				bevyhow!("the instance inserted at {inserted} is not built")
			})?;
		let bodies = TimelineSampler::bodies(world, inserted)?;
		TimelinePlayer::record_bodies(world, clock, document, bodies);
		let runs = TimelineBaker::ready_runs(world, inserted);
		TimelinePlayer::call_ready(world, clock, runs);
		Ok(())
	}
}
