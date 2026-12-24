//! [`Figure`], a declaration drawn as entities beneath it and drawn again as
//! anything it read changes.
use super::figure_style::figure_rules;
use super::figure_tag::children_of;
use super::view_address::ViewAddress;
use crate::prelude::*;
use beet_net::prelude::*;
use bevy::ecs::change_detection::Tick;
use bevy::ecs::component::ComponentId;
use bevy::reflect::GetTypeRegistration;

/// The set each figure is drawn in, ie a [`NetworkView`], before the shapes
/// it draws are written.
#[derive(Debug, Clone, PartialEq, Eq, Hash, SystemSet)]
pub struct FigureDrawSet;

/// A view of the entities around it, drawn as a picture and a list beneath
/// it, everything drawn [`Derived`].
pub(super) trait Figure:
	Clone + GetTypeRegistration + Component + TypeInstaller
{
	/// The prop of its document holding what its user chose.
	fn prop(&self) -> &SmolStr;

	/// Draws this beneath `entity`, answering every component it read, by
	/// which it is known to be stale, whether or not it could be drawn.
	fn draw(
		&self,
		world: &mut World,
		entity: Entity,
	) -> (Vec<ComponentId>, Result);

	/// Makes this a tag a document can name, and draws each behind the
	/// bindings writing it, so a one-shot render holds it, as its tree is
	/// finished and each frame.
	fn install_figure(app: &mut App) {
		app.install_types::<FigureParts>()
			.register_type::<Self>()
			.add_systems(
				RecordSync,
				Self::draw_changed
					.after(RecordSyncSet::Apply)
					.in_set(FigureDrawSet),
			)
			.add_systems(
				PostParseTree,
				Self::draw_changed
					.before(ShapeSyncSet)
					.in_set(FigureDrawSet),
			)
			.add_systems(
				PostUpdate,
				Self::draw_changed
					.before(ShapeSyncSet)
					.in_set(FigureDrawSet),
			);
	}

	/// System: draws each that changed, or that read anything which has
	/// since.
	fn draw_changed(
		world: &mut World,
		figures: &mut QueryState<(Entity, Ref<Self>, Option<&FigureDrawn>)>,
	) {
		let stale = figures
			.iter(world)
			.map(|(entity, figure, drawn)| {
				let changed = drawn.is_none_or(|drawn| {
					figure
						.last_changed()
						.is_newer_than(drawn.tick, world.read_change_tick())
				});
				(entity, changed)
			})
			.collect::<Vec<_>>();
		for (entity, changed) in stale {
			if (changed || FigureDrawn::is_stale(world, entity))
				&& let Err(err) = Self::redraw(world, entity)
			{
				world.handle_command_error::<Self>(err);
			}
		}
	}

	/// Draws the figure `entity` is in place of what it drew before.
	fn redraw(world: &mut World, entity: Entity) -> Result {
		let Some(figure) = world.get::<Self>(entity).cloned() else {
			return Ok(());
		};
		if let Some(drawn) = world.entity_mut(entity).take::<FigureDrawn>() {
			for part in drawn.parts {
				if let Ok(part) = world.get_entity_mut(part) {
					part.despawn();
				}
			}
		}
		// what its links scroll to
		if ViewAddress::of(world, entity, figure.prop(), Value::Null).is_some()
		{
			ElementWorldMut::new(world.entity_mut(entity)).set_attribute_with(
				"id",
				ViewAddress::id(figure.prop()),
				Derived,
			);
		}
		let tick = world.increment_change_tick();
		let before = children_of(world, entity);
		let (watched, result) = figure.draw(world, entity);
		world.flush();
		let parts = children_of(world, entity)
			.into_iter()
			.filter(|child| !before.contains(child))
			.collect::<Vec<_>>();
		for part in &parts {
			world.entity_mut(*part).insert(Derived);
		}
		// held even where it failed, so it is not tried again until something
		// changes
		let drawn = FigureDrawn {
			tick,
			held: FigureDrawn::count(world, &watched),
			watched,
			lineage: AncestorQuery::world_lineage(world, entity),
			parts,
		};
		world.entity_mut(entity).insert(drawn);
		result
	}
}

/// What every [`Figure`] is made of: how its fields are written in a
/// document, and its styles.
#[derive(Default)]
struct FigureParts;

impl Plugin for FigureParts {
	fn build(&self, app: &mut App) {
		app.install_types::<StylePlugin>()
			.register_type::<ComponentField>()
			.register_type::<Option<ComponentField>>()
			.register_type::<Vec<ComponentField>>();
		VectorPlugin::register_text(
			"a component or its field, ie `Person.name`",
			ComponentField::parse,
		);
		app.world_mut()
			.global_mut()
			.get_mut::<RuleSet>()
			.expect("installed by the `StylePlugin`")
			.extend_rules(figure_rules());
	}
}

/// What a [`Figure`] last drew, and what it read to.
#[derive(Debug, Clone, Component)]
pub(super) struct FigureDrawn {
	/// When it was drawn.
	tick: Tick,
	/// Every component read.
	watched: Vec<ComponentId>,
	/// How many entities held each.
	held: Vec<usize>,
	/// The figure and all it is a part of, nearest first, which decide what is
	/// in reach: a page is often drawn before it is given its place.
	lineage: Vec<Entity>,
	/// Everything drawn, children of the figure.
	parts: Vec<Entity>,
}

impl FigureDrawn {
	/// Whether anything the figure `entity` is read has changed, come or gone.
	fn is_stale(world: &mut World, entity: Entity) -> bool {
		let Some(drawn) = world.get::<Self>(entity) else {
			return true;
		};
		if AncestorQuery::world_lineage(world, entity) != drawn.lineage {
			return true;
		}
		// where its links lead
		let bound = ViewAddress::page(world, entity)
			.and_then(|page| {
				world.entity(page).get_ref::<RequestPropsBinding>()
			})
			.is_some_and(|binding| {
				binding
					.last_changed()
					.is_newer_than(drawn.tick, world.read_change_tick())
			});
		if bound {
			return true;
		}
		let Self {
			tick,
			watched,
			held,
			..
		} = drawn.clone();
		if Self::count(world, &watched) != held {
			return true;
		}
		let now = world.change_tick();
		let parent = world.register_component::<ChildOf>();
		watched.into_iter().any(|id| {
			QueryBuilder::<EntityRef>::new(world)
				.with_id(id)
				.build()
				.iter(world)
				.any(|entity| {
					// one moved to another parent is part of another node
					[id, parent]
						.into_iter()
						.filter_map(|id| entity.get_change_ticks_by_id(id))
						.any(|ticks| ticks.is_changed(tick, now))
				})
		})
	}

	/// How many entities hold each of `watched`.
	fn count(world: &World, watched: &[ComponentId]) -> Vec<usize> {
		watched
			.iter()
			.map(|id| {
				world
					.archetypes()
					.iter()
					.filter(|archetype| archetype.contains(*id))
					.map(|archetype| archetype.len() as usize)
					.sum()
			})
			.collect()
	}
}
