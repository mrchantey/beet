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

/// The nodes sharing one value of a field of [`NetworkView::group`].
#[derive(Debug, Clone, PartialEq)]
pub(super) struct NodeGroup {
	/// What names it in an address, ie `street:harbor`, after the key of the
	/// group it is in, ie `street:harbor/trade:baker`.
	pub key: SmolStr,
	/// The value shared.
	pub label: SmolStr,
	/// The open group it is in, too many to draw by name.
	pub within: Option<usize>,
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
		let shown_nodes = (0..network.nodes.len())
			.filter(|node| shown[*node])
			.collect::<Vec<_>>();
		let mut groups = Vec::new();
		if count > view.limit as usize {
			Self::group(network, view, None, &shown_nodes, 0, &mut groups);
		}
		// a mark for each closed group, then each node in none
		let mut mark_of = vec![None; network.nodes.len()];
		let mut marks = Vec::new();
		for (index, group) in groups.iter().enumerate() {
			if group.open {
				continue;
			}
			// one in a closed group is drawn as it
			for member in &group.members {
				mark_of[*member] = Some(marks.len());
			}
			marks.push(Mark::Group {
				group: index,
				within: Vec::new(),
			});
		}
		for (node, shown) in shown.iter().enumerate() {
			if *shown && mark_of[node].is_none() {
				mark_of[node] = Some(marks.len());
				marks.push(Mark::Node { node });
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

	/// Adds to `groups` the `nodes` sharing a value of the field at `depth`,
	/// one alone never a group, and within each that is open and still past
	/// [`NetworkView::limit`] those sharing the next field's.
	fn group(
		network: &Network,
		view: &NetworkView,
		within: Option<usize>,
		nodes: &[usize],
		depth: usize,
		groups: &mut Vec<NodeGroup>,
	) {
		let Some(field) = view.group.get(depth).map(ComponentField::words)
		else {
			return;
		};
		let mut members = BTreeMap::<Option<&SmolStr>, Vec<usize>>::new();
		for node in nodes {
			members
				.entry(network.nodes[*node].groups[depth].as_ref())
				.or_default()
				.push(*node);
		}
		let slug = Network::slug(&field);
		let outer = within
			.map(|within| format!("{}/", groups[within].key))
			.unwrap_or_default();
		let mut found = members
			.into_iter()
			.filter(|(_, members)| members.len() > 1)
			.map(|(value, members)| NodeGroup {
				key: match value {
					Some(value) => {
						format!("{outer}{slug}:{}", Network::slug(value)).into()
					}
					None => format!("{outer}{slug}:none").into(),
				},
				label: value
					.cloned()
					.unwrap_or_else(|| format!("no {field}").into()),
				within,
				members,
				open: false,
			})
			.collect::<Vec<_>>();
		Network::part_keys(found.iter_mut().map(|group| &mut group.key), '-');
		for mut group in found {
			group.open = view.view.open.contains(&group.key);
			let inner = (group.open
				&& group.members.len() > view.limit as usize)
				.then(|| group.members.clone());
			groups.push(group);
			if let Some(members) = inner {
				let index = groups.len() - 1;
				Self::group(
					network,
					view,
					Some(index),
					&members,
					depth + 1,
					groups,
				);
			}
		}
	}

	/// The open group `mark` is drawn in, the innermost.
	pub fn cluster(&self, mark: &Mark) -> Option<usize> {
		match mark {
			Mark::Group { group, .. } => self.groups[*group].within,
			// a group follows the one it is in
			Mark::Node { node } => self
				.groups
				.iter()
				.rposition(|group| group.members.contains(node)),
		}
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
			Mark::Node { node } => &network.nodes[*node].key,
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
