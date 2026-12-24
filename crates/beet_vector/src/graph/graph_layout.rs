//! [`GraphLayout`], where each node of a [`Graph`] sits.
use crate::prelude::*;
use bevy::math::ops;

/// Where each node of a graph sits, its box centered there, y down, with no
/// two boxes touching.
///
/// The same graph, sizes and clusters are always laid out the same, on every
/// target: nothing reads a clock or a random source, and its math is the
/// arithmetic every target agrees on. It follows the order of the nodes, so
/// a caller with no order of its own sorts them by something lasting, never
/// an entity.
///
/// 1. Each part nothing connects to the others is laid out by *stress*: each
///    pair of nodes is pulled toward a distance proportional to the links
///    between them, by gradient descent over the pairs in a shuffled order,
///    which settles in tens of passes where a simulated spring wants
///    hundreds. Past [`Self::MAX_FULL`] nodes each is held against its
///    neighbors and [`Self::PIVOTS`] of the others.
/// 2. A part is turned so its long side lies across.
/// 3. Boxes that overlap are pushed apart, those of a link far enough for
///    its word.
/// 4. The parts are packed in rows, the largest first and the unconnected
///    nodes last.
///
/// The nodes of a cluster are laid out by themselves first and take their
/// place among the rest as one box ([`Self::clusters`]).
#[derive(Debug, Default, Clone, PartialEq)]
pub struct GraphLayout {
	/// The center of each node's box.
	pub nodes: Vec<Vec2>,
	/// The box around each cluster's nodes, in the order of its number.
	pub clusters: Vec<Rect>,
	/// The whole of what is laid out, its top left at zero.
	pub size: Vec2,
}

/// A box to place, a node or a whole cluster.
type Size = Vec2;

impl GraphLayout {
	/// The room between two boxes that are not linked.
	pub const GAP: f32 = 28.;
	/// The room between two parts, and around a cluster's nodes.
	pub const PART_GAP: f32 = 44.;
	/// The room above a cluster's nodes, where its name is written.
	pub const CLUSTER_HEAD: f32 = 26.;
	/// The most nodes of one part held each against every other.
	pub const MAX_FULL: usize = 400;
	/// How many nodes a larger part's are held against.
	pub const PIVOTS: usize = 40;
	/// How many times each pair is visited.
	const PASSES: usize = 30;
	/// How far a linked pair's boxes are kept apart, room for a word.
	const LINK: f32 = 84.;
	/// How many times wider than tall what is laid out tends to be.
	const ASPECT: f32 = 1.6;

	/// Lays out `graph`, whose nodes are boxes of `sizes`.
	///
	/// # Panics
	/// Panics where there is not one size for each node.
	pub fn new(graph: &Graph, sizes: &[Vec2]) -> Self {
		Self::with_clusters(
			graph,
			sizes,
			&vec![Vec2::ZERO; graph.links().len()],
			&vec![None; graph.len()],
		)
	}

	/// Lays out `graph` with room on each link for a word of the size
	/// `words` holds for it, and each node kept beside the others of its
	/// cluster, a number counted from zero, `None` for a node in none.
	///
	/// # Panics
	/// Panics where there is not one size and one cluster for each node, and
	/// one word for each link.
	pub fn with_clusters(
		graph: &Graph,
		sizes: &[Vec2],
		words: &[Vec2],
		clusters: &[Option<usize>],
	) -> Self {
		assert_eq!(graph.len(), sizes.len());
		assert_eq!(graph.links().len(), words.len());
		assert_eq!(graph.len(), clusters.len());
		let count = clusters.iter().flatten().max().map_or(0, |last| last + 1);
		if count == 0 {
			let (nodes, size) = Self::place(graph, sizes, words);
			return Self {
				nodes,
				clusters: Vec::new(),
				size,
			};
		}
		// each cluster by itself, as the box that holds its nodes
		let mut members = vec![Vec::new(); count];
		for (node, cluster) in clusters.iter().enumerate() {
			if let Some(cluster) = cluster {
				members[*cluster].push(node);
			}
		}
		let inner = members
			.iter()
			.map(|members| Self::place_members(graph, sizes, words, members))
			.collect::<Vec<_>>();
		let margin = Vec2::splat(Self::GAP);
		let head = Vec2::new(0., Self::CLUSTER_HEAD);
		// the clusters and the nodes in none, as one graph of boxes
		let mut boxes = inner
			.iter()
			.map(|(_, size)| *size + margin * 2. + head)
			.collect::<Vec<_>>();
		let outer_of = clusters
			.iter()
			.zip(sizes)
			.map(|(cluster, size)| {
				cluster.unwrap_or_else(|| {
					boxes.push(*size);
					boxes.len() - 1
				})
			})
			.collect::<Vec<_>>();
		let (links, outer_words) = graph
			.links()
			.iter()
			.zip(words)
			.map(|((source, target), word)| {
				((outer_of[*source], outer_of[*target]), *word)
			})
			.filter(|((source, target), _)| source != target)
			.unzip::<_, _, Vec<_>, Vec<_>>();
		let (outer, size) =
			Self::place(&Graph::new(boxes.len(), links), &boxes, &outer_words);
		// each member where its cluster's box landed
		let mut nodes = outer_of
			.iter()
			.map(|outer_node| outer[*outer_node])
			.collect::<Vec<_>>();
		for (cluster, members) in members.iter().enumerate() {
			let corner = outer[cluster] - boxes[cluster] / 2. + margin + head;
			for (member, place) in members.iter().zip(&inner[cluster].0) {
				nodes[*member] = corner + *place;
			}
		}
		Self {
			nodes,
			clusters: (0..count)
				.map(|cluster| {
					Rect::from_center_size(outer[cluster], boxes[cluster])
				})
				.collect(),
			size,
		}
	}

