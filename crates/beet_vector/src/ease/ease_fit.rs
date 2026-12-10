use crate::prelude::*;
use bevy::math::ops;

/// How closely an [`EaseSpline`] is fitted, and what its pieces may do.
///
/// ```
/// # use beet_vector::prelude::*;
/// # use beet_core::prelude::*;
/// // one piece where a piece may overshoot, cut at the turn where it may not
/// let pieces = |fit| {
/// 	EaseSpline::of_ease(EaseFunction::BackIn, &fit).unwrap().pieces().len()
/// };
/// pieces(EaseFit::free()).xpect_eq(1);
/// pieces(EaseFit::unit()).xpect_eq(2);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Reflect)]
#[reflect(Default)]
pub struct EaseFit {
	/// The furthest the spline may sit from the curve, as a share of the
	/// ease's whole range: a thousandth is a pixel of a thousand pixel move.
	pub tolerance: f32,
	/// What a piece's control values may be.
	pub bounds: ControlBounds,
}

/// What the control values of an [`EasePiece`] may be.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Reflect)]
#[reflect(Default)]
pub enum ControlBounds {
	/// Each between the piece's two knots, so a piece never overshoots and
	/// an ease that turns around is cut at each turn: what SMIL's
	/// `keySplines` takes.
	#[default]
	Unit,
	/// Any value, so a piece may overshoot its knots: what css's
	/// `cubic-bezier` takes.
	Free,
	/// Each on the line between the piece's two knots, so a piece is
	/// straight: what css's `linear()` takes.
	Straight,
}

impl Default for EaseFit {
	fn default() -> Self { Self::unit() }
}

impl EaseFit {
	/// The tolerance of a fit that names none.
	pub const DEFAULT_TOLERANCE: f32 = 1e-3;
	/// The samples a piece's error is measured at.
	const PROBES: usize = 32;
	/// The samples a candidate piece is solved and compared over.
	const CANDIDATE_PROBES: usize = 16;
	/// The halvings that find how far one piece reaches.
	const REACH_STEPS: usize = 12;
	/// A span shorter than this is kept whatever its error, which bounds a
	/// curve no piece approaches, ie one that jumps.
	const MIN_SPAN: f32 = 1e-6;
	/// The control times the search for a piece begins at: even, a steep
	/// end, a steep start, and steep in the middle.
	const SEARCH_STARTS: [Vec2; 4] = [
		Vec2::new(0.35, 0.65),
		Vec2::new(0.6, 0.95),
		Vec2::new(0.05, 0.4),
		Vec2::new(0.6, 0.4),
	];
	/// The first and last step of that search.
	const SEARCH_STEPS: (f32, f32) = (0.2, 2e-3);
	/// The samples across the unit interval a turn is looked for between.
	const SCAN_STEPS: usize = 128;
	/// A change in value smaller than this is rounding, never a turn.
	const NOISE: f32 = 1e-5;
	/// A rise smaller than this is no rise, its piece a constant.
	const FLAT: f32 = 1e-6;

	/// A fit of [`ControlBounds::Unit`] pieces at the default tolerance.
	pub fn unit() -> Self {
		Self {
			tolerance: Self::DEFAULT_TOLERANCE,
			bounds: ControlBounds::Unit,
		}
	}

	/// A fit of [`ControlBounds::Free`] pieces at the default tolerance.
	pub fn free() -> Self {
		Self {
			bounds: ControlBounds::Free,
			..Self::unit()
		}
	}

	/// A fit of [`ControlBounds::Straight`] pieces at the default tolerance.
	pub fn straight() -> Self {
		Self {
			bounds: ControlBounds::Straight,
			..Self::unit()
		}
	}

	/// This fit at `tolerance`.
	pub fn with_tolerance(self, tolerance: f32) -> Self {
		Self { tolerance, ..self }
	}

