//! [`LinkRoute`], the line a link is drawn along, and [`ArrowShape`], what
//! ends it.
use crate::prelude::*;

/// The line a link is drawn along, from the edge of one box to the edge of
/// another, a cubic curve with room left at its end for an arrowhead.
///
/// ```
/// # use beet_vector::prelude::*;
/// # use beet_core::prelude::*;
/// let left = Rect::new(0., 0., 20., 20.);
/// let right = Rect::new(100., 0., 120., 20.);
/// let route = LinkRoute::between(left, right, 0.);
/// // from one facing edge to the other
/// (route.start.x > 19. && route.tip.x < 101.).xpect_true();
/// route.middle().y.xpect_close(10.);
/// // a bend bows it, the same link back bowing the other way
/// (LinkRoute::between(left, right, 20.).middle().y > 25.).xpect_true();
/// (LinkRoute::between(right, left, 20.).middle().y < -5.).xpect_true();
/// ```
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LinkRoute {
	/// Where the line leaves its source's box.
	pub start: Vec2,
	/// What the line bends toward.
	pub controls: [Vec2; 2],
	/// Where the line ends, an arrowhead short of the box it points at.
	pub end: Vec2,
	/// Where the arrowhead points, at the edge of its target's box.
	pub tip: Vec2,
}

/// What a link's arrowhead is drawn as, so a kind is told by its shape as
/// well as its color and its word.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum ArrowShape {
	/// A filled triangle.
	#[default]
	Triangle,
	/// Two strokes meeting at the tip.
	Open,
	/// A filled diamond.
	Diamond,
	/// A filled dot.
	Dot,
	/// A triangle against a bar.
	Bar,
}

impl LinkRoute {
	/// How far apart two links between one pair of nodes bow.
	pub const SPREAD: f32 = 30.;
	/// The room between a box and what touches it.
	const CLEAR: f32 = 2.;

	/// The line from `source` to `target`, bowed `bend` to its right.
	pub fn between(source: Rect, target: Rect, bend: f32) -> Self {
		let (from, to) = (source.center(), target.center());
		let across = (to - from).normalize_or(Vec2::X).perp();
		// a quadratic passes half way to what it bends toward
		let toward = (from + to) / 2. + across * bend * 2.;
		let point = |share: f32| {
			from.lerp(toward, share).lerp(toward.lerp(to, share), share)
		};
		// how far along it leaves `area`, seeking from inside it
		let edge = |area: Rect, inside: f32, outside: f32| {
			let (mut inside, mut outside) = (inside, outside);
			for _ in 0..16 {
				let middle = (inside + outside) / 2.;
				match area.contains(point(middle)) {
					true => inside = middle,
					false => outside = middle,
				}
			}
			outside
		};
		let leaves = edge(source.inflate(Self::CLEAR), 0., 0.5);
		let arrives = edge(target.inflate(Self::CLEAR), 1., 0.5);
		let ends = edge(
			target.inflate(Self::CLEAR + ArrowShape::LENGTH),
			1.,
			leaves.max(0.5),
		)
		.max(leaves);
		let (start, end) = (point(leaves), point(ends));
		let bend = from
			.lerp(toward, leaves)
			.lerp(toward.lerp(to, leaves), ends);
		Self {
			start,
			controls: [start.lerp(bend, 2. / 3.), end.lerp(bend, 2. / 3.)],
			end,
			tip: point(arrives),
		}
	}

	/// A line from `node` back to itself over its top right corner, `turn`
	/// counting those already there.
	pub fn around(node: Rect, turn: usize) -> Self {
		let reach = 26. + turn as f32 * 16.;
		let corner = Vec2::new(node.max.x, node.min.y);
		let start = corner + Vec2::new(-16., -Self::CLEAR);
		let tip = corner + Vec2::new(Self::CLEAR, 10.);
		let end = tip + Vec2::new(ArrowShape::LENGTH, 0.);
		Self {
			start,
			controls: [
				start + Vec2::new(0., -reach),
				end + Vec2::new(reach, 0.),
			],
			end,
			tip,
		}
	}

