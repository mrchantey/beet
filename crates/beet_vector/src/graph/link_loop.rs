//! [`LinkLoop`], a way round a [`Graph`] back to where it began, and
//! [`LoopKind`], what its signs make of it.
use crate::prelude::*;

/// A way along links back to the node it began at, passing no node twice.
///
/// ```
/// # use beet_vector::prelude::*;
/// # use beet_core::prelude::*;
/// // 0 to 1 and back, and 1 to 2, which leads nowhere
/// let graph = Graph::new(3, vec![(0, 1), (1, 2), (1, 0)]);
/// let (loops, more) = LinkLoop::find(&graph, 24);
/// loops.xpect_eq(vec![LinkLoop { links: vec![0, 2] }]);
/// more.xpect_false();
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkLoop {
	/// The links it follows in turn, from its lowest node.
	pub links: Vec<usize>,
}

/// Which way one end of a link moves as the other does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LinkSign {
	/// Both the same way, a `+`: more of one, more of the other.
	Same,
	/// Opposite ways, a `−`: more of one, less of the other.
	Opposite,
}

/// What a loop does to a change going round it.
///
/// ```
/// # use beet_vector::prelude::*;
/// # use beet_core::prelude::*;
/// use LinkSign::*;
/// LoopKind::of([Some(Opposite), Some(Opposite)])
/// 	.xpect_eq(Some(LoopKind::Reinforcing));
/// LoopKind::of([Some(Same), Some(Opposite)])
/// 	.xpect_eq(Some(LoopKind::Balancing));
/// // one sign nobody knows could make it either
/// LoopKind::of([Some(Same), None]).xpect_none();
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoopKind {
	/// Returns a change as more of the same, an even number of its links
	/// opposite.
	Reinforcing,
	/// Returns a change as its opposite, an odd number of them so.
	Balancing,
}

impl LinkSign {
	/// The sign `text` says, `None` where it says none: `+`, `same` and
	/// `positive`, or `-`, `opposite` and `negative`, or a number by its own
	/// sign, zero having none.
	///
	/// ```
	/// # use beet_vector::prelude::*;
	/// # use beet_core::prelude::*;
	/// LinkSign::parse("+").xpect_eq(Some(LinkSign::Same));
	/// LinkSign::parse("Opposite").xpect_eq(Some(LinkSign::Opposite));
	/// LinkSign::parse("-0.4").xpect_eq(Some(LinkSign::Opposite));
	/// LinkSign::parse("not sure").xpect_none();
	/// ```
	pub fn parse(text: &str) -> Option<Self> {
		match text.trim().to_lowercase().as_str() {
			"+" | "same" | "positive" => Self::Same.xsome(),
			"-" | "−" | "opposite" | "negative" => Self::Opposite.xsome(),
			text => match text.parse::<f64>().ok()? {
				number if number > 0. => Self::Same.xsome(),
				number if number < 0. => Self::Opposite.xsome(),
				_ => None,
			},
		}
	}

	/// The mark written by its arrowhead.
	pub fn mark(&self) -> &'static str {
		match self {
			Self::Same => "+",
			Self::Opposite => "−",
		}
	}
}

impl LoopKind {
	/// The kind of a loop whose links have `signs`, `None` where any is
	/// unknown, since that one could make it either.
	pub fn of(
		signs: impl IntoIterator<Item = Option<LinkSign>>,
	) -> Option<Self> {
		signs.into_iter().try_fold(Self::Reinforcing, |kind, sign| {
			match (kind, sign?) {
				(kind, LinkSign::Same) => kind.xsome(),
				(Self::Reinforcing, _) => Self::Balancing.xsome(),
				(Self::Balancing, _) => Self::Reinforcing.xsome(),
			}
		})
	}

	/// What it is called.
	pub fn name(&self) -> &'static str {
		match self {
			Self::Reinforcing => "reinforcing",
			Self::Balancing => "balancing",
		}
	}

	/// The letter it is numbered by, ie `R1`.
	pub fn letter(&self) -> char {
		match self {
			Self::Reinforcing => 'R',
			Self::Balancing => 'B',
		}
	}
}

