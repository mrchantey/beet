//! [`NetworkView`], a document's entities and the relationships between them
//! drawn as a network.
use super::network::*;
use super::network_draw::*;
use super::network_state::NetworkAddress;
use super::network_style::network_rules;
use crate::prelude::*;
use beet_net::prelude::*;
use bevy::ecs::change_detection::Tick;
use bevy::ecs::component::ComponentId;

/// A network of the entities holding [`nodes`](Self::nodes) and the
/// relationships [`links`](Self::links) between them, drawn as an `<svg>` of
/// typed shapes beside a list that says the same.
///
/// ```html
/// <SchemaField name="view" schema="org.beet.vector#networkState"/>
/// <NetworkView title="Who knows whom" view=$prop:view
/// 	nodes=["Person"] links=["Knows"]
/// 	group="Home.street" kind="Tie.kind" certainty="Tie.status"
/// 	certain=["seen", "said"] detail=["Tie.since", "Tie.source"]/>
/// ```
///
/// - **A link** is any entity holding one of [`links`](Self::links), from
///   the node it is, or is a part of, to the node its target is, or is a
///   part of. So a relationship on the node itself and one on a child of it,
///   which has room for a period and a source, read alike. Where the
///   link is no part of its source, [`from`](Self::from) names the
///   relationship to it. One with an end out of reach is counted in the
///   caption.
/// - **In reach** is every entity of the view's own tree and of each tree
///   its lookups pass through ([`ScopeOf`]), so a page built for a request
///   draws what its router holds, and never another request's.
/// - **Kind** is told by a word on the line, an arrowhead's shape and a
///   color, **certainty** by the line, solid, dashed or dotted, and by a
///   word in the list. Each is a class too, `kind-knows` and
///   `certainty-said`, for a rule of the document's own.
/// - **Past [`limit`](Self::limit) nodes** those sharing a
///   [`group`](Self::group) are one mark with its count, the links between
///   two groups one line with theirs, and a group opens to its members.
/// - **What its user chose** is [`view`](Self::view), which each thing drawn
///   links to another of where a [`RequestProps`] above it reads the page's
///   address: a selection, open groups, one node's neighbors, and one node
///   imagined gone, which marks what is then cut off.
/// - **As text**, the list beside the picture holds every node and link
///   drawn, for a terminal, a keyboard and a screen reader, the picture
///   hidden from the latter two so nothing is read twice.
///
/// Its layout is [`GraphLayout`]'s, the same for the same network every
/// time. It is drawn again as anything it reads changes, and what it draws is
/// [`Derived`], so a document holds the declaration alone.
#[derive(Debug, Clone, PartialEq, Component, Reflect)]
#[reflect(Component, Default, ElementAttributes)]
#[require(
	Element = Element::new("figure"),
	Classes = Classes::new([network_classes::NETWORK])
)]
pub struct NetworkView {
	/// What the network shows, its caption.
	pub title: SmolStr,
	/// The components that make an entity a node, ie `Person`.
	pub nodes: Vec<SmolStr>,
	/// The relationships drawn between them, ie `Knows`.
	pub links: Vec<SmolStr>,
	/// The relationship from a link to where it starts, where that is not
	/// the node the link's entity is a part of.
	pub from: Option<SmolStr>,
	/// What names a node to a person, its [`Name`] where unset.
	pub label: Option<ComponentField>,
	/// What names a node in an address, its label where unset. Two nodes of
	/// one name need it, or which is `bo` and which `bo-2` may change.
	pub key: Option<ComponentField>,
	/// What nodes are grouped by.
	pub group: Option<ComponentField>,
	/// What says a link's kind, its relationship's name where unset.
	pub kind: Option<ComponentField>,
	/// What says how sure a link is.
	pub certainty: Option<ComponentField>,
	/// The words of [`certainty`](Self::certainty), the surest first, which
	/// is the order they are drawn in: solid, dashed, dotted. One not named
	/// is drawn after them, and one saying nothing as `unknown`.
	pub certain: Vec<SmolStr>,
	/// What is shown of a node or a link selected.
	pub detail: Vec<ComponentField>,
	/// How many nodes are drawn by name before they are grouped.
	pub limit: u32,
	/// What its user chose to see.
	pub view: NetworkState,
	/// The prop of its document [`view`](Self::view) is bound to, which its
	/// links set.
	pub prop: SmolStr,
}

impl ElementAttributes for NetworkView {}

impl Default for NetworkView {
	fn default() -> Self {
		Self {
			title: default(),
			nodes: default(),
			links: default(),
			from: None,
			label: None,
			key: None,
			group: None,
			kind: None,
			certainty: None,
			certain: default(),
			detail: default(),
			limit: 40,
			view: default(),
			prop: SmolStr::new_static("view"),
		}
	}
}

