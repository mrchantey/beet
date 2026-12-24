//! [`MovePrompt`]: the box asking the user of a package that went to another
//! account whether what they keep for it goes too.
use super::toast::overlay_style;
use crate::prelude::*;
use crate::style::Length;
use beet_core::prelude::*;
use beet_scene::prelude::*;

/// The prompt a [`MoveRequest`] is answered by, over the page on every surface
/// its runtime shows, a terminal following each button as any link: where the
/// package went, and Take it along or Not now. The first is a [`CarrySpace`],
/// the second drops the request and writes nothing, so the next visit asks
/// again.
///
/// The runtime's own, drawn by no page, since the package is what is asked
/// about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Component)]
pub struct MovePrompt {
	/// The launch's root, carrying the request.
	pub root: Entity,
}

impl MovePrompt {
	/// The class the prompt carries.
	pub const CLASS: ClassName = ClassName::new_static("move-prompt");

	/// Observer: draw a prompt on every surface shown as a request lands.
	fn requested(
		ev: On<Insert<MoveRequest>>,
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
		requests: Query<Entity, With<MoveRequest>>,
		mut commands: Commands,
	) {
		for root in requests.iter() {
			Self::draw(&mut commands, ev.event_target(), root);
		}
	}

	/// Draw the request on `root` on `surface`, once.
	fn draw(commands: &mut Commands, surface: Entity, root: Entity) {
		commands.queue(move |world: &mut World| {
			let is_drawn = world
				.query_once::<(&MovePrompt, &ChildOf)>()
				.into_iter()
				.any(|(prompt, parent)| {
					prompt.root == root && parent.parent() == surface
				});
			if is_drawn || world.get_entity(surface).is_err() {
				return;
			}
			let Some(summary) =
				world.get::<MoveRequest>(root).map(MoveRequest::summary)
			else {
				return;
			};
			world.spawn((
				ChildOf(surface),
				Self { root },
				overlay_style((
					crate::style::properties::InsetLeft,
					Length::Rem(1.),
				)),
				rsx! {
					<div role="alertdialog" {Classes::new([Self::CLASS])}>
						<p>{summary}</p>
						<button type="button" {OnSpawn::observe(Self::carry)}>"Take it along"</button>
						" "<button type="button" {OnSpawn::observe(Self::not_now)}>"Not now"</button>
					</div>
				},
			));
		});
	}

	/// Observer: despawn each prompt of a request that was answered.
	fn erase(
		ev: On<Remove<MoveRequest>>,
		prompts: Query<(Entity, &MovePrompt)>,
		mut commands: Commands,
	) {
		for (entity, _) in prompts
			.iter()
			.filter(|(_, prompt)| prompt.root == ev.event_target())
		{
			commands.entity(entity).try_despawn();
		}
	}

	/// Take it along: the user's agreement.
	fn carry(
		ev: On<PointerUp>,
		prompts: AncestorQuery<&MovePrompt>,
		mut commands: Commands,
	) {
		if let Ok(prompt) = prompts.get(ev.event_target()) {
			commands.trigger(CarrySpace {
				entity: prompt.root,
			});
		}
	}

	/// Not now: drop the request, writing nothing.
	fn not_now(
		ev: On<PointerUp>,
		prompts: AncestorQuery<&MovePrompt>,
		mut commands: Commands,
	) {
		if let Ok(prompt) = prompts.get(ev.event_target()) {
			commands.entity(prompt.root).try_remove::<MoveRequest>();
		}
	}
}

/// Draws a [`MovePrompt`] wherever a [`MoveRequest`] waits.
#[derive(Debug, Default, Clone, Copy)]
pub struct MovePromptPlugin;

impl Plugin for MovePromptPlugin {
	fn build(&self, app: &mut App) {
		app.add_observer(MovePrompt::requested)
			.add_observer(MovePrompt::surface_bound)
			.add_observer(MovePrompt::erase);
	}
}

#[cfg(test)]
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
			MovePromptPlugin,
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
			SpaceMove::new(
				vec![from.clone()],
				UpstreamRecord::new(to.clone()),
			)
			.with_home(home.clone()),
		);
		let show = |world: &mut World| {
			let surface = world.spawn_empty().id();
			world.spawn(SurfaceRef(surface));
			surface
		};
		let prompts =
			|world: &mut World| world.query_once::<&MovePrompt>().len();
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
