//! [`NetworkPicture`], what of a [`Network`] is drawn: every node by name,
//! or those alike as one.
use super::network::*;
use crate::prelude::*;
use alloc::collections::BTreeMap;

/// What of a [`Network`] is drawn, a mark for each node or group and a tie
/// for each link or the links between two groups.
#[derive(Debug, Default, Clone, PartialEq)]
pub(super) struct NetworkPicture {
	/// Each node and closed group drawn.
	pub marks: Vec<Mark>,
	/// Each line drawn.
	pub ties: Vec<Tie>,
	/// Each group, open and closed, by its key, empty where none are.
	pub groups: Vec<NodeGroup>,
	/// The node whose neighbors alone are shown.
	pub around: Option<usize>,
}

/// One box drawn.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Mark {
	/// A node, and the open group it is in.
	Node {
		/// The node.
		node: usize,
		/// Its group.
		group: Option<usize>,
	},
	/// A closed group, standing for its members.
	Group {
		/// The group.
		group: usize,
		/// The links from one of its members to another.
		within: Vec<usize>,
	},
}

/// One line drawn, a link or every link from one group to another.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Tie {
	/// What names it in an address, its link's own where it is one.
	pub key: SmolStr,
	/// The mark it starts at.
	pub source: usize,
	/// The mark it ends at.
	pub target: usize,
	/// The links it stands for.
	pub links: Vec<usize>,
}

/// The nodes sharing one value of [`NetworkView::group`].
#[derive(Debug, Clone, PartialEq)]
pub(super) struct NodeGroup {
	/// What names it in an address, ie `street:harbor`.
	pub key: SmolStr,
	/// The value shared.
	pub label: SmolStr,
	/// Its nodes.
	pub members: Vec<usize>,
	/// Whether its members are drawn rather than it.
	pub open: bool,
}

/// What an address selects.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Selection {
	/// A node.
	Node(usize),
	/// A link.
	Link(usize),
	/// The links from one group or node to another.
	Tie(usize),
	/// A key nothing here has.
	Missing(SmolStr),
}

/// What falls apart with one node gone.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct WhatIf {
	/// The node imagined gone.
	pub node: usize,
	/// The links that would go with it.
	pub lost: usize,
	/// What it was linked to falls into, the largest first.
	pub parts: Vec<Vec<usize>>,
	/// Whether each node is in a part smaller than the largest, or in any
	/// where none is the largest.
	pub cut_off: Vec<bool>,
}

impl NetworkPicture {
	/// What of `network` `view` draws.
	pub fn new(network: &Network, view: &NetworkView) -> Self {
		let state = &view.view;
		let around = network.node(&state.around);
		// the nodes shown, all or one and its neighbors
		let mut shown = vec![around.is_none(); network.nodes.len()];
		if let Some(around) = around {
			shown[around] = true;
			for neighbor in network.graph().neighbors(around) {
				shown[*neighbor] = true;
			}
		}
		let count = shown.iter().filter(|shown| **shown).count();
		let groups = match &view.group {
			Some(field) if count > view.limit as usize => {
				Self::groups(network, &shown, &field.words(), state)
			}
			_ => Vec::new(),
		};
		// a mark for each closed group, then each node in none
		let mut mark_of = vec![None; network.nodes.len()];
		let mut marks = Vec::new();
		for (index, group) in groups.iter().enumerate() {
			if group.open {
				continue;
			}
			for member in &group.members {
				mark_of[*member] = Some(marks.len());
			}
			marks.push(Mark::Group {
				group: index,
				within: Vec::new(),
			});
		}
		let mut group_of = vec![None; network.nodes.len()];
		for (index, group) in groups.iter().enumerate() {
			for member in &group.members {
				group_of[*member] = Some(index);
			}
		}
		for (node, shown) in shown.iter().enumerate() {
			if *shown && mark_of[node].is_none() {
				mark_of[node] = Some(marks.len());
				marks.push(Mark::Node {
					node,
					group: group_of[node],
				});
			}
		}
		let ties = Self::ties(network, &groups, &mark_of, &mut marks);
		Self {
			marks,
			ties,
			groups,
			around,
		}
	}

