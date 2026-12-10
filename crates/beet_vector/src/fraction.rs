use crate::prelude::*;
use core::time::Duration;

/// A share of a whole, zero for none of it and one for all, ie how far
/// through a segment a time is.
///
/// Never clamped by its type: an eased fraction overshoots on purpose, ie
/// [`EaseFunction::BackOut`] passing one before settling on it.
///
/// ```
/// # use beet_vector::prelude::*;
/// # use beet_core::prelude::*;
/// # use core::time::Duration;
/// let half = Fraction::of(Duration::from_secs(1), Duration::from_secs(2));
/// half.xpect_eq(Fraction(0.5));
/// half.eased(EaseFunction::QuadraticIn).xpect_eq(Fraction(0.25));
/// ```
#[derive(
	Debug, Default, Clone, Copy, PartialEq, PartialOrd, Deref, DerefMut, Reflect,
)]
#[reflect(Default)]
pub struct Fraction(pub f32);

impl Fraction {
	/// None of the whole.
	pub const ZERO: Self = Self(0.);
	/// All of the whole.
	pub const ONE: Self = Self(1.);

	/// The share `part` is of `whole`, between zero and one. A `whole` of no
	/// length is over as it begins, so any `part` of it is all of it.
	pub fn of(part: Duration, whole: Duration) -> Self {
		match whole.is_zero() {
			true => Self::ONE,
			false => Self(part.as_secs_f32() / whole.as_secs_f32()).clamped(),
		}
	}

	/// This fraction held between zero and one.
	pub fn clamped(self) -> Self { Self(self.0.clamp(0., 1.)) }

	/// This fraction shaped by `ease`, which may overshoot either end.
	pub fn eased(self, ease: EaseFunction) -> Self {
		Self(ease.sample_clamped(self.0))
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use core::time::Duration;

	#[beet_core::test]
	fn shares_a_duration() {
		let whole = Duration::from_secs(4);
		Fraction::of(Duration::from_secs(1), whole).xpect_eq(Fraction(0.25));
		Fraction::of(Duration::from_secs(9), whole).xpect_eq(Fraction::ONE);
		Fraction::of(Duration::ZERO, Duration::ZERO).xpect_eq(Fraction::ONE);
	}

	#[beet_core::test]
	fn eases_past_one() {
		(*Fraction(0.8).eased(EaseFunction::BackOut)).xpect_greater_than(1.);
	}
}
