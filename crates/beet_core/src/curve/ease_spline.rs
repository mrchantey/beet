use crate::prelude::*;

/// An ease as cubic bezier pieces, what a format animating by keyframes can
/// carry: a knot per key time and a bezier per interval.
///
/// Fitted to a bevy [`EaseFunction`] by [`Self::of_ease`], or to any curve
/// over the unit interval by [`Self::fit`], within the tolerance an
/// [`EaseFit`] names. A polynomial ease of degree three or less is one exact
/// piece, and one made of several is exact with a piece each:
///
/// ```
/// # use beet_core::prelude::*;
/// let spline =
/// 	EaseSpline::of_ease(EaseFunction::CubicInOut, &EaseFit::default()).unwrap();
/// spline.pieces().len().xpect_eq(2);
/// spline.sample(0.25).xpect_close(0.0625);
/// ```
#[derive(Debug, Clone, PartialEq, Reflect, Get)]
pub struct EaseSpline {
	/// The pieces in time order, each beginning on the knot the last ended
	/// on, the first at time zero and the last at time one.
	pieces: Vec<EasePiece>,
}

/// A point an [`EaseSpline`] passes through.
#[derive(Debug, Default, Clone, Copy, PartialEq, Reflect)]
#[reflect(Default)]
pub struct EaseKnot {
	/// How far through the ease, zero to one.
	pub time: f32,
	/// The eased fraction there, which may lie outside zero to one.
	pub value: f32,
}

/// One cubic bezier of an [`EaseSpline`], between two knots, its controls
/// exactly the four numbers of a css `cubic-bezier` or a SMIL `keySplines`.
#[derive(Debug, Clone, Copy, PartialEq, Reflect)]
pub struct EasePiece {
	/// Where the piece begins.
	pub from: EaseKnot,
	/// Where the piece ends.
	pub to: EaseKnot,
	/// The bezier's two controls, each a share of the way from `from` to
	/// `to`, `x` in time and `y` in value. An `x` is always within zero to
	/// one, so the piece has one value at any time.
	pub controls: [Vec2; 2],
}

impl EaseSpline {
	/// Every ease a spline can say, each named once: every
	/// [`EaseFunction`] but [`EaseFunction::Steps`], which jumps, with
	/// [`EaseFunction::Elastic`] at one stiffness.
	pub const EASES: [EaseFunction; 38] = [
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

	/// The spline of `ease`, cut wherever the ease changes from one formula
	/// to another, ie [`EaseFunction::CubicInOut`] at its half.
	///
	/// # Errors
	/// Errors for [`EaseFunction::Steps`], which jumps and so is no spline.
	pub fn of_ease(ease: EaseFunction, fit: &EaseFit) -> Result<Self> {
		if let EaseFunction::Steps(..) = ease {
			bevybail!("{ease:?} jumps between values, so it has no spline");
		}
		Self::fit(&ease, &Self::kinks(ease), fit).xok()
	}

	/// The spline of `curve` over the unit interval. Each of `kinks` is a
	/// time the curve bends sharply at, which a piece is made to end on.
	pub fn fit(curve: &impl Curve<f32>, kinks: &[f32], fit: &EaseFit) -> Self {
		Self {
			pieces: fit.pieces(curve, kinks),
		}
	}

	/// The eased fraction at `time`, held to the spline's ends outside zero
	/// to one.
	pub fn sample(&self, time: f32) -> f32 {
		let time = time.clamp(0., 1.);
		let index = self
			.pieces
			.partition_point(|piece| piece.to.time < time)
			.min(self.pieces.len().saturating_sub(1));
		self.pieces
			.get(index)
			.map(|piece| piece.sample(time))
			.unwrap_or(time)
	}

	/// Every knot in time order: where the first piece begins, then where
	/// each ends.
	pub fn knots(&self) -> impl Iterator<Item = EaseKnot> + '_ {
		self.pieces
			.first()
			.map(|piece| piece.from)
			.into_iter()
			.chain(self.pieces.iter().map(|piece| piece.to))
	}

	/// Whether the spline is a straight line, needing no bezier at all.
	pub fn is_linear(&self) -> bool {
		self.pieces.iter().all(EasePiece::is_linear)
			&& self
				.knots()
				.all(|knot| (knot.value - knot.time).abs() < 1e-4)
	}