	/// The pieces of `curve` over the unit interval, one ending on each of
	/// `kinks`.
	pub(crate) fn pieces(
		&self,
		curve: &impl Curve<f32>,
		kinks: &[f32],
	) -> Vec<EasePiece> {
		// 1. cut at every kink
		let mut cuts = kinks
			.iter()
			.copied()
			.filter(|time| *time > 0. && *time < 1.)
			.chain([0., 1.])
			.collect::<Vec<_>>();
		cuts.sort_by(f32::total_cmp);
		cuts.dedup();

		// 2. where a piece may not overshoot, cut at every turn too, so
		// each span only rises or only falls
		if self.bounds == ControlBounds::Unit {
			let turns = cuts
				.windows(2)
				.flat_map(|span| Self::turns(curve, span[0], span[1]))
				.collect::<Vec<_>>();
			cuts.extend(turns);
			cuts.sort_by(f32::total_cmp);
		}

		// 3. fit each span with the fewest pieces
		cuts.windows(2)
			.flat_map(|span| self.fit_span(curve, span[0], span[1]))
			.collect()
	}

	/// The one piece covering all of `curve`, where one is close enough.
	pub(crate) fn whole(&self, curve: &impl Curve<f32>) -> Option<EasePiece> {
		let (piece, error) = self.closest(curve, 0., 1.);
		(error <= self.tolerance).then_some(piece)
	}

	/// The pieces covering `start..end`, each reaching as far as one within
	/// the tolerance can.
	fn fit_span(
		&self,
		curve: &impl Curve<f32>,
		mut start: f32,
		end: f32,
	) -> Vec<EasePiece> {
		let mut pieces = Vec::new();
		loop {
			let (piece, error) = self.closest(curve, start, end);
			if error <= self.tolerance || end - start <= Self::MIN_SPAN {
				pieces.push(piece);
				return pieces;
			}
			let mut reached = None;
			let (mut near, mut far) = (start, end);
			for _ in 0..Self::REACH_STEPS {
				let middle = (near + far) / 2.;
				let (piece, error) = self.closest(curve, start, middle);
				match error <= self.tolerance {
					true => {
						near = middle;
						reached = Some(piece);
					}
					false => far = middle,
				}
			}
			// nothing reached is a jump, crossed by the shortest span tried
			let piece =
				reached.unwrap_or_else(|| self.closest(curve, start, far).0);
			start = piece.to.time;
			pieces.push(piece);
		}
	}

	/// The piece over `start..end` sitting closest to `curve`, and how far
	/// that is.
	fn closest(
		&self,
		curve: &impl Curve<f32>,
		start: f32,
		end: f32,
	) -> (EasePiece, f32) {
		let measured = |piece: EasePiece| {
			let error = (1..Self::PROBES)
				.map(|probe| {
					start + (end - start) * probe as f32 / Self::PROBES as f32
				})
				.map(|time| {
					(piece.sample(time) - curve.sample_clamped(time)).abs()
				})
				.fold(0., f32::max);
			(piece, error)
		};
		let knot = |time: f32| EaseKnot {
			time,
			value: curve.sample_clamped(time),
		};
		let straight = EasePiece::linear(knot(start), knot(end));
		let rise = straight.to.value - straight.from.value;
		if self.bounds == ControlBounds::Straight || rise.abs() < Self::FLAT {
			return measured(straight);
		}

		// the curve itself wherever that is a cubic
		let exact = measured(EasePiece {
			controls: self.exact_controls(|along| {
				(knot(start + (end - start) * along).value
					- straight.from.value)
					/ rise
			}),
			..straight
		});
		if exact.1 <= self.tolerance {
			return exact;
		}
		// otherwise free the control times
		let mut best = exact;
		for times in Self::SEARCH_STARTS {
			let controls = self.search_controls(times, |along| {
				(knot(start + (end - start) * along).value
					- straight.from.value)
					/ rise
			});
			let found = measured(EasePiece {
				controls,
				..straight
			});
			if found.1 < best.1 {
				best = found;
			}
			if best.1 <= self.tolerance {
				break;
			}
		}
		best
	}

	/// The controls of the one cubic run evenly through `share`, the share
	/// of a span's rise at a share of its time, at its ends, a third and two
	/// thirds.
	fn exact_controls(&self, share: impl Fn(f32) -> f32) -> [Vec2; 2] {
		let times = EasePiece::LINEAR.map(|control| control.x);
		let [first, second] = times.map(share);
		let (first, second) = (9. * first - 1. / 3., 9. * second - 8. / 3.);
		[
			Vec2::new(times[0], self.bound((2. * first - second) / 6.)),
			Vec2::new(times[1], self.bound((2. * second - first) / 6.)),
		]
	}

