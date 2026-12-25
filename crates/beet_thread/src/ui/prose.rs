//! [`Prose`], a post's text drawn as the markdown it is.

use beet_core::prelude::*;
use beet_scene::prelude::*;
use bevy::ecs::lifecycle::HookContext;
use bevy::ecs::world::DeferredWorld;

/// Text somebody wrote in a thread, drawn as markdown beneath its entity and
/// drawn again as it is inserted again, ie as a reply streams.
///
/// Read by [`MarkdownParser::prose`], so nothing a post says is the page's
/// own: its markup is text, its links run nothing and its images are links.
///
/// ```rsx
/// <div {Prose::new("a **bold** claim")}/>
/// ```
#[derive(Debug, Default, Clone, PartialEq, Eq, Component)]
#[component(immutable, on_insert = Prose::on_insert)]
pub struct Prose(SmolStr);

impl Prose {
	/// Prose saying `text`.
	pub fn new(text: impl Into<SmolStr>) -> Self { Self(text.into()) }

	/// The text as written.
	pub fn text(&self) -> &str { &self.0 }

	fn on_insert(mut world: DeferredWorld, cx: HookContext) {
		let entity = cx.entity;
		world.commands().queue(move |world: &mut World| {
			if let Err(err) = Self::draw(world, entity) {
				world.handle_command_error::<Self>(err);
			}
		});
	}

	/// Replace what is beneath `entity` with its text as markdown.
	fn draw(world: &mut World, entity: Entity) -> Result {
		// the row may be gone, ie its view closed
		let Some(prose) = world.get::<Self>(entity).cloned() else {
			return Ok(());
		};
		let document = DocParser::parse(
			&mut MarkdownParser::prose(),
			&MediaBytes::new_markdown(prose.text()),
			&DocParsers::of(world),
		)?;
		let mut entity = world.entity_mut(entity);
		entity.despawn_related::<Children>();
		TemplateLoader::new_entity(entity)
			.load_body(&document.body)
			.map(|_| ())
	}

	/// Say `text` in the prose beneath `root`, if it holds one saying
	/// anything else.
	pub(super) fn set_beneath(world: &mut World, root: Entity, text: &str) {
		let prose = world.with_state::<(Query<&Children>, Query<&Self>), _>(
			|(children, prose)| {
				children.iter_descendants(root).find(|entity| {
					prose.get(*entity).is_ok_and(|prose| prose.text() != text)
				})
			},
		);
		if let Some(prose) = prose {
			world.entity_mut(prose).insert(Self::new(text));
		}
	}
}