	/// The nodes shown by the value they share, one alone never a group.
	fn groups(
		network: &Network,
		shown: &[bool],
		field: &SmolStr,
		state: &NetworkState,
	) -> Vec<NodeGroup> {
		let mut members = BTreeMap::<Option<&SmolStr>, Vec<usize>>::new();
		for (index, node) in network.nodes.iter().enumerate() {
			if shown[index] {
				members.entry(node.group.as_ref()).or_default().push(index);
			}
		}
		let slug = Network::slug(field);
		let mut groups = members
			.into_iter()
			.filter(|(_, members)| members.len() > 1)
			.map(|(value, members)| NodeGroup {
				key: match value {
					Some(value) => {
						format!("{slug}:{}", Network::slug(value)).into()
					}
					None => format!("{slug}:none").into(),
				},
				label: value
					.cloned()
					.unwrap_or_else(|| format!("no {field}").into()),
				members,
				open: false,
			})
			.collect::<Vec<_>>();
		Network::part_keys(groups.iter_mut().map(|group| &mut group.key), '-');
		for group in &mut groups {
			group.open = state.open.contains(&group.key);
		}
		groups
	}

	/// A line for each link between two nodes drawn, and one for all from a
	/// closed group, or to one, that share its ends. A link inside a closed
	/// group is counted on its mark.
	fn ties(
		network: &Network,
		groups: &[NodeGroup],
		mark_of: &[Option<usize>],
		marks: &mut [Mark],
	) -> Vec<Tie> {
		let mut ties = Vec::new();
		let mut merged = BTreeMap::<(usize, usize), Vec<usize>>::new();
		for (index, link) in network.links.iter().enumerate() {
			let (Some(source), Some(target)) =
				(mark_of[link.source], mark_of[link.target])
			else {
				continue;
			};
			if source == target
				&& let Mark::Group { within, .. } = &mut marks[source]
			{
				within.push(index);
				continue;
			}
			let grouped = [source, target]
				.into_iter()
				.any(|mark| matches!(marks[mark], Mark::Group { .. }));
			match grouped {
				true => merged.entry((source, target)).or_default().push(index),
				false => ties.push(Tie {
					key: link.key.clone(),
					source,
					target,
					links: vec![index],
				}),
			}
		}
		let key = |mark: usize| match &marks[mark] {
			Mark::Node { node, .. } => &network.nodes[*node].key,
			Mark::Group { group, .. } => &groups[*group].key,
		};
		ties.extend(merged.into_iter().map(|((source, target), links)| Tie {
			key: match links.as_slice() {
				[link] => network.links[*link].key.clone(),
				_ => format!("{}~{}", key(source), key(target)).into(),
			},
			source,
			target,
			links,
		}));
		ties
	}

	/// What `key` selects of `network`, `None` for an empty one.
	pub fn select(&self, network: &Network, key: &str) -> Option<Selection> {
		if key.is_empty() {
			return None;
		}
		network
			.node(key)
			.map(Selection::Node)
			.or_else(|| {
				network
					.links
					.iter()
					.position(|link| link.key == key)
					.map(Selection::Link)
			})
			.or_else(|| {
				self.ties
					.iter()
					.position(|tie| tie.key == key)
					.map(Selection::Tie)
			})
			.unwrap_or_else(|| Selection::Missing(key.into()))
			.xsome()
	}
}

impl Network {
	/// The node `key` names.
	pub fn node(&self, key: &str) -> Option<usize> {
		self.nodes.iter().position(|node| node.key == key)
	}
}

impl WhatIf {
	/// `network` without the node `key` names, `None` where none does.
	pub fn new(network: &Network, key: &str) -> Option<Self> {
		let node = network.node(key)?;
		let parts = network.graph().parts_without(node);
		let mut cut_off = vec![false; network.nodes.len()];
		let largest = match parts.as_slice() {
			[first, second, ..] => first.len() > second.len(),
			_ => true,
		};
		for member in parts.iter().skip(largest as usize).flatten() {
			cut_off[*member] = true;
		}
		Self {
			node,
			lost: network
				.links
				.iter()
				.filter(|link| link.source == node || link.target == node)
				.count(),
			parts,
			cut_off,
		}
		.xsome()
	}
}
