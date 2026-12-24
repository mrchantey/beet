//! [`Network`], a [`NetworkView`]'s nodes and links as read from the world.
use super::relation_reader::*;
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
	/// Its value of each of [`NetworkView::group`].
	pub groups: Vec<Option<SmolStr>>,
	/// Each of [`NetworkView::detail`] it holds.
	pub detail: Vec<NetworkDetail>,
	/// Which of [`NetworkView::nodes`] makes it one, the first it holds.
	pub component: usize,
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
	/// What it says of each further field asked of it.
	pub said: Vec<Option<SmolStr>>,
}

/// One field shown of whatever is selected, its name and its text.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct NetworkDetail {
	/// The field's name in words.
	pub name: SmolStr,
	/// Its value.
	pub text: SmolStr,
}

/// What [`Network::read`] reads with, resolved once for all its entities.
struct NetworkReader {
	nodes: Vec<ComponentId>,
	links: Vec<Relation>,
	from: Option<Relation>,
	label: Option<ComponentReader>,
	key: Option<ComponentReader>,
	group: Vec<ComponentReader>,
	kind: Option<ComponentReader>,
	certainty: Option<ComponentReader>,
	detail: Vec<(SmolStr, ComponentReader)>,
	/// The further fields read of a link.
	said: Vec<Option<ComponentReader>>,
	reach: Reach,
}

impl Network {
	/// What a link whose certainty nothing says is called.
	pub const UNKNOWN: SmolStr = SmolStr::new_static("unknown");

	/// Reads what `view`, on `entity`, names, answering it and every
	/// component it read, each link with what it says of the fields `said`.
	///
	/// # Errors
	/// Errors where the view names a type nothing registers, or a
	/// relationship that is none.
	pub fn read(
		world: &mut World,
		entity: Entity,
		view: &NetworkView,
		said: &[&Option<ComponentField>],
	) -> Result<(Self, Vec<ComponentId>)> {
		let reader = NetworkReader::new(world, entity, view, said)?;
		let watched = reader.watched();
		let held = reader
			.nodes
			.iter()
			.chain(reader.links.iter().map(|link| &link.id))
			.map(|id| Reach::holding(world, *id))
			.collect::<Vec<_>>();
		let (nodes, links) = held.split_at(reader.nodes.len());
		let world = &*world;

		// nodes, each once however many of the components it holds
		let mut index = HashMap::<Entity, usize>::default();
		let mut found = Vec::new();
		for (component, nodes) in nodes.iter().enumerate() {
			for node in nodes {
				if reader.reach.holds(world, *node) && !index.contains_key(node)
				{
					index.insert(*node, 0);
					let held = world.entity(*node);
					found.push((*node, reader.node(world, held, component)));
				}
			}
		}
		found.sort_by(|(_, a), (_, b)| {
			(&a.key, &a.label, &a.groups, &a.detail)
				.cmp(&(&b.key, &b.label, &b.groups, &b.detail))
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
					source.and_then(|end| Reach::part_of(world, end, &index));
				let target = relation
					.reflect
					.target(link)
					.and_then(|end| Reach::part_of(world, end, &index));
				match (source, target) {
					(Some(source), Some(target)) => found.push(
						reader.link(world, link, relation, source, target),
					),
					// a link wholly elsewhere is no part of this picture
					(None, None) if !reader.reach.holds(world, *holder) => {}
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
			let told = |link: &NetworkLink| {
				(link.source, link.target, link.kind.clone())
			};
			told(a)
				.cmp(&told(b))
				.then_with(|| a.certainty.cmp(&b.certainty))
				.then_with(|| a.detail.cmp(&b.detail))
				.then_with(|| a.said.cmp(&b.said))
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
}

impl NetworkReader {
	/// Resolves what `view`, on `entity`, names.
	fn new(
		world: &mut World,
		entity: Entity,
		view: &NetworkView,
		said: &[&Option<ComponentField>],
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
		let kind = reader(&view.kind)?;
		let certainty = reader(&view.certainty)?;
		let said = said
			.iter()
			.map(|field| reader(field))
			.collect::<Result<Vec<_>>>()?;
		let group = view
			.group
			.iter()
			.map(|field| field.reader(world))
			.collect::<Result<Vec<_>>>()?;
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
			said,
			reach: Reach::of(world, entity),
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
				[&self.label, &self.key, &self.kind, &self.certainty]
					.into_iter()
					.flatten()
					.chain(&self.group)
					.map(ComponentReader::id),
			)
			.chain(self.detail.iter().map(|(_, reader)| reader.id()))
			.chain(self.said.iter().flatten().map(ComponentReader::id))
			.collect::<HashSet<_>>()
			.into_iter()
			.collect()
	}

	/// The node `entity` is.
	fn node(
		&self,
		world: &World,
		entity: EntityRef,
		component: usize,
	) -> NetworkNode {
		let label = self
			.label
			.text(world, entity)
			.unwrap_or_else(|| "unnamed".into());
		let key = self.key.text(world, entity);
		NetworkNode {
			key: match Network::slug(key.as_ref().unwrap_or(&label)) {
				key if key.is_empty() => "node".into(),
				key => key,
			},
			label,
			groups: self
				.group
				.iter()
				.map(|group| group.text(world, entity))
				.collect(),
			detail: self.detail(world, entity),
			component,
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
			kind: self
				.kind
				.text(world, entity)
				.map(|kind| field_name_ext::words(&kind))
				.unwrap_or_else(|| relation.words.clone()),
			certainty: self.certainty.as_ref().map(|_| {
				self.certainty
					.text(world, entity)
					.map(|certainty| field_name_ext::words(&certainty))
					.unwrap_or(Network::UNKNOWN)
			}),
			detail: self.detail(world, entity),
			said: self
				.said
				.iter()
				.map(|reader| reader.text(world, entity))
				.collect(),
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
}
