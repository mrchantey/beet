//! [`Network`], a [`NetworkView`]'s nodes and links as read from the world.
use crate::prelude::*;
use bevy::ecs::component::ComponentId;
use bevy::ecs::world::EntityRef;

/// What a [`NetworkView`] draws, read from the world and sorted by key, so
/// the order its entities spawned in never shows.
#[derive(Debug, Default, Clone, PartialEq)]
pub(super) struct Network {
	/// Each node, sorted by its key.
	pub nodes: Vec<NetworkNode>,
	/// Each link, sorted by its ends and kind.
	pub links: Vec<NetworkLink>,
	/// How many links have an end that is no node in reach.
	pub loose: usize,
}

/// An entity holding one of [`NetworkView::nodes`].
#[derive(Debug, Clone, PartialEq)]
pub(super) struct NetworkNode {
	/// What names it in an address.
	pub key: SmolStr,
	/// What names it to a person.
	pub label: SmolStr,
	/// The value it is grouped by.
	pub group: Option<SmolStr>,
	/// Each of [`NetworkView::detail`] it holds.
	pub detail: Vec<NetworkDetail>,
}

/// An entity holding one of [`NetworkView::links`], between two nodes.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct NetworkLink {
	/// What names it in an address.
	pub key: SmolStr,
	/// The node it starts at.
	pub source: usize,
	/// The node it ends at.
	pub target: usize,
	/// What it is, a verb between its ends, ie `knows`.
	pub kind: SmolStr,
	/// How sure it is, `None` where the view reads no certainty.
	pub certainty: Option<SmolStr>,
	/// Each of [`NetworkView::detail`] it holds.
	pub detail: Vec<NetworkDetail>,
}

/// One field shown of whatever is selected, its name and its text.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct NetworkDetail {
	/// The field's name in words.
	pub name: SmolStr,
	/// Its value.
	pub text: SmolStr,
}

/// A relationship drawn as a link.
struct Relation {
	id: ComponentId,
	reflect: ReflectRelationship,
	/// Its name in words, a link's kind where no field says it.
	words: SmolStr,
}

/// What [`Network::read`] reads with, resolved once for all its entities.
struct NetworkReader {
	nodes: Vec<ComponentId>,
	links: Vec<Relation>,
	from: Option<Relation>,
	label: Option<ComponentReader>,
	key: Option<ComponentReader>,
	group: Option<ComponentReader>,
	kind: Option<ComponentReader>,
	certainty: Option<ComponentReader>,
	detail: Vec<(SmolStr, ComponentReader)>,
	/// The trees read: the view's own and each its lookups pass through.
	reach: Vec<Entity>,
}

impl Network {
	/// What a link whose certainty nothing says is called.
	pub const UNKNOWN: SmolStr = SmolStr::new_static("unknown");