/// What a [`NetworkView`] last drew, and what it read to.
#[derive(Debug, Clone, Component)]
pub(super) struct NetworkDrawn {
	/// When it was drawn.
	tick: Tick,
	/// Every component read.
	watched: Vec<ComponentId>,
	/// How many entities held each.
	held: Vec<usize>,
	/// The view and all it is a part of, nearest first, which decide what is
	/// in reach: a page is often drawn before it is given its place.
	lineage: Vec<Entity>,
	/// Everything drawn, children of the view.
	parts: Vec<Entity>,
}

impl TypeInstaller for NetworkView {
	/// Draws each view behind the bindings writing it, so a one-shot render
	/// holds it, as its tree is finished and each frame.
	fn install(app: &mut App) {
		app.install_types::<StylePlugin>()
			.register_type::<Self>()
			.register_type::<NetworkState>()
			.register_type::<ComponentField>()
			.register_type::<Option<ComponentField>>()
			.register_type::<Vec<ComponentField>>()
			.add_systems(
				RecordSync,
				Self::draw_changed
					.after(RecordSyncSet::Apply)
					.in_set(NetworkDrawSet),
			)
			.add_systems(
				PostParseTree,
				Self::draw_changed
					.before(ShapeSyncSet)
					.in_set(NetworkDrawSet),
			)
			.add_systems(
				PostUpdate,
				Self::draw_changed
					.before(ShapeSyncSet)
					.in_set(NetworkDrawSet),
			);
		VectorPlugin::register_text(
			"a component or its field, ie `Person.name`",
			ComponentField::parse,
		);
		app.world_mut()
			.global_mut()
			.get_mut::<RuleSet>()
			.expect("installed by the `StylePlugin`")
			.extend_rules(network_rules());
	}
}

/// The set each [`NetworkView`] is drawn in, before the shapes it draws are
/// written.
#[derive(Debug, Clone, PartialEq, Eq, Hash, SystemSet)]
pub struct NetworkDrawSet;

impl NetworkView {
	/// System: draws each view that changed, or that read anything which
	/// has since.
	fn draw_changed(
		world: &mut World,
		views: &mut QueryState<(Entity, Ref<Self>, Option<&NetworkDrawn>)>,
	) {
		let stale = views
			.iter(world)
			.map(|(entity, view, drawn)| {
				let changed = drawn.is_none_or(|drawn| {
					view.last_changed()
						.is_newer_than(drawn.tick, world.read_change_tick())
				});
				(entity, changed)
			})
			.collect::<Vec<_>>();
		for (entity, changed) in stale {
			if (changed || NetworkDrawn::is_stale(world, entity))
				&& let Err(err) = Self::draw(world, entity)
			{
				world.handle_command_error::<Self>(err);
			}
		}
	}

	/// Draws the view `entity` is in place of what it drew before.
	fn draw(world: &mut World, entity: Entity) -> Result {
		let Some(view) = world.get::<Self>(entity).cloned() else {
			return Ok(());
		};
		if let Some(drawn) = world.entity_mut(entity).take::<NetworkDrawn>() {
			for part in drawn.parts {
				if let Ok(part) = world.get_entity_mut(part) {
					part.despawn();
				}
			}
		}
		// held from the start, so a view that fails is not tried again until
		// something changes
		let tick = world.increment_change_tick();
		let read = Network::read(world, entity, &view);
		let watched = match &read {
			Ok((_, watched)) => watched.clone(),
			Err(_) => Vec::new(),
		};
		let held = NetworkDrawn::count(world, &watched);
		let drawn = NetworkDrawn {
			tick,
			watched,
			held,
			lineage: AncestorQuery::world_lineage(world, entity),
			parts: Vec::new(),
		};
		world.entity_mut(entity).insert(drawn);
		let parts = NetworkDraw::draw(world, entity, &view, &read?.0)?;
		if let Some(mut drawn) = world.get_mut::<NetworkDrawn>(entity) {
			drawn.parts = parts;
		}
		Ok(())
	}
}

impl NetworkDrawn {
	/// Whether anything the view `entity` is read has changed, come or gone.
	fn is_stale(world: &mut World, entity: Entity) -> bool {
		let Some(drawn) = world.get::<Self>(entity) else {
			return true;
		};
		if AncestorQuery::world_lineage(world, entity) != drawn.lineage {
			return true;
		}
		// where its links lead
		let bound = NetworkAddress::page(world, entity)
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