	/// The controls closest to `share`, stepping the two control times from
	/// `times` while that helps, the values being solved for at each step.
	fn search_controls(
		&self,
		mut times: Vec2,
		share: impl Fn(f32) -> f32,
	) -> [Vec2; 2] {
		let (mut step, last_step) = Self::SEARCH_STEPS;
		let (mut best, mut error) = self.solve_values(times, &share);
		while step > last_step {
			let improved = [Vec2::X, Vec2::NEG_X, Vec2::Y, Vec2::NEG_Y]
				.into_iter()
				.chain([Vec2::ONE, Vec2::NEG_ONE])
				.chain([Vec2::new(1., -1.), Vec2::new(-1., 1.)])
				.map(|direction| {
					(times + direction * step).clamp(Vec2::ZERO, Vec2::ONE)
				})
				.filter(|next| *next != times)
				.map(|next| (next, self.solve_values(next, &share)))
				.min_by(|(_, left), (_, right)| left.1.total_cmp(&right.1))
				.filter(|(_, (_, next_error))| *next_error < error);
			match improved {
				Some((next, (controls, next_error))) => {
					(times, best, error) = (next, controls, next_error);
				}
				None => step /= 2.,
			}
		}
		best
	}

	/// The controls at `times` whose values sit closest to `share` by least
	/// squares, and the furthest they are from it.
	fn solve_values(
		&self,
		times: Vec2,
		share: impl Fn(f32) -> f32,
	) -> ([Vec2; 2], f32) {
		// how much each control weighs at a param, and what is left for both
		// to make up
		let probes: [(f32, f32, f32); Self::CANDIDATE_PROBES] =
			core::array::from_fn(|index| {
				let param =
					(index + 1) as f32 / (Self::CANDIDATE_PROBES + 1) as f32;
				let time = EasePiece::bezier(param, times.x, times.y);
				let rest = 1. - param;
				(
					3. * rest * rest * param,
					3. * rest * param * param,
					share(time) - param * param * param,
				)
			});
		let sum = |func: fn(&(f32, f32, f32)) -> f32| {
			probes.iter().map(func).sum::<f32>()
		};
		let first_first = sum(|(first, _, _)| first * first);
		let first_second = sum(|(first, second, _)| first * second);
		let second_second = sum(|(_, second, _)| second * second);
		let first_left = sum(|(first, _, left)| first * left);
		let second_left = sum(|(_, second, left)| second * left);

		let scale = first_first * second_second - first_second * first_second;
		let mut first = self.bound(
			(first_left * second_second - second_left * first_second) / scale,
		);
		// each again given the other, as a bound may have moved it
		let second =
			self.bound((second_left - first_second * first) / second_second);
		first = self.bound((first_left - first_second * second) / first_first);

		let error = probes
			.iter()
			.map(|(first_weight, second_weight, left)| {
				(first_weight * first + second_weight * second - left).abs()
			})
			.fold(0., f32::max);
		(
			[Vec2::new(times.x, first), Vec2::new(times.y, second)],
			error,
		)
	}

	/// A control value held to what this fit's bounds allow.
	fn bound(&self, control: f32) -> f32 {
		match self.bounds {
			ControlBounds::Unit => control.clamp(0., 1.),
			ControlBounds::Free | ControlBounds::Straight => control,
		}
	}

