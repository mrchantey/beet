//! [`WordRoom`], where a word is written among what is drawn already.
use crate::prelude::*;

/// The boxes, lines and words of a picture, each new word taking the
/// clearest of the places it could be written, the same one every time.
#[derive(Debug, Default, Clone)]
pub(super) struct WordRoom {
	/// The boxes and words drawn.
	boxes: Vec<Rect>,
	/// Points along each line drawn.
	points: Vec<Vec2>,
}

impl WordRoom {
	/// How far apart the points of a line are.
	const STEP: f32 = 5.;
	/// The room kept around a word.
	const CLEAR: f32 = 2.;
	/// How much of a box covered is as bad as one point of a line.
	const POINT: f32 = 24.;

	/// What `boxes` and `routes` leave.
	pub fn new(boxes: &[Rect], routes: &[LinkRoute]) -> Self {
		let points = routes
			.iter()
			.flat_map(|route| {
				let steps =
					(route.start.distance(route.tip) / Self::STEP).ceil();
				(0..=steps as usize)
					.map(move |step| route.point(step as f32 / steps.max(1.)))
			})
			.collect();
		Self {
			boxes: boxes.to_vec(),
			points,
		}
	}

	/// Takes the first of `centers` where a word of `size` covers nothing,
	/// or the one where it covers the least.
	///
	/// # Panics
	/// Panics where there is no center.
	pub fn take(
		&mut self,
		size: Vec2,
		centers: impl IntoIterator<Item = Vec2>,
	) -> Rect {
		let mut best = None;
		for center in centers {
			let area = Rect::from_center_size(center, size);
			let covered = self.covered(area.inflate(Self::CLEAR));
			if best.is_none_or(|(_, least)| covered < least) {
				best = Some((area, covered));
			}
			if covered == 0. {
				break;
			}
		}
		let (area, _) = best.expect("a word has somewhere to go");
		self.boxes.push(area);
		area
	}

	/// The places a word of `size` could be beside the line of `route`, near
	/// its middle first, on the side `across` points to first.
	pub fn beside(
		route: &LinkRoute,
		size: Vec2,
		gap: f32,
		across: Vec2,
	) -> impl Iterator<Item = Vec2> {
		[0.5, 0.4, 0.6, 0.3, 0.7, 0.2, 0.8]
			.into_iter()
			.flat_map(move |share| {
				let room = (size / 2. + Vec2::splat(gap)) * across.abs();
				let aside = across * (room.x + room.y);
				[route.point(share) + aside, route.point(share) - aside]
			})
	}

	/// The places around `center`, itself first, then further and further.
	pub fn around(center: Vec2) -> impl Iterator<Item = Vec2> {
		const WAYS: [Vec2; 8] = [
			Vec2::new(0., 1.),
			Vec2::new(0., -1.),
			Vec2::new(1., 0.),
			Vec2::new(-1., 0.),
			Vec2::new(0.7, 0.7),
			Vec2::new(-0.7, 0.7),
			Vec2::new(0.7, -0.7),
			Vec2::new(-0.7, -0.7),
		];
		core::iter::once(center).chain((1..=6).flat_map(move |ring| {
			WAYS.into_iter()
				.map(move |way| center + way * 9. * ring as f32)
		}))
	}

	/// How much `area` would cover.
	fn covered(&self, area: Rect) -> f32 {
		let boxes = self
			.boxes
			.iter()
			.map(|held| {
				let shared = held.intersect(area).size();
				shared.x * shared.y
			})
			.sum::<f32>();
		let points = self
			.points
			.iter()
			.filter(|point| area.contains(**point))
			.count();
		boxes + points as f32 * Self::POINT
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// A word keeps clear of a box and of its own line, and the next of it.
	#[beet_core::test]
	fn takes_the_clearest_place() {
		let boxes = [
			Rect::new(0., 0., 20., 20.),
			Rect::new(220., 0., 240., 20.),
			Rect::new(40., 14., 200., 40.),
		];
		let route = LinkRoute::between(boxes[0], boxes[1], 0.);
		let mut room = WordRoom::new(&boxes, &[route]);
		let size = Vec2::new(30., 12.);
		let beside = || WordRoom::beside(&route, size, 3., Vec2::Y);
		// below is a box, so it is written above
		let word = room.take(size, beside());
		(word.max.y < 10.).xpect_true();
		let next = room.take(size, beside());
		word.intersect(next).is_empty().xpect_true();
	}
}