/// A search for the loops through one node and none numbered below it.
struct LoopSearch<'a> {
	graph: &'a Graph,
	/// The links leaving each node.
	leaving: &'a [Vec<usize>],
	/// Where the loops begin and end.
	start: usize,
	/// How many links a loop found has.
	length: usize,
	/// How many loops are wanted.
	limit: usize,
	/// The nodes passed.
	passed: Vec<bool>,
	/// The links followed.
	path: Vec<usize>,
}

impl LinkLoop {
	/// The loops of `graph`, the shortest first and `limit` at most, and
	/// whether there are more: their number can grow without end as links
	/// are added, so a caller says how many are any use.
	pub fn find(graph: &Graph, limit: usize) -> (Vec<Self>, bool) {
		let mut leaving = vec![Vec::new(); graph.len()];
		for (index, (source, _)) in graph.links().iter().enumerate() {
			leaving[*source].push(index);
		}
		// one past the limit, to know of it
		let limit = limit + 1;
		let mut found = Vec::new();
		// by length, so what is left out is the longest
		for length in 1..=graph.len() {
			for start in 0..graph.len() {
				LoopSearch {
					graph,
					leaving: &leaving,
					start,
					length,
					limit,
					passed: vec![false; graph.len()],
					path: Vec::new(),
				}
				.follow(start, &mut found);
			}
		}
		let more = found.len() == limit;
		found.truncate(limit - 1);
		(found, more)
	}

	/// The nodes of `graph` it passes, in turn.
	pub fn nodes(&self, graph: &Graph) -> Vec<usize> {
		self.links
			.iter()
			.map(|link| graph.links()[*link].0)
			.collect()
	}
}

impl LoopSearch<'_> {
	/// Follows each link leaving `node` that can still come back in time.
	fn follow(&mut self, node: usize, found: &mut Vec<LinkLoop>) {
		self.passed[node] = true;
		// never into what cannot return, so each step nears another loop
		let returns = self.returns();
		let leaving = self.leaving;
		for link in &leaving[node] {
			if found.len() == self.limit {
				break;
			}
			let next = self.graph.links()[*link].1;
			let left = self.length - self.path.len() - 1;
			self.path.push(*link);
			if next == self.start {
				if left == 0 {
					found.push(LinkLoop {
						links: self.path.clone(),
					});
				}
			} else if next > self.start
				&& !self.passed[next]
				&& returns[next].is_some_and(|distance| distance <= left)
			{
				self.follow(next, found);
			}
			self.path.pop();
		}
		self.passed[node] = false;
	}

	/// How many links it is from each node back to the start, passing none
	/// already passed.
	fn returns(&self) -> Vec<Option<usize>> {
		let mut returns = vec![None; self.graph.len()];
		returns[self.start] = Some(0);
		// a pass each link further, as far as is left to go
		for distance in 1..=self.length - self.path.len() {
			for (source, target) in self.graph.links() {
				if *source > self.start
					&& !self.passed[*source]
					&& returns[*source].is_none()
					&& returns[*target] == Some(distance - 1)
				{
					returns[*source] = Some(distance);
				}
			}
		}
		returns
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// Each loop is found once, the shortest first, two links between one
	/// pair making two of them, and a node linked to itself one.
	#[beet_core::test]
	fn finds_each_loop_once() {
		let graph = Graph::new(4, vec![
			(0, 1),
			(1, 2),
			(2, 0),
			(1, 0),
			(1, 0),
			(3, 3),
			(2, 3),
		]);
		let (loops, more) = LinkLoop::find(&graph, 24);
		more.xpect_false();
		loops
			.iter()
			.map(|held| held.links.clone())
			.collect::<Vec<_>>()
			.xpect_eq(vec![vec![5], vec![0, 3], vec![0, 4], vec![0, 1, 2]]);
		loops[3].nodes(&graph).xpect_eq(vec![0, 1, 2]);
	}

	/// Where every node leads to every other there are more loops than
	/// anyone could draw, and the search still ends at once.
	#[beet_core::test]
	fn stops_at_the_limit() {
		let nodes = 40;
		let links = (0..nodes)
			.flat_map(|a| (0..nodes).map(move |b| (a, b)))
			.filter(|(a, b)| a != b)
			.collect();
		let (loops, more) = LinkLoop::find(&Graph::new(nodes, links), 24);
		loops.len().xpect_eq(24);
		more.xpect_true();
	}
}