	/// The middle of the line, where its word is written.
	pub fn middle(&self) -> Vec2 {
		let [first, second] = self.controls;
		(self.start + (first + second) * 3. + self.end) / 8.
	}

	/// The line as path data.
	pub fn path(&self) -> Result<PathData> {
		let [first, second] = self.controls;
		PathData::parse(&format!(
			"M{} {}C{} {} {} {} {} {}",
			self.start.x,
			self.start.y,
			first.x,
			first.y,
			second.x,
			second.y,
			self.end.x,
			self.end.y
		))
	}

	/// The arrowhead at its end as path data, drawn as `shape`.
	pub fn arrow(&self, shape: ArrowShape) -> Result<PathData> {
		let ahead = (self.tip - self.end)
			.try_normalize()
			.unwrap_or_else(|| (self.end - self.start).normalize_or(Vec2::X));
		shape.path(self.tip, ahead)
	}

	/// The box around the line and its arrowhead.
	pub fn bounds(&self) -> Rect {
		self.controls.into_iter().chain([self.end, self.tip]).fold(
			Rect::from_corners(self.start, self.start),
			|bounds, point| bounds.union_point(point),
		)
	}
}

impl ArrowShape {
	/// Every shape, in the order kinds take them.
	pub const ALL: [Self; 5] = [
		Self::Triangle,
		Self::Open,
		Self::Diamond,
		Self::Dot,
		Self::Bar,
	];
	/// How long an arrowhead is.
	pub const LENGTH: f32 = 10.;

	/// Whether it is drawn by its strokes alone.
	pub fn is_open(&self) -> bool { matches!(self, Self::Open) }

	/// This arrowhead pointing `ahead` with its point at `tip`.
	fn path(&self, tip: Vec2, ahead: Vec2) -> Result<PathData> {
		const HALF: f32 = 4.5;
		let place = |back: f32, side: f32| {
			let point = tip - ahead * back + ahead.perp() * side;
			format!("{} {}", point.x, point.y)
		};
		let (point, back) = (place(0., 0.), Self::LENGTH);
		match self {
			Self::Triangle => format!(
				"M{point}L{}L{}Z",
				place(back, HALF),
				place(back, -HALF)
			),
			Self::Open => format!(
				"M{}L{point}L{}M{point}L{}",
				place(back, HALF),
				place(back, -HALF),
				place(back, 0.)
			),
			Self::Diamond => format!(
				"M{point}L{}L{}L{}Z",
				place(back / 2., HALF),
				place(back, 0.),
				place(back / 2., -HALF)
			),
			Self::Dot => format!(
				"M{point}A{HALF} {HALF} 0 1 1 {}A{HALF} {HALF} 0 1 1 {point}Z",
				place(HALF * 2., 0.)
			),
			Self::Bar => format!(
				"M{}L{}L{}L{}Z M{}L{}L{}Z",
				place(0., HALF),
				place(0., -HALF),
				place(2., -HALF),
				place(2., HALF),
				place(3., 0.),
				place(back, HALF),
				place(back, -HALF)
			),
		}
		.xmap(|data| PathData::parse(&data))
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	/// Every arrowhead is path data within its length of the tip it points
	/// with, and a loop leaves and meets its own box.
	#[beet_core::test]
	fn draws_each_arrowhead() {
		let node = Rect::new(0., 0., 80., 30.);
		for route in [
			LinkRoute::between(node, Rect::new(200., 90., 280., 120.), 30.),
			LinkRoute::around(node, 1),
		] {
			for shape in ArrowShape::ALL {
				route
					.arrow(shape)
					.unwrap()
					.points()
					.into_iter()
					.all(|point| {
						point.distance(route.tip) <= ArrowShape::LENGTH * 1.5
					})
					.xpect_true();
			}
			(!node.contains(route.start) && !node.contains(route.tip))
				.xpect_true();
			node.inflate(6.).contains(route.start).xpect_true();
			node.contains(route.middle()).xpect_false();
			route.path().unwrap();
		}
	}
}
