use crate::prelude::*;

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
}

impl Default for EaseFit {
	fn default() -> Self { Self::unit() }
}

impl EaseFit {
	/// The tolerance of a fit that names none.
	pub const DEFAULT_TOLERANCE: f32 = 1e-3;
	/// How many times a span is halved before its piece is kept whatever
	/// its error, which bounds a curve no bezier approaches, ie one that
	/// jumps. A vertical tangent, ie `CircularIn`'s end, needs most of them.
	const MAX_HALVINGS: u32 = 16;
	/// The samples a piece's error is measured at.
	const PROBES: usize = 16;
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

		// 3. fit each span, halving any that sits too far from the curve
		let mut pieces = Vec::new();
		for span in cuts.windows(2) {
			self.fit_span(curve, span[0], span[1], 0, &mut pieces);
		}
		pieces
	}

	/// Fits one piece to `start..end`, or its two halves where one piece
	/// sits further from the curve than the tolerance.
	fn fit_span(
		&self,
		curve: &impl Curve<f32>,
		start: f32,
		end: f32,
		halvings: u32,
		pieces: &mut Vec<EasePiece>,
	) {
		let piece = self.piece(curve, start, end);
		let error = (1..Self::PROBES)
			.map(|probe| {
				start + (end - start) * probe as f32 / Self::PROBES as f32
			})
			.map(|time| (piece.sample(time) - curve.sample_clamped(time)).abs())
			.fold(0., f32::max);
		if error <= self.tolerance || halvings >= Self::MAX_HALVINGS {
			pieces.push(piece);
			return;
		}
		let middle = (start + end) / 2.;
		self.fit_span(curve, start, middle, halvings + 1, pieces);
		self.fit_span(curve, middle, end, halvings + 1, pieces);
	}

	/// The one cubic through `curve` at `start`, `end` and the two control
	/// times between, which is `curve` itself wherever that is a cubic.
	fn piece(&self, curve: &impl Curve<f32>, start: f32, end: f32) -> EasePiece {
		let knot = |time: f32| EaseKnot {
			time,
			value: curve.sample_clamped(time),
		};
		let (from, to) = (knot(start), knot(end));
		let rise = to.value - from.value;
		if rise.abs() < Self::FLAT {
			return EasePiece::linear(from, to);
		}
		// the share of the rise covered by each control time, then the two
		// control values a bezier needs to pass through both
		let [first, second] = EasePiece::CONTROL_TIMES.map(|along| {
			(knot(start + (end - start) * along).value - from.value) / rise
		});
		let (first, second) = (9. * first - 1. / 3., 9. * second - 8. / 3.);
		let controls = [(2. * first - second) / 6., (2. * second - first) / 6.]
			.map(|control| match self.bounds {
				ControlBounds::Unit => control.clamp(0., 1.),
				ControlBounds::Free => control,
			});
		EasePiece { from, to, controls }
	}

	/// The times within `start..end` at which `curve` turns from rising to
	/// falling or back.
	fn turns(curve: &impl Curve<f32>, start: f32, end: f32) -> Vec<f32> {
		let steps = ((end - start) * Self::SCAN_STEPS as f32).ceil().max(8.);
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

	fn controls(ease: EaseFunction, fit: EaseFit) -> Vec<[f32; 2]> {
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
			found[0][0].xpect_close_within(first, 1e-4);
			found[0][1].xpect_close_within(second, 1e-4);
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
		free[0][1].xpect_less_than(0.);

		let unit = controls(EaseFunction::BackIn, EaseFit::unit());
		unit.len().xpect_eq(2);
		unit.iter()
			.flatten()
			.all(|control| (0. ..=1.).contains(control))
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
		for fit in [EaseFit::unit(), EaseFit::free()] {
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
