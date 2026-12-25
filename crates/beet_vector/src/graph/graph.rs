//! [`Graph`], which nodes are linked, and what follows from that alone.
use crate::prelude::*;
use alloc::collections::VecDeque;

/// Nodes numbered from zero and the links between them, each a pair of its
/// source and its target: what a layout and a question about who is
/// connected read, whatever the nodes stand for.
///
/// ```
/// # use beet_vector::prelude::*;
/// # use beet_core::prelude::*;
/// let graph = Graph::new(4, vec![(0, 1), (2, 1)]);
/// graph.parts().xpect_eq(vec![vec![0, 1, 2], vec![3]]);
/// graph.parts_without(1).xpect_eq(vec![vec![0], vec![2]]);
/// ```
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Graph {
	links: Vec<(usize, usize)>,
	/// The nodes linked to each, either way, in the order of its links.
	neighbors: Vec<Vec<usize>>,
}

impl Graph {
	/// A graph of `len` nodes and `links` between them.
	///
	/// # Panics
	/// Panics where a link names no node.
	pub fn new(len: usize, links: Vec<(usize, usize)>) -> Self {
		let mut neighbors = vec![Vec::new(); len];
		for (source, target) in links.iter().copied() {
			if source != target {
				neighbors[source].push(target);
				neighbors[target].push(source);
			}
		}
		for held in &mut neighbors {
			held.sort_unstable();
			held.dedup();
		}
		Self { links, neighbors }
	}

	/// How many nodes there are.
	pub fn len(&self) -> usize { self.neighbors.len() }

	/// Whether there is no node.
	pub fn is_empty(&self) -> bool { self.neighbors.is_empty() }

	/// Every link, its source and its target.
	pub fn links(&self) -> &[(usize, usize)] { &self.links }

	/// The nodes linked to `node` either way, each once, itself never.
	pub fn neighbors(&self, node: usize) -> &[usize] { &self.neighbors[node] }

	/// How many links it is from `source` to each node, either way along
	/// each, `None` for one it does not reach.
	pub fn distances(&self, source: usize) -> Vec<Option<u32>> {
		let mut distances = vec![None; self.len()];
		distances[source] = Some(0);
		let mut queue = VecDeque::from([(source, 0)]);
		while let Some((node, distance)) = queue.pop_front() {
			for neighbor in self.neighbors(node) {
				if distances[*neighbor].is_none() {
					distances[*neighbor] = Some(distance + 1);
					queue.push_back((*neighbor, distance + 1));
				}
			}
		}
		distances
	}

	/// The nodes in the parts nothing connects, the most nodes first, those
	/// alike by their first node. A node with no link is a part of one.
	pub fn parts(&self) -> Vec<Vec<usize>> {
		self.parts_of(0..self.len(), None)
	}

	/// What the part `node` is in falls into with it gone, as
	/// [`parts`](Self::parts) orders them: one part where nothing depended
	/// on it, none where nothing was linked to it.
	pub fn parts_without(&self, node: usize) -> Vec<Vec<usize>> {
		self.parts_of(self.neighbors(node).iter().copied(), Some(node))
	}

	/// The parts holding `seeds`, `gone` removed.
	fn parts_of(
		&self,
		seeds: impl IntoIterator<Item = usize>,
		gone: Option<usize>,
	) -> Vec<Vec<usize>> {
		let mut seen = vec![false; self.len()];
		if let Some(gone) = gone {
			seen[gone] = true;
		}
		let mut parts = Vec::new();
		for seed in seeds {
			if core::mem::replace(&mut seen[seed], true) {
				continue;
			}
			let mut part = vec![seed];
			let mut next = 0;
			while let Some(node) = part.get(next).copied() {
				next += 1;
				for neighbor in self.neighbors(node) {
					if !core::mem::replace(&mut seen[*neighbor], true) {
						part.push(*neighbor);
					}
				}
			}
			part.sort_unstable();
			parts.push(part);
		}
		parts.sort_by(|a, b| {
			b.len()
				.cmp(&a.len())
				.then_with(|| a.first().cmp(&b.first()))
		});
		parts
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	/// A node two others are linked through is what holds them together, and
	/// a leaf holds nothing.
	#[beet_core::test]
	fn finds_what_depends_on_a_node() {
		// 0 - 1 - 2 - 3, and 4 alone
		let graph = Graph::new(5, vec![(0, 1), (2, 1), (2, 3), (3, 3)]);
		graph.parts_without(1).xpect_eq(vec![vec![2, 3], vec![0]]);
		graph.parts_without(3).xpect_eq(vec![vec![0, 1, 2]]);
		graph.parts_without(4).xpect_empty();
		graph.distances(0).xpect_eq(vec![
			Some(0),
			Some(1),
			Some(2),
			Some(3),
			None,
		]);
	}
}