	/// The `members` of `graph` laid out by the links among them.
	fn place_members(
		graph: &Graph,
		sizes: &[Size],
		words: &[Vec2],
		members: &[usize],
	) -> (Vec<Vec2>, Vec2) {
		let mut index = vec![None; graph.len()];
		for (position, member) in members.iter().enumerate() {
			index[*member] = Some(position);
		}
		let (links, words) = graph
			.links()
			.iter()
			.zip(words)
			.filter_map(|((source, target), word)| {
				Some((index[*source].zip(index[*target])?, *word))
			})
			.unzip::<_, _, Vec<_>, Vec<_>>();
		let sizes = members
			.iter()
			.map(|member| sizes[*member])
			.collect::<Vec<_>>();
		Self::place(&Graph::new(members.len(), links), &sizes, &words)
	}

	/// The center of each box of `sizes`, and the size of them all.
	fn place(
		graph: &Graph,
		sizes: &[Size],
		words: &[Vec2],
	) -> (Vec<Vec2>, Vec2) {
		let mut nodes = vec![Vec2::ZERO; graph.len()];
		let mut parts = Vec::new();
		for part in graph.parts() {
			let (places, size) = match part.as_slice() {
				[node] => (vec![sizes[*node] / 2.], sizes[*node]),
				_ => Self::place_part(graph, sizes, words, &part),
			};
			for (node, place) in part.iter().zip(places) {
				nodes[*node] = place;
			}
			parts.push((part, size));
		}
		let size = Self::pack(&mut nodes, &parts);
		(nodes, size)
	}

	/// Moves each part, laid out from its own corner, to its place in rows,
	/// answering the size of them all.
	fn pack(nodes: &mut [Vec2], parts: &[(Vec<usize>, Vec2)]) -> Vec2 {
		let gap = |part: &[usize]| match part.len() {
			1 => Self::GAP,
			_ => Self::PART_GAP,
		};
		let area = parts
			.iter()
			.map(|(part, size)| (size.x + gap(part)) * (size.y + gap(part)))
			.sum::<f32>();
		let widest = parts.iter().map(|(_, size)| size.x).fold(0., f32::max);
		let limit = ops::sqrt(area * Self::ASPECT).max(widest);
		let (mut corner, mut row, mut whole) = (Vec2::ZERO, 0_f32, Vec2::ZERO);
		let mut last_gap = 0.;
		for (index, (part, size)) in parts.iter().enumerate() {
			// a new row past the width, and before the unconnected nodes
			let begins_single =
				part.len() == 1 && index > 0 && parts[index - 1].0.len() > 1;
			if corner.x > 0. && (corner.x + size.x > limit || begins_single) {
				corner = Vec2::new(0., corner.y + row + last_gap);
				row = 0.;
			}
			for node in part {
				nodes[*node] += corner;
			}
			whole = whole.max(corner + *size);
			row = row.max(size.y);
			last_gap = gap(part);
			corner.x += size.x + last_gap;
		}
		whole
	}