	/// Reads what `view`, on `entity`, names, answering it and every
	/// component it read.
	///
	/// # Errors
	/// Errors where the view names a type nothing registers, or a
	/// relationship that is none.
	pub fn read(
		world: &mut World,
		entity: Entity,
		view: &NetworkView,
	) -> Result<(Self, Vec<ComponentId>)> {
		let reader = NetworkReader::new(world, entity, view)?;
		let watched = reader.watched();
		let held = reader
			.nodes
			.iter()
			.chain(reader.links.iter().map(|link| &link.id))
			.map(|id| Self::holding(world, *id))
			.collect::<Vec<_>>();
		let (nodes, links) = held.split_at(reader.nodes.len());
		let world = &*world;

		// nodes, each once however many of the components it holds
		let mut index = HashMap::<Entity, usize>::default();
		let mut found = Vec::new();
		for node in nodes.iter().flatten() {
			if reader.reaches(world, *node) && !index.contains_key(node) {
				index.insert(*node, 0);
				found.push((*node, reader.node(world, world.entity(*node))));
			}
		}
		found.sort_by(|(_, a), (_, b)| {
			(&a.key, &a.label, &a.group, &a.detail)
				.cmp(&(&b.key, &b.label, &b.group, &b.detail))
		});
		for (position, (entity, _)) in found.iter().enumerate() {
			index.insert(*entity, position);
		}
		let mut nodes =
			found.into_iter().map(|(_, node)| node).collect::<Vec<_>>();
		Self::part_keys(nodes.iter_mut().map(|node| &mut node.key), '-');

		// links, each between the nodes its ends are part of
		let (mut found, mut loose) = (Vec::new(), 0);
		for (relation, holders) in reader.links.iter().zip(links) {
			for holder in holders {
				let link = world.entity(*holder);
				let source = match &reader.from {
					Some(from) => from.reflect.target(link),
					None => Some(*holder),
				};
				let source =
					source.and_then(|end| Self::node_of(world, end, &index));
				let target = relation
					.reflect
					.target(link)
					.and_then(|end| Self::node_of(world, end, &index));
				match (source, target) {
					(Some(source), Some(target)) => found.push(
						reader.link(world, link, relation, source, target),
					),
					// a link wholly elsewhere is no part of this picture
					(None, None) if !reader.reaches(world, *holder) => {}
					_ => loose += 1,
				}
			}
		}
		for link in &mut found {
			link.key = format!(
				"{}~{}~{}",
				nodes[link.source].key,
				Self::slug(&link.kind),
				nodes[link.target].key
			)
			.into();
		}
		found.sort_by(|a, b| {
			(a.source, a.target, &a.kind, &a.certainty, &a.detail).cmp(&(
				b.source,
				b.target,
				&b.kind,
				&b.certainty,
				&b.detail,
			))
		});
		Self::part_keys(found.iter_mut().map(|link| &mut link.key), '~');
		let network = Self {
			nodes,
			links: found,
			loose,
		};
		(network, watched).xok()
	}

	/// Which nodes are linked.
	pub fn graph(&self) -> Graph {
		Graph::new(
			self.nodes.len(),
			self.links
				.iter()
				.map(|link| (link.source, link.target))
				.collect(),
		)
	}

	/// `text` as an address spells it: lowercase, a hyphen for each run of
	/// what is no letter or number.
	pub fn slug(text: &str) -> SmolStr {
		text.split(|char: char| !char.is_alphanumeric())
			.filter(|word| !word.is_empty())
			.map(str::to_lowercase)
			.collect::<Vec<_>>()
			.join("-")
			.into()
	}

	/// Numbers each key an earlier one has taken, ie `ada` and `ada-2`.
	pub fn part_keys<'a>(
		keys: impl Iterator<Item = &'a mut SmolStr>,
		mark: char,
	) {
		let mut taken = HashSet::<SmolStr>::default();
		for key in keys {
			let mut count = 1;
			let mut free = key.clone();
			while !taken.insert(free.clone()) {
				count += 1;
				free = format!("{key}{mark}{count}").into();
			}
			*key = free;
		}
	}

	/// Every entity of `world` holding `id`.
	fn holding(world: &mut World, id: ComponentId) -> Vec<Entity> {
		QueryBuilder::<Entity>::new(world)
			.with_id(id)
			.build()
			.iter(world)
			.collect()
	}

	/// The node `end` is, or is a part of.
	fn node_of(
		world: &World,
		end: Entity,
		index: &HashMap<Entity, usize>,
	) -> Option<usize> {
		let mut current = Some(end);
		while let Some(entity) = current {
			if let Some(node) = index.get(&entity) {
				return Some(*node);
			}
			current = world.get::<ChildOf>(entity).map(ChildOf::parent);
		}
		None
	}
}

impl NetworkReader {
	/// Resolves what `view`, on `entity`, names.
	fn new(
		world: &mut World,
		entity: Entity,
		view: &NetworkView,
	) -> Result<Self> {
		let mut reader = |field: &Option<ComponentField>| {
			field.as_ref().map(|field| field.reader(world)).transpose()
		};
		let label = match &view.label {
			Some(label) => label.clone(),
			None => ComponentField::parse("Name")?,
		};
		let label = reader(&Some(label))?;
		let key = reader(&view.key)?;
		let group = reader(&view.group)?;
		let kind = reader(&view.kind)?;
		let certainty = reader(&view.certainty)?;
		let mut nodes = Vec::new();
		for name in &view.nodes {
			nodes.push(ComponentField::parse(name)?.reader(world)?.id());
		}
		let mut links = Vec::new();
		for name in &view.links {
			links.push(Relation::new(world, name)?);
		}
		let from = match &view.from {
			Some(name) => Some(Relation::new(world, name)?),
			None => None,
		};
		let mut detail = Vec::new();
		for field in &view.detail {
			detail.push((field.words(), field.reader(world)?));
		}
		Self {
			nodes,
			links,
			from,
			label,
			key,
			group,
			kind,
			certainty,
			detail,
			reach: AncestorQuery::world_lineage(world, entity),
		}
		.xok()
	}

