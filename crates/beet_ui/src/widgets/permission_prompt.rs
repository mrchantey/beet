//! [`PermissionPrompt`]: the control prompting the user for what a
//! package's [`PermissionRequest`] requests, drawn in place of the value it
//! would read.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_scene::prelude::*;

/// The permission prompt (design item 158), drawn as a child of each element
/// bound to a record of the user's a package is not authorized for, where
/// its value would read: the package, the collection and what its lexicon
/// says it is, the actions, and Allow and Not now, the same elements on
/// every surface, a terminal following each button as any link. Allow is an
/// [`AuthorizeRequest`], Not now drops the request and writes nothing, so
/// the next visit prompts again, and both leave the element marked
/// `record-unauthorized` until a read succeeds, so the page can say its own
/// words. Where no home is designated to keep an authorization, a one-shot
/// render, it shows the refusal alone.
///
/// ```html
/// <p class="record-failed record-unauthorized">Shipping to
/// 	<span class="permission-prompt">
/// 		<span>@did:plc:beet/shop requests permission to read org.beet.profile in the user's home</span>
/// 		<span>Where you live, for deliveries.</span>
/// 		<button>Allow</button> <button>Not now</button>
/// 	</span>
/// </p>
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Component)]
pub struct PermissionPrompt {
	/// The element bound to the record requested, carrying the request.
	pub bound: Entity,
}

impl PermissionPrompt {
	/// The class the control carries.
	pub const CLASS: ClassName = ClassName::new_static("permission-prompt");

	/// Draw a prompt under each element a [`PermissionRequest`] lands on.
	fn draw(
		ev: On<Insert<PermissionRequest>>,
		requests: Query<&PermissionRequest>,
		mut commands: Commands,
	) {
		let bound = ev.event_target();
		let Ok(request) = requests.get(bound) else {
			return;
		};
		let request = request.clone();
		commands.queue(move |world: &mut World| {
			if world.get_entity(bound).is_err() || Prefab::holds(world, bound) {
				return;
			}
			Self::clear(world, bound);
			let description = request
				.description
				.as_deref()
				.map(|description| description.to_string())
				.unwrap_or_default();
			match request.answer {
				PermissionAnswer::Prompt => world.spawn((ChildOf(bound), Self { bound }, rsx! {
						<span {Classes::new([Self::CLASS])}>
							" "<span>{request.summary()}</span>
							" "<span>{description}</span>
							" "<button type="button" {OnSpawn::observe(Self::allow)}>"Allow"</button>
							" "<button type="button" {OnSpawn::observe(Self::not_now)}>"Not now"</button>
						</span>
				})),
				PermissionAnswer::Refuse => world.spawn((ChildOf(bound), Self { bound }, rsx! {
					<span {Classes::new([Self::CLASS])}>" "{request.refusal()}</span>
				})),
			};
		});
	}

	/// Despawn the prompt of an element its request left.
	fn erase(ev: On<Remove<PermissionRequest>>, mut commands: Commands) {
		let bound = ev.event_target();
		commands.queue(move |world: &mut World| Self::clear(world, bound));
	}

	/// Despawn every prompt drawn for `bound`.
	fn clear(world: &mut World, bound: Entity) {
		let drawn = world
			.query_once::<(Entity, &PermissionPrompt)>()
			.into_iter()
			.filter(|(_, prompt)| prompt.bound == bound)
			.map(|(entity, _)| entity)
			.collect::<Vec<_>>();
		for control in drawn {
			world.entity_mut(control).despawn();
		}
	}

	/// The prompt a button is in.
	fn of(
		button: Entity,
		prompts: &AncestorQuery<&PermissionPrompt>,
	) -> Option<PermissionPrompt> {
		prompts.get(button).ok().copied()
	}

	/// Allow: the user's authorization, kept in their home.
	fn allow(
		ev: On<PointerUp>,
		prompts: AncestorQuery<&PermissionPrompt>,
		mut commands: Commands,
	) {
		if let Some(prompt) = Self::of(ev.event_target(), &prompts) {
			commands.trigger(AuthorizeRequest {
				entity: prompt.bound,
			});
		}
	}

	/// Not now: drop the request, writing nothing.
	fn not_now(
		ev: On<PointerUp>,
		prompts: AncestorQuery<&PermissionPrompt>,
		mut commands: Commands,
	) {
		if let Some(prompt) = Self::of(ev.event_target(), &prompts) {
			commands
				.entity(prompt.bound)
				.try_remove::<PermissionRequest>();
		}
	}
}

/// Draws a [`PermissionPrompt`] wherever a [`PermissionRequest`] lands.
#[derive(Debug, Default, Clone, Copy)]
pub struct PermissionPromptPlugin;

impl Plugin for PermissionPromptPlugin {
	fn build(&self, app: &mut App) {
		app.add_observer(PermissionPrompt::draw)
			.add_observer(PermissionPrompt::erase);
	}
}