	/// Lays out one connected `part` of `graph` from its own corner.
	fn place_part(
		graph: &Graph,
		sizes: &[Size],
		words: &[Vec2],
		part: &[usize],
	) -> (Vec<Vec2>, Vec2) {
		let mut index = vec![0; graph.len()];
		for (position, node) in part.iter().enumerate() {
			index[*node] = position;
		}
		let (links, words) = graph
			.links()
			.iter()
			.zip(words)
			.filter(|((source, _), _)| part.binary_search(source).is_ok())
			.map(|((source, target), word)| {
				((index[*source], index[*target]), *word)
			})
			.unzip::<_, _, Vec<_>, Vec<_>>();
		let graph = Graph::new(part.len(), links);
		let sizes = part.iter().map(|node| sizes[*node]).collect::<Vec<_>>();
		let width = sizes.iter().map(|size| size.x + size.y).sum::<f32>()
			/ (2 * sizes.len()) as f32;
		let mut places = Self::stress(&graph, width + Self::LINK);
		Self::turn_across(&mut places);
		Self::part_boxes(&mut places, &sizes, &Self::rooms(&graph, &words));
		// from its own corner
		let min = places
			.iter()
			.zip(&sizes)
			.fold(Vec2::INFINITY, |min, (place, size)| {
				min.min(*place - *size / 2.)
			});
		for place in &mut places {
			*place -= min;
		}
		let size = places
			.iter()
			.zip(&sizes)
			.fold(Vec2::ZERO, |max, (place, size)| {
				max.max(*place + *size / 2.)
			});
		(places, size)
	}

	/// Each node of a connected graph as near `length` for each link between
	/// it and the others as the plane allows.
	fn stress(graph: &Graph, length: f32) -> Vec<Vec2> {
		let mut random = LayoutRandom::new(graph.len() as u64);
		let side = length * ops::sqrt(graph.len() as f32);
		let mut places = (0..graph.len())
			.map(|_| Vec2::new(random.unit(), random.unit()) * side)
			.collect::<Vec<_>>();
		let mut pairs = Self::pairs(graph);
		// the step shrinks from moving the furthest pair whole to moving the
		// nearest a tenth
		let furthest = pairs.iter().map(|pair| pair.links).fold(1., f32::max);
		let (first, last) = (furthest * furthest, 0.1_f32);
		let decay = ops::ln(first / last) / (Self::PASSES.max(2) - 1) as f32;
		for pass in 0..Self::PASSES {
			random.shuffle(&mut pairs);
			let step = first * ops::exp(-decay * pass as f32);
			for pair in &pairs {
				let share =
					(step * pair.weight / (pair.links * pair.links)).min(1.);
				let between = places[pair.first] - places[pair.second];
				let distance = between.length().max(1e-3);
				let shift = between
					* (share * (distance - pair.links * length)
						/ (2. * distance));
				places[pair.first] -= shift;
				places[pair.second] += shift;
			}
		}
		places
	}

	/// The pairs of a connected graph held apart: every one, or past
	/// [`Self::MAX_FULL`] each node's neighbors and its pivots, the nodes
	/// furthest from one another.
	fn pairs(graph: &Graph) -> Vec<StressPair> {
		let len = graph.len();
		let mut pairs = Vec::new();
		if len <= Self::MAX_FULL {
			for first in 0..len {
				for (second, links) in graph
					.distances(first)
					.into_iter()
					.enumerate()
					.skip(first + 1)
				{
					if let Some(links) = links {
						pairs.push(StressPair {
							first,
							second,
							links: links as f32,
							weight: 1.,
						});
					}
				}
			}
			return pairs;
		}
		for first in 0..len {
			for second in graph.neighbors(first) {
				if first < *second {
					pairs.push(StressPair {
						first,
						second: *second,
						links: 1.,
						weight: 1.,
					});
				}
			}
		}
		// each pivot stands for the nodes nearest it, so it weighs as many
		let mut nearest = vec![u32::MAX; len];
		let mut pivot = 0;
		let share = len as f32 / Self::PIVOTS as f32;
		for _ in 0..Self::PIVOTS {
			for (node, links) in graph.distances(pivot).into_iter().enumerate()
			{
				let Some(links) = links else { continue };
				nearest[node] = nearest[node].min(links);
				if links > 1 {
					pairs.push(StressPair {
						first: pivot,
						second: node,
						links: links as f32,
						weight: share,
					});
				}
			}
			pivot = nearest
				.iter()
				.enumerate()
				.max_by(|a, b| a.1.cmp(b.1).then(b.0.cmp(&a.0)))
				.map_or(0, |(node, _)| node);
		}
		pairs
	}