	/// Every component read.
	fn watched(&self) -> Vec<ComponentId> {
		self.nodes
			.iter()
			.copied()
			.chain(self.links.iter().map(|link| link.id))
			.chain(self.from.iter().map(|from| from.id))
			.chain(
				[
					&self.label,
					&self.key,
					&self.group,
					&self.kind,
					&self.certainty,
				]
				.into_iter()
				.flatten()
				.map(ComponentReader::id),
			)
			.chain(self.detail.iter().map(|(_, reader)| reader.id()))
			.collect::<HashSet<_>>()
			.into_iter()
			.collect()
	}

	/// Whether `entity` is in one of the trees read: beneath an entity the
	/// view's own lookups pass through, never beneath another page's.
	fn reaches(&self, world: &World, entity: Entity) -> bool {
		let mut current = Some(entity);
		while let Some(entity) = current {
			if self.reach.contains(&entity) {
				return true;
			}
			current = world.get::<ChildOf>(entity).map(ChildOf::parent);
		}
		false
	}

	/// The node `entity` is.
	fn node(&self, world: &World, entity: EntityRef) -> NetworkNode {
		let label = Self::text(world, &self.label, entity)
			.unwrap_or_else(|| "unnamed".into());
		let key = Self::text(world, &self.key, entity);
		NetworkNode {
			key: match Network::slug(key.as_ref().unwrap_or(&label)) {
				key if key.is_empty() => "node".into(),
				key => key,
			},
			label,
			group: Self::text(world, &self.group, entity),
			detail: self.detail(world, entity),
		}
	}

	/// The link `entity` is, its key yet to be named.
	fn link(
		&self,
		world: &World,
		entity: EntityRef,
		relation: &Relation,
		source: usize,
		target: usize,
	) -> NetworkLink {
		NetworkLink {
			key: default(),
			source,
			target,
			kind: Self::text(world, &self.kind, entity)
				.map(|kind| field_name_ext::words(&kind))
				.unwrap_or_else(|| relation.words.clone()),
			certainty: self.certainty.as_ref().map(|_| {
				Self::text(world, &self.certainty, entity)
					.map(|certainty| field_name_ext::words(&certainty))
					.unwrap_or(Network::UNKNOWN)
			}),
			detail: self.detail(world, entity),
		}
	}

	/// Each detail `entity` holds.
	fn detail(&self, world: &World, entity: EntityRef) -> Vec<NetworkDetail> {
		self.detail
			.iter()
			.filter_map(|(name, reader)| {
				let text = reader.read(world, entity)?.to_string();
				(!text.is_empty()).then(|| NetworkDetail {
					name: name.clone(),
					text: text.into(),
				})
			})
			.collect()
	}

	/// What `reader` reads of `entity` as text, `None` for nothing written.
	fn text(
		world: &World,
		reader: &Option<ComponentReader>,
		entity: EntityRef,
	) -> Option<SmolStr> {
		let text = reader.as_ref()?.read(world, entity)?.to_string();
		let text = text.trim();
		(!text.is_empty()).then(|| text.into())
	}
}

impl Relation {
	/// The relationship `name` names.
	fn new(world: &mut World, name: &str) -> Result<Self> {
		let types = world.resource::<AppTypeRegistry>().clone();
		let registry = types.read();
		let registration = ReflectName::new(name)
			.carried_registration(&registry)
			.ok_or_else(|| {
				bevyhow!("`{name}` names a relationship nothing registers")
			})?;
		let (Some(component), Some(reflect)) = (
			registration.data::<ReflectComponent>(),
			registration.data::<ReflectRelationship>(),
		) else {
			bevybail!(
				"`{name}` is no relationship, or its type does not reflect as \
				 one: `#[reflect(Component, Relationship)]`"
			);
		};
		Self {
			id: component.register_component(world),
			reflect: reflect.clone(),
			words: field_name_ext::words(&ReflectName::new(name).short()),
		}
		.xok()
	}
}