	/// The times `ease` changes formula at.
	fn kinks(ease: EaseFunction) -> Vec<f32> {
		/// Where `BounceOut` lands, each bounce a parabola of its own.
		const LANDINGS: [f32; 3] = [4. / 11., 8. / 11., 9. / 10.];
		match ease {
			EaseFunction::QuadraticInOut
			| EaseFunction::CubicInOut
			| EaseFunction::QuarticInOut
			| EaseFunction::QuinticInOut
			| EaseFunction::CircularInOut
			| EaseFunction::ExponentialInOut
			| EaseFunction::ElasticInOut
			| EaseFunction::BackInOut => vec![0.5],
			EaseFunction::BounceOut => LANDINGS.to_vec(),
			EaseFunction::BounceIn => {
				LANDINGS.iter().rev().map(|time| 1. - time).collect()
			}
			// a bounce in over the first half, a bounce out over the second
			EaseFunction::BounceInOut => LANDINGS
				.iter()
				.rev()
				.map(|time| (1. - time) / 2.)
				.chain([0.5])
				.chain(LANDINGS.iter().map(|time| (1. + time) / 2.))
				.collect(),
			_ => Vec::new(),
		}
	}
}

impl Curve<f32> for EaseSpline {
	fn domain(&self) -> Interval { Interval::UNIT }

	fn sample_unchecked(&self, time: f32) -> f32 { self.sample(time) }
}

impl EasePiece {
	/// The controls of a straight line run evenly, whose times a polynomial
	/// of degree three or less is exact at.
	pub const LINEAR: [Vec2; 2] = [Vec2::splat(1. / 3.), Vec2::splat(2. / 3.)];

	/// The one piece saying the whole of `ease`, `None` where no one piece
	/// is within `fit`'s tolerance of it.
	///
	/// ```
	/// # use beet_core::prelude::*;
	/// let whole = |ease| EasePiece::of_ease(ease, &EaseFit::free());
	/// whole(EaseFunction::BackOut).xpect_some();
	/// whole(EaseFunction::BounceOut).xpect_none();
	/// ```
	pub fn of_ease(ease: EaseFunction, fit: &EaseFit) -> Option<Self> {
		fit.whole(&ease)
	}

	/// The straight piece between two knots.
	pub fn linear(from: EaseKnot, to: EaseKnot) -> Self {
		Self {
			from,
			to,
			controls: Self::LINEAR,
		}
	}

	/// The eased fraction at `time`, held to the piece's ends outside it.
	pub fn sample(&self, time: f32) -> f32 {
		let span = self.to.time - self.from.time;
		let along = match span > 0. {
			true => ((time - self.from.time) / span).clamp(0., 1.),
			false => 1.,
		};
		let [first, second] = self.controls;
		let share = Self::bezier(
			Self::solve(along, first.x, second.x),
			first.y,
			second.y,
		);
		self.from.value + (self.to.value - self.from.value) * share
	}

	/// Whether the piece is a straight line between its knots, both controls
	/// lying on it.
	pub fn is_linear(&self) -> bool {
		self.from.value == self.to.value
			|| self
				.controls
				.iter()
				.all(|control| (control.x - control.y).abs() < 1e-4)
	}

	/// One coordinate of the bezier from zero to one, at `param`.
	pub(super) fn bezier(param: f32, first: f32, second: f32) -> f32 {
		let rest = 1. - param;
		3. * rest * rest * param * first
			+ 3. * rest * param * param * second
			+ param * param * param
	}

	/// The param at which the bezier's time is `along`, by Newton's method
	/// held within a shrinking bracket, since the time may stand still.
	fn solve(along: f32, first: f32, second: f32) -> f32 {
		let (mut low, mut high, mut param) = (0., 1., along);
		for _ in 0..32 {
			let error = Self::bezier(param, first, second) - along;
			if error.abs() <= f32::EPSILON {
				break;
			}
			match error > 0. {
				true => high = param,
				false => low = param,
			}
			let rest = 1. - param;
			let slope = 3. * rest * rest * first
				+ 6. * rest * param * (second - first)
				+ 3. * param * param * (1. - second);
			let next = param - error / slope;
			// a step leaving the bracket, or no number at all, is halved
			param = match next > low && next < high {
				true => next,
				false => (low + high) / 2.,
			};
		}
		param
	}
}