	/// The times within `start..end` at which `curve` turns from rising to
	/// falling or back.
	fn turns(curve: &impl Curve<f32>, start: f32, end: f32) -> Vec<f32> {
		let steps = ops::ceil((end - start) * Self::SCAN_STEPS as f32).max(8.);
		let time = |step: usize| start + (end - start) * step as f32 / steps;
		let mut turns = Vec::new();
		// the direction of the last step that moved, and where it ended
		let mut heading = 0.;
		let mut moved_at = 0;
		let mut last = curve.sample_clamped(start);
		for step in 1..=steps as usize {
			let value = curve.sample_clamped(time(step));
			let change = value - last;
			last = value;
			if change.abs() <= Self::NOISE {
				continue;
			}
			if heading != 0. && change.signum() != heading {
				// the turn lies after the last step that moved the old way
				turns.push(Self::extreme(
					curve,
					time(moved_at.max(1) - 1),
					time(step),
					heading > 0.,
				));
			}
			heading = change.signum();
			moved_at = step;
		}
		turns
			.into_iter()
			.filter(|turn| *turn > start && *turn < end)
			.collect()
	}

	/// The time of the one peak of `curve` within `low..high`, or of its one
	/// trough.
	fn extreme(
		curve: &impl Curve<f32>,
		mut low: f32,
		mut high: f32,
		peak: bool,
	) -> f32 {
		for _ in 0..32 {
			let third = (high - low) / 3.;
			let (left, right) = (low + third, high - third);
			let rising =
				curve.sample_clamped(left) < curve.sample_clamped(right);
			match rising == peak {
				true => low = left,
				false => high = right,
			}
		}
		(low + high) / 2.
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	/// Every ease a spline can say.
	const EASES: [EaseFunction; 38] = [
		EaseFunction::Linear,
		EaseFunction::QuadraticIn,
		EaseFunction::QuadraticOut,
		EaseFunction::QuadraticInOut,
		EaseFunction::CubicIn,
		EaseFunction::CubicOut,
		EaseFunction::CubicInOut,
		EaseFunction::QuarticIn,
		EaseFunction::QuarticOut,
		EaseFunction::QuarticInOut,
		EaseFunction::QuinticIn,
		EaseFunction::QuinticOut,
		EaseFunction::QuinticInOut,
		EaseFunction::SmoothStepIn,
		EaseFunction::SmoothStepOut,
		EaseFunction::SmoothStep,
		EaseFunction::SmootherStepIn,
		EaseFunction::SmootherStepOut,
		EaseFunction::SmootherStep,
		EaseFunction::SineIn,
		EaseFunction::SineOut,
		EaseFunction::SineInOut,
		EaseFunction::CircularIn,
		EaseFunction::CircularOut,
		EaseFunction::CircularInOut,
		EaseFunction::ExponentialIn,
		EaseFunction::ExponentialOut,
		EaseFunction::ExponentialInOut,
		EaseFunction::ElasticIn,
		EaseFunction::ElasticOut,
		EaseFunction::ElasticInOut,
		EaseFunction::BackIn,
		EaseFunction::BackOut,
		EaseFunction::BackInOut,
		EaseFunction::BounceIn,
		EaseFunction::BounceOut,
		EaseFunction::BounceInOut,
		EaseFunction::Elastic(12.),
	];

	fn spline(ease: EaseFunction, fit: EaseFit) -> EaseSpline {
		EaseSpline::of_ease(ease, &fit).unwrap()
	}

	/// The furthest `spline` sits from `ease`, over a thousand samples.
	fn max_error(spline: &EaseSpline, ease: EaseFunction) -> f32 {
		(0..=1000)
			.map(|sample| sample as f32 / 1000.)
			.map(|time| (spline.sample(time) - ease.sample_clamped(time)).abs())
			.fold(0., f32::max)
	}

	fn controls(ease: EaseFunction, fit: EaseFit) -> Vec<[Vec2; 2]> {
		spline(ease, fit)
			.pieces()
			.iter()
			.map(|piece| piece.controls)
			.collect()
	}

	#[beet_core::test]
	fn cubics_are_one_exact_piece() {
		for (ease, [first, second]) in [
			(EaseFunction::QuadraticIn, [0., 1. / 3.]),
			(EaseFunction::QuadraticOut, [2. / 3., 1.]),
			(EaseFunction::CubicIn, [0., 0.]),
			(EaseFunction::CubicOut, [1., 1.]),
			(EaseFunction::SmoothStep, [0., 1.]),
		] {
			let found = controls(ease, EaseFit::unit());
			found.len().xpect_eq(1);
			found[0][0].y.xpect_close_within(first, 1e-4);
			found[0][1].y.xpect_close_within(second, 1e-4);
			max_error(&spline(ease, EaseFit::unit()), ease)
				.xpect_less_than(1e-5);
		}
	}

	#[beet_core::test]
	fn linear_needs_no_bezier() {
		spline(EaseFunction::Linear, EaseFit::unit())
			.is_linear()
			.xpect_true();
		spline(EaseFunction::QuadraticIn, EaseFit::unit())
			.is_linear()
			.xpect_false();
	}

	#[beet_core::test]
	fn cuts_at_each_formula() {
		let two = spline(EaseFunction::CubicInOut, EaseFit::unit());
		two.pieces().len().xpect_eq(2);
		two.pieces()[0].to.time.xpect_eq(0.5);
		max_error(&two, EaseFunction::CubicInOut).xpect_less_than(1e-5);

		// four parabolas, all but the first cut again at its peak
		let bounce = spline(EaseFunction::BounceOut, EaseFit::unit());
		bounce.pieces().len().xpect_eq(7);
		max_error(&bounce, EaseFunction::BounceOut).xpect_less_than(1e-4);
	}

	#[beet_core::test]
	fn overshoots_only_where_free() {
		let free = controls(EaseFunction::BackIn, EaseFit::free());
		free.len().xpect_eq(1);
		free[0][1].y.xpect_less_than(0.);

		let unit = controls(EaseFunction::BackIn, EaseFit::unit());
		unit.len().xpect_eq(2);
		unit.iter()
			.flatten()
			.all(|control| (0. ..=1.).contains(&control.y))
			.xpect_true();
		max_error(
			&spline(EaseFunction::BackIn, EaseFit::unit()),
			EaseFunction::BackIn,
		)
		.xpect_less_than(1e-4);
	}

	#[beet_core::test]
	fn every_ease_is_within_tolerance() {
		// every ease sitting too far from its spline, so a failure names them
		let mut strays = Vec::new();
		for fit in [EaseFit::unit(), EaseFit::free(), EaseFit::straight()] {
			for ease in EASES {
				let spline = spline(ease, fit);
				let error = max_error(&spline, ease);
				// a spline is fitted at fewer samples than it is measured at
				if error > fit.tolerance * 1.5 {
					strays.push(format!(
						"{:?} {ease:?}: {} pieces, error {error:.5}",
						fit.bounds,
						spline.pieces().len()
					));
				}
			}
		}
		strays.xpect_empty();
	}

	/// The case for free control times, the pieces each ease took with them
	/// fixed beside it.
	#[beet_core::test]
	fn free_times_need_few_pieces() {
		for (ease, most) in [
			// 16
			(EaseFunction::CircularIn, 1),
			// 28
			(EaseFunction::CircularInOut, 2),
			// 4
			(EaseFunction::SineInOut, 1),
			// 6
			(EaseFunction::SmootherStep, 2),
			// 8
			(EaseFunction::QuinticInOut, 4),
			// 14
			(EaseFunction::ElasticIn, 8),
		] {
			let spline = spline(ease, EaseFit::unit());
			(ease, spline.pieces().len() <= most).xpect_eq((ease, true));
			spline
				.pieces()
				.iter()
				.flat_map(|piece| piece.controls)
				.all(|control| {
					(Vec2::ZERO.cmple(control) & control.cmple(Vec2::ONE)).all()
				})
				.xpect_true();
		}
	}

	#[beet_core::test]
	fn bounds_a_jump() {
		let jump = FunctionCurve::new(Interval::UNIT, |time: f32| {
			if time < 0.3 { 0. } else { 1. }
		});
		let spline = EaseSpline::fit(&jump, &[], &EaseFit::unit());
		spline.pieces().len().xpect_less_than(12);
		spline.sample(0.29).xpect_close_within(0., 1e-3);
		spline.sample(0.31).xpect_close_within(1., 1e-3);
	}

	#[beet_core::test]
	fn refuses_steps() {
		EaseSpline::of_ease(
			EaseFunction::Steps(4, JumpAt::End),
			&EaseFit::default(),
		)
		.unwrap_err()
		.to_string()
		.xpect_contains("jumps");
	}
}
