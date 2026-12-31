//! [`GroupView`], what every control of a group is: read as the runtime's
//! user, drawn in place, and read again as another signs in.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_scene::prelude::*;

/// The root of a control showing something of a group as the runtime's user
/// reads it, its own children what it last read.
pub(crate) trait GroupView:
	Component<Mutability = bevy::ecs::component::Mutable> + Clone
{
	/// What it reads.
	type Shown: 'static + Send;

	/// What a visitor signs in for, `None` where it reads signed out too.
	fn signed_out(&self) -> Option<&'static str>;

	/// Read it on `view`.
	async fn read(self, view: &AsyncEntity) -> Result<Self::Shown>;

	/// Draw `shown` beneath `view`, whose last was cleared.
	fn draw(self, world: &mut World, view: Entity, shown: Self::Shown);

	/// The class each control of a group carries, beside its own.
	const CLASS: ClassName = ClassName::new_static("group-control");

	/// Who `view` is shown to, `None` where they are signed out.
	fn user(world: &mut World, view: Entity) -> Option<Did> {
		world.with_state::<AncestorQuery<&UserAccount>, _>(|users| {
			users.get(view).ok()?.did.clone()
		})
	}

	/// The group a control on `view` is of: the one `named`, else the account
	/// its package is of.
	///
	/// ## Errors
	/// Errors where neither says.
	async fn group(view: &AsyncEntity, named: Option<Did>) -> Result<Did> {
		if let Some(group) = named {
			return group.xok();
		}
		view.with_state::<PackageSpaceQuery, _>(|view, spaces| {
			spaces.authority(view).ok().flatten()
		})
		.await?
		.ok_or_else(|| {
			bevyhow!(
				"name the `group`: nothing here says whose package this is"
			)
		})
	}

	/// The words of `values`' field `name`, `None` where it says none.
	fn said(values: &Value, name: &str) -> Option<SmolStr> {
		values[name]
			.as_str()
			.ok()
			.map(str::trim)
			.filter(|words| !words.is_empty())
			.map(SmolStr::from)
	}

	/// Do `task` on the control a button sits in as it is pressed.
	fn on_press<Task, Fut>(task: Task) -> OnSpawn
	where
		Task: 'static + Send + Sync + Clone + Fn(AsyncEntity) -> Fut,
		Fut: 'static + Future<Output = Result>,
	{
		OnSpawn::observe(
			move |ev: On<PointerUp>,
			      views: AncestorQuery<Entity, With<Self>>,
			      mut commands: Commands|
			      -> Result {
				let view = views.get(ev.event_target())?;
				GroupRefusal::attempt(&mut commands, view, task.clone());
				OK
			},
		)
	}

	/// Do `task` on the control a form sits in with what it holds as it is
	/// sent.
	fn on_submit<Task, Fut>(task: Task) -> OnSpawn
	where
		Task: 'static + Send + Sync + Clone + Fn(AsyncEntity, Value) -> Fut,
		Fut: 'static + Future<Output = Result>,
	{
		OnSpawn::observe(
			move |ev: On<Submit>,
			      views: AncestorQuery<Entity, With<Self>>,
			      mut commands: Commands|
			      -> Result {
				let view = views.get(ev.form)?;
				let (task, values) = (task.clone(), ev.values.clone());
				GroupRefusal::attempt(&mut commands, view, move |view| {
					task(view, values)
				});
				OK
			},
		)
	}

	/// Keep each one what its user reads.
	fn install(app: &mut App) {
		app.add_observer(Self::placed)
			.add_observer(Self::user_changed);
	}

	/// Observer: read a control as it is placed.
	fn placed(ev: On<Insert<Self>>, mut commands: Commands) {
		let view = ev.event_target();
		commands.queue(move |world: &mut World| Self::refresh(world, view));
	}

	/// Observer: read each control shown to a user again as another signs in,
	/// or they sign out.
	fn user_changed(
		ev: On<UserAccountChanged>,
		views: Query<Entity, With<Self>>,
		users: AncestorQuery,
		mut commands: Commands,
	) {
		for view in views
			.iter()
			.filter(|view| users.lineage(*view).contains(&ev.entity))
		{
			commands.queue(move |world: &mut World| Self::refresh(world, view));
		}
	}

	/// Read `view` and draw it.
	fn refresh(world: &mut World, view: Entity) {
		// a prefab is what a page is built from, never shown
		if world.get_entity(view).is_err() || Prefab::holds(world, view) {
			return;
		}
		let is_signed_in = Self::user(world, view).is_some();
		let Ok(mut entity) = world.get_entity_mut(view) else {
			return;
		};
		let Some(control) = entity.get::<Self>().cloned() else {
			return;
		};
		let reads = entity.get::<GroupReads>().map_or(1, |reads| reads.0 + 1);
		entity.insert(GroupReads(reads));
		entity.run_async_local(async move |view: AsyncEntity| -> Result {
			let shown = match control.signed_out() {
				Some(_) if !is_signed_in => None,
				_ => Some(control.clone().read(&view).await),
			};
			view.with(move |mut entity: EntityWorldMut| {
				if entity.get::<GroupReads>() != Some(&GroupReads(reads)) {
					return;
				}
				entity.despawn_children();
				let view = entity.id();
				entity.world_scope(|world| match shown {
					Some(Ok(shown)) => control.draw(world, view, shown),
					Some(Err(err)) => GroupRefusal::draw(world, view, &err),
					None => {
						let words = control.signed_out().unwrap_or_default();
						world.spawn((ChildOf(view), rsx! { <p>{words}</p> }));
					}
				});
			})
			.await
		});
	}
}

