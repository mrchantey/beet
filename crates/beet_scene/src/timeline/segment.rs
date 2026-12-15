use beet_core::prelude::*;
use bevy::math::TryStableInterpolate;
use core::time::Duration;

/// One eased change of a value: from one value to another over a span of a
/// timeline.
///
/// ```
/// # use beet_scene::prelude::*;
/// # use beet_core::prelude::*;
/// # use core::time::Duration;
/// let segment = Segment::new(Vec2::ZERO, Vec2::new(8., 0.))
/// 	.starting(Duration::from_secs(1))
/// 	.lasting(Duration::from_secs(2));
/// segment.sample(Duration::from_secs(2)).unwrap().xpect_eq(Vec2::new(4., 0.));
/// // held at either end outside its span
/// segment.sample(Duration::from_secs(9)).unwrap().xpect_eq(Vec2::new(8., 0.));
/// ```
#[derive(Debug, Clone, PartialEq, Reflect)]
pub struct Segment<T> {
	/// When the change begins.
	pub start: Duration,
	/// How long the change takes, none at all for a value set at once.
	pub duration: Duration,
	/// The value as the change begins.
	pub from: T,
	/// The value once the change is over.
	pub to: T,
	/// The shape of the change.
	pub ease: EaseFunction,
}

impl<T> Segment<T> {
	/// A linear change from `from` to `to` over [`Self::DEFAULT_DURATION`],
	/// beginning as the timeline does.
	pub fn new(from: T, to: T) -> Self {
		Self {
			start: Duration::ZERO,
			duration: Self::DEFAULT_DURATION,
			from,
			to,
			ease: EaseFunction::Linear,
		}
	}

	/// How long a segment naming no duration takes.
	pub const DEFAULT_DURATION: Duration = Duration::from_secs(1);

	/// This segment beginning at `start`.
	pub fn starting(self, start: Duration) -> Self { Self { start, ..self } }

	/// This segment taking `duration`.
	pub fn lasting(self, duration: Duration) -> Self {
		Self { duration, ..self }
	}

	/// This segment shaped by `ease`.
	pub fn eased(self, ease: EaseFunction) -> Self { Self { ease, ..self } }

	/// When the change is over.
	pub fn end(&self) -> Duration { self.start + self.duration }

	/// How far through the segment `time` is, none of it before its start
	/// and all of it from its end.
	pub fn progress(&self, time: Duration) -> Fraction {
		match time < self.start {
			true => Fraction::ZERO,
			false => Fraction::of(time - self.start, self.duration),
		}
	}
}

impl<T: TryStableInterpolate> Segment<T> {
	/// The value at `time`: `from` itself until the segment starts and `to`
	/// itself once it is over, whatever its ease rounds to there.
	///
	/// # Errors
	/// Errors where the two values cannot be interpolated, ie lengths of
	/// different units.
	pub fn sample(&self, time: Duration) -> Result<T, T::Error> {
		if time < self.start {
			return Ok(self.from.clone());
		}
		if time >= self.end() {
			return Ok(self.to.clone());
		}
		let eased = self.progress(time).eased(self.ease);
		self.from.try_interpolate_stable(&self.to, *eased)
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use core::time::Duration;

	#[beet_core::test]
	fn eases_between_its_values() {
		let segment = Segment::new(0., 100.)
			.starting(Duration::from_secs(2))
			.lasting(Duration::from_secs(4))
			.eased(EaseFunction::QuadraticIn);
		segment.end().xpect_eq(Duration::from_secs(6));
		segment.sample(Duration::from_secs(1)).unwrap().xpect_eq(0.);
		segment
			.sample(Duration::from_secs(4))
			.unwrap()
			.xpect_close(25.);
		segment
			.sample(Duration::from_secs(7))
			.unwrap()
			.xpect_eq(100.);
	}

	#[beet_core::test]
	fn sets_at_once_with_no_duration() {
		let segment = Segment::new(0., 1.)
			.starting(Duration::from_secs(1))
			.lasting(Duration::ZERO);
		segment
			.sample(Duration::from_millis(999))
			.unwrap()
			.xpect_eq(0.);
		segment.sample(Duration::from_secs(1)).unwrap().xpect_eq(1.);
	}

	/// Steps of no count never leave zero, so only the segment lands it.
	#[beet_core::test]
	fn lands_where_its_ease_does_not() {
		Segment::new(0., 7.)
			.eased(EaseFunction::Steps(0, JumpAt::End))
			.sample(Duration::from_secs(1))
			.unwrap()
			.xpect_eq(7.);
	}

	#[beet_core::test]
	fn overshoots_with_its_ease() {
		Segment::new(0., 1.)
			.eased(EaseFunction::BackOut)
			.sample(Duration::from_millis(800))
			.unwrap()
			.xpect_greater_than(1.);
	}
}
