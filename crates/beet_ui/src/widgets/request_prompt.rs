//! [`RequestPrompt`]: the box a runtime asks its user in, over the page.
use super::toast::overlay_style;
use crate::prelude::*;
use crate::style::Length;
use beet_core::prelude::*;
use beet_scene::prelude::*;
use core::marker::PhantomData;

/// The prompt a `Request` is answered by, over the page on every surface its
/// runtime shows, a terminal following each button as any link: what it asks,
/// and a button for each answer ([`UserRequest`]). Gone once the request is.
///
/// The runtime's own, drawn by no page, since what it asks about is the user's
/// and not the package's.
#[derive(Debug, Component)]
pub struct RequestPrompt<Request: UserRequest> {
	/// The entity carrying the request.
	pub asking: Entity,
	/// The request's type.
	_marker: PhantomData<fn() -> Request>,
}

impl<Request: UserRequest> RequestPrompt<Request> {
	/// Observer: draw a prompt on every surface shown as a request lands.
	fn requested(
		ev: On<Insert<Request>>,
		surfaces: Query<Entity, With<SurfaceRefs>>,
		mut commands: Commands,
	) {
		for surface in surfaces.iter() {
			Self::draw(&mut commands, surface, ev.event_target());
		}
	}

	/// Observer: draw each request waiting on a surface as its page is bound.
	fn surface_bound(
		ev: On<Insert<SurfaceRefs>>,
		requests: Query<Entity, With<Request>>,
		mut commands: Commands,
	) {
		for asking in requests.iter() {
			Self::draw(&mut commands, ev.event_target(), asking);
		}
	}

	/// Draw the request on `asking` on `surface`, once.
	fn draw(commands: &mut Commands, surface: Entity, asking: Entity) {
		commands.queue(move |world: &mut World| {
			let is_drawn = world
				.query_once::<(&Self, &ChildOf)>()
				.into_iter()
				.any(|(prompt, parent)| {
					prompt.asking == asking && parent.parent() == surface
				});
			if is_drawn || world.get_entity(surface).is_err() {
				return;
			}
			let Some(summary) = world
				.get_entity(asking)
				.ok()
				.and_then(|entity| entity.get::<Request>())
				.map(UserRequest::summary)
			else {
				return;
			};
			world.spawn((
				ChildOf(surface),
				Self {
					asking,
					_marker: PhantomData,
				},
				overlay_style((
					crate::style::properties::InsetLeft,
					Length::Rem(1.),
				)),
				rsx! {
					<div role="alertdialog" {Classes::new([ClassName::new_static(Request::CLASS)])}>
						<p>{summary}</p>
						<button type="button" {OnSpawn::observe(Self::agree)}>{Request::AGREE}</button>
						" "<button type="button" {OnSpawn::observe(Self::decline)}>{Request::DECLINE}</button>
					</div>
				},
			));
		});
	}

	/// Observer: despawn each prompt of a request that was answered.
	fn erase(
		ev: On<Remove<Request>>,
		prompts: Query<(Entity, &Self)>,
		mut commands: Commands,
	) {
		for (entity, _) in prompts
			.iter()
			.filter(|(_, prompt)| prompt.asking == ev.event_target())
		{
			commands.entity(entity).try_despawn();
		}
	}

	/// The user agreed.
	fn agree(
		ev: On<PointerUp>,
		prompts: AncestorQuery<&'static Self>,
		mut commands: Commands,
	) {
		if let Ok(prompt) = prompts.get(ev.event_target()) {
			Request::agree(&mut commands.entity(prompt.asking));
		}
	}

	/// The user declined.
	fn decline(
		ev: On<PointerUp>,
		prompts: AncestorQuery<&'static Self>,
		mut commands: Commands,
	) {
		if let Ok(prompt) = prompts.get(ev.event_target()) {
			Request::decline(&mut commands.entity(prompt.asking));
		}
	}
}

/// Draws a [`RequestPrompt`] wherever a `Request` waits.
#[derive(Debug, Clone, Copy)]
pub struct RequestPromptPlugin<Request>(PhantomData<fn() -> Request>);

impl<Request> Default for RequestPromptPlugin<Request> {
	fn default() -> Self { Self(PhantomData) }
}

impl<Request: UserRequest> Plugin for RequestPromptPlugin<Request> {
	fn build(&self, app: &mut App) {
		app.add_observer(RequestPrompt::<Request>::requested)
			.add_observer(RequestPrompt::<Request>::surface_bound)
			.add_observer(RequestPrompt::<Request>::erase);
	}
}

#[cfg(all(test, feature = "records"))]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;
	use beet_scene::prelude::*;

	fn address(address: &str) -> PackageAddress {
		PackageAddress::parse(address).unwrap()
	}

	/// The prompt is drawn on a surface shown before the request and on one
	/// shown after, Not now drops it from both and writes nothing, and Take it
	/// along carries.
	#[beet_core::test]
	async fn asks_on_every_surface() {
		let mut world = (
			AsyncPlugin,
			TemplatePlugin,
			ScenePlugin,
			RecordPlugin,
			SceneStorePlugin,
			RequestPromptPlugin::<MoveRequest>::default(),
		)
			.into_world();
		let from = address("@did:web:ada.example/site");
		let to = address("@did:web:garden.example/site");
		let home = TableStore::new(InMemoryTableStore::new());
		let authorizations = Authorizations::new(home.clone());
		authorizations
			.authorize(&from, &[Permission::new(
				&Nsid::parse("com.example.theme").unwrap(),
				CollectionSource::Home,
				&[PermissionAction::Read],
			)
			.unwrap()])
			.await
			.unwrap();
		let request = MoveRequest::new(
			from.clone(),
			to.clone(),
			SpaceMove::new(vec![from.clone()], UpstreamRecord::new(to.clone()))
				.with_home(home.clone()),
		);
		let show = |world: &mut World| {
			let surface = world.spawn_empty().id();
			world.spawn(SurfaceRef(surface));
			surface
		};
		let prompts = |world: &mut World| {
			world.query_once::<&RequestPrompt<MoveRequest>>().len()
		};
		let press = |world: &mut World, words: &str| {
			let button = world
				.query_once::<(&Value, &ChildOf)>()
				.into_iter()
				.find(|(value, _)| **value == Value::str(words))
				.unwrap()
				.1
				.parent();
			world.entity_mut(button).trigger(PointerUp::new(button));
			world.flush();
		};

		show(&mut world);
		let root = world.spawn(request.clone()).id();
		world.flush();
		prompts(&mut world).xpect_eq(1);
		show(&mut world);
		world.flush();
		prompts(&mut world).xpect_eq(2);
		press(&mut world, "Not now");
		prompts(&mut world).xpect_eq(0);
		authorizations.get(&to).await.unwrap().xpect_none();

		world.entity_mut(root).insert(request);
		world.flush();
		press(&mut world, "Take it along");
		AsyncRunner::settle_async_tasks(&mut world).await;
		prompts(&mut world).xpect_eq(0);
		authorizations.get(&to).await.unwrap().xpect_some();
	}
}