/// How many reads of a [`GroupView`] began, so one overtaken by another
/// draws nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Component)]
pub(crate) struct GroupReads(usize);

/// A line of a group control saying why the last thing asked was refused.
#[derive(Debug, Clone, Copy, Component)]
pub(crate) struct GroupRefusal;

impl GroupRefusal {
	/// Say why, beneath what `view` shows, in the refusal's own words
	/// ([`PdsRefusal::words`]).
	pub(crate) fn draw(world: &mut World, view: Entity, err: &BevyError) {
		let err = PdsRefusal::words(err);
		world.spawn((ChildOf(view), Self, rsx! {
			<p role="alert">{err}</p>
		}));
	}

	/// Do `task` on `view`, a refusal said there in place of the last.
	pub(crate) fn attempt<Task, Fut>(
		commands: &mut Commands,
		view: Entity,
		task: Task,
	) where
		Task: 'static + Send + FnOnce(AsyncEntity) -> Fut,
		Fut: 'static + Future<Output = Result>,
	{
		commands.queue(move |world: &mut World| {
			let refusals = world
				.query_filtered_once::<(Entity, &ChildOf), With<Self>>()
				.into_iter()
				.filter(|(_, parent)| parent.parent() == view)
				.map(|(refusal, _)| refusal)
				.collect::<Vec<_>>();
			for refusal in refusals {
				world.entity_mut(refusal).despawn();
			}
			let Ok(mut entity) = world.get_entity_mut(view) else {
				return;
			};
			entity.run_async_local(async move |view: AsyncEntity| -> Result {
				if let Err(err) = task(view.clone()).await {
					view.with(move |mut entity: EntityWorldMut| {
						let view = entity.id();
						entity
							.world_scope(|world| Self::draw(world, view, &err));
					})
					.await?;
				}
				OK
			});
		});
	}
}

/// What a test of a group's controls does as their user.
#[cfg(test)]
pub(super) mod test_ext {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	/// A world drawing a group's controls, its groups answered by the test.
	pub(crate) fn group_world() -> World {
		(
			AsyncPlugin,
			TemplatePlugin,
			RecordPlugin,
			BsxDefaultsPlugin,
			FormPlugin,
		)
			.into_world()
	}

	/// Sign in as `did`.
	pub(crate) async fn sign_in(world: &mut World, did: &Did) {
		world.global_mut().insert(UserAccount {
			did: Some(did.clone()),
			..default()
		});
		world
			.global_mut()
			.trigger(|entity| UserAccountChanged { entity });
		AsyncRunner::settle_async_tasks(world).await;
	}

	/// What `root` shows, as a page.
	pub(crate) fn text(world: &mut World, root: Entity) -> String {
		HtmlRenderer::new()
			.render(&mut RenderContext::new(
				world,
				root,
				&RequestParts::default(),
			))
			.unwrap()
			.to_string()
	}

	/// Press the first button saying `words`, whether or not it is drawn
	/// open.
	pub(crate) async fn press(world: &mut World, words: &str) {
		let button = world
			.query_once::<(&Value, &ChildOf)>()
			.into_iter()
			.find(|(value, _)| **value == Value::str(words))
			.unwrap()
			.1
			.parent();
		world.entity_mut(button).trigger(PointerUp::new(button));
		AsyncRunner::settle_async_tasks(world).await;
	}

	/// Send the first form, holding `values`.
	pub(crate) async fn submit(world: &mut World, values: Value) {
		let form = world
			.query_once::<(Entity, &Element)>()
			.into_iter()
			.find(|(_, element)| element.tag() == "form")
			.unwrap()
			.0;
		world
			.entity_mut(form)
			.trigger(|form| Submit { form, values });
		AsyncRunner::settle_async_tasks(world).await;
	}
}