	/// Turns `places` so what they spread along most lies across.
	fn turn_across(places: &mut [Vec2]) {
		let center = places.iter().copied().sum::<Vec2>() / places.len() as f32;
		let (mut across, mut down, mut both) = (0., 0., 0.);
		for place in places.iter_mut() {
			*place -= center;
			across += place.x * place.x;
			down += place.y * place.y;
			both += place.x * place.y;
		}
		// the axis of the most spread, from the covariance's larger root
		let half = (across - down) / 2.;
		let root = ops::sqrt(half * half + both * both);
		let axis = match half >= 0. {
			true => Vec2::new(half + root, both),
			false => Vec2::new(both, root - half),
		}
		.normalize_or(Vec2::X);
		// never mirrored, and the first node never below the middle, so two
		// alike graphs read alike
		let upright = match places.first() {
			Some(first) if axis.perp_dot(*first) > 0. => -axis,
			_ => axis,
		};
		for place in places.iter_mut() {
			*place = Vec2::new(upright.dot(*place), upright.perp_dot(*place));
		}
	}

	/// How far apart the boxes of each linked pair are kept, the lower node
	/// of the two first: the widest word between them and an arrowhead, for
	/// those a word is written on.
	fn rooms(graph: &Graph, words: &[Vec2]) -> HashMap<(usize, usize), Vec2> {
		let mut rooms = HashMap::<(usize, usize), Vec2>::default();
		for ((source, target), word) in graph.links().iter().zip(words) {
			if source != target && *word != Vec2::ZERO {
				let room = rooms
					.entry((*source.min(target), *source.max(target)))
					.or_insert(Vec2::splat(Self::GAP));
				*room = room.max(*word + Vec2::splat(ArrowShape::LENGTH * 2.));
			}
		}
		rooms
	}

	/// Moves `places` until no two boxes of `sizes` are nearer than
	/// [`Self::GAP`], or what `rooms` holds for the pair: each that is moved apart the shorter way, the whole
	/// spread a little where that does not settle.
	fn part_boxes(
		places: &mut [Vec2],
		sizes: &[Size],
		rooms: &HashMap<(usize, usize), Vec2>,
	) {
		const ROUNDS: usize = 40;
		let widest = sizes.iter().map(|size| size.x).fold(0., f32::max)
			+ rooms.values().map(|room| room.x).fold(Self::GAP, f32::max);
		let mut order = (0..places.len()).collect::<Vec<_>>();
		loop {
			for _ in 0..ROUNDS {
				let mut settled = true;
				order.sort_by(|a, b| {
					places[*a].x.total_cmp(&places[*b].x).then(a.cmp(b))
				});
				for (position, first) in order.iter().enumerate() {
					for second in &order[position + 1..] {
						let between = places[*second] - places[*first];
						if between.x > widest {
							break;
						}
						let room = (sizes[*first] + sizes[*second]) / 2.
							+ rooms
								.get(&(*first.min(second), *first.max(second)))
								.copied()
								.unwrap_or(Vec2::splat(Self::GAP));
						let over = room - between.abs();
						if over.x <= 0.01 || over.y <= 0.01 {
							continue;
						}
						settled = false;
						// a little further than needed, so it settles
						let shift = match over.x < over.y {
							true => Vec2::new(over.x + 0.1, 0.),
							false => Vec2::new(0., over.y + 0.1),
						} / 2.;
						let toward = Vec2::new(
							if between.x < 0. { -1. } else { 1. },
							if between.y < 0. { -1. } else { 1. },
						);
						places[*first] -= shift * toward;
						places[*second] += shift * toward;
					}
				}
				if settled {
					return;
				}
			}
			for place in places.iter_mut() {
				*place *= 1.15;
			}
		}
	}
}

/// Two nodes held apart as they are laid out.
#[derive(Debug, Clone, Copy)]
struct StressPair {
	first: usize,
	second: usize,
	/// How many links are between them.
	links: f32,
	/// How many pairs this one stands for.
	weight: f32,
}

/// The order a layout visits its pairs in, scattered and always the same.
struct LayoutRandom(u64);

impl LayoutRandom {
	fn new(seed: u64) -> Self { Self(seed) }

	/// The next number, by splitmix64.
	fn next(&mut self) -> u64 {
		self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
		let mut mixed = self.0;
		mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
		mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
		mixed ^ (mixed >> 31)
	}

	/// The next number from zero up to one.
	fn unit(&mut self) -> f32 {
		(self.next() >> 40) as f32 / (1_u32 << 24) as f32
	}

	fn shuffle<T>(&mut self, items: &mut [T]) {
		for last in (1..items.len()).rev() {
			items.swap(last, (self.next() % (last as u64 + 1)) as usize);
		}
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	/// `len` nodes, each linked to an earlier one, and as many more links
	/// as make `links` of them.
	fn scattered(len: usize, links: usize) -> Graph {
		let mut random = super::LayoutRandom::new(7);
		let mut next = |below: usize| (random.next() % below as u64) as usize;
		let mut pairs =
			(1..len).map(|node| (node, next(node))).collect::<Vec<_>>();
		while pairs.len() < links {
			pairs.push((next(len), next(len)));
		}
		Graph::new(len, pairs)
	}

	/// The size every node of these tests is.
	const NODE: Vec2 = Vec2::new(90., 30.);

	/// Asserts that no two boxes of `layout` touch and all are in its size.
	fn assert_apart(layout: &GraphLayout) {
		for (index, place) in layout.nodes.iter().enumerate() {
			let min = *place - NODE / 2.;
			let max = *place + NODE / 2.;
			(min.min_element() > -0.5
				&& max.x < layout.size.x + 0.5
				&& max.y < layout.size.y + 0.5)
				.xpect_true();
			for other in &layout.nodes[index + 1..] {
				let between = (*place - *other).abs();
				(between.x >= NODE.x || between.y >= NODE.y).xpect_true();
			}
		}
	}

	#[beet_core::test]
	fn lays_out_the_same_graph_the_same() {
		let graph = scattered(60, 90);
		let layout = GraphLayout::new(&graph, &[NODE; 60]);
		assert_apart(&layout);
		GraphLayout::new(&graph, &[NODE; 60]).xpect_eq(layout);
	}

	/// The same on every target, a page the server lays out and the runtime
	/// then lays out again never moving.
	#[beet_core::test]
	fn lays_out_the_same_on_every_target() {
		GraphLayout::new(&scattered(9, 12), &[NODE; 9])
			.nodes
			.iter()
			.map(|place| format!("{} {}", place.x, place.y))
			.collect::<Vec<_>>()
			.join("\n")
			.xpect_snapshot();
	}

	/// Two nodes linked sit nearer than two at the ends of a chain, whose
	/// long side lies across.
	#[beet_core::test]
	fn draws_a_chain_as_a_line() {
		let chain = Graph::new(6, (1..6).map(|to| (to - 1, to)).collect());
		let layout = GraphLayout::new(&chain, &[NODE; 6]);
		(layout.size.x > layout.size.y * 4.).xpect_true();
		let from_first =
			|node: usize| layout.nodes[0].distance(layout.nodes[node]);
		(from_first(1) < from_first(3) && from_first(3) < from_first(5))
			.xpect_true();
	}

	/// A node nothing links to is still in the picture, beneath the rest.
	/// A word longer than the line would be is given its room.
	#[beet_core::test]
	fn keeps_room_for_a_word() {
		let word = Vec2::new(200., 14.);
		let layout = GraphLayout::with_clusters(
			&Graph::new(2, vec![(0, 1)]),
			&[NODE; 2],
			&[word],
			&[None; 2],
		);
		let between = (layout.nodes[0] - layout.nodes[1]).abs() - NODE;
		(between.x > word.x || between.y > word.y).xpect_true();
	}

	#[beet_core::test]
	fn keeps_an_unconnected_node() {
		let layout =
			GraphLayout::new(&Graph::new(4, vec![(0, 1), (1, 2)]), &[NODE; 4]);
		assert_apart(&layout);
		let lowest = layout.nodes[..3]
			.iter()
			.map(|place| place.y)
			.fold(0., f32::max);
		(layout.nodes[3].y > lowest).xpect_true();
		GraphLayout::new(&Graph::default(), &[])
			.size
			.xpect_eq(Vec2::ZERO);
	}

	/// A cluster's nodes are in its box, and no other's are.
	#[beet_core::test]
	fn keeps_a_cluster_together() {
		let graph = scattered(20, 30);
		let clusters = (0..20)
			.map(|node| (node < 8).then_some(node % 2))
			.collect::<Vec<_>>();
		let layout = GraphLayout::with_clusters(
			&graph,
			&[NODE; 20],
			&vec![Vec2::ZERO; graph.links().len()],
			&clusters,
		);
		assert_apart(&layout);
		layout.clusters.len().xpect_eq(2);
		for (node, place) in layout.nodes.iter().enumerate() {
			for (cluster, area) in layout.clusters.iter().enumerate() {
				area.contains(*place)
					.xpect_eq(clusters[node] == Some(cluster));
			}
		}
	}

	/// A graph too large to hold every pair is laid out by its pivots.
	#[beet_core::test]
	fn lays_out_a_large_graph() {
		let len = GraphLayout::MAX_FULL + 50;
		let layout =
			GraphLayout::new(&scattered(len, len + 60), &vec![NODE; len]);
		assert_apart(&layout);
	}
}
