//! Float math with no `std`, where `f64::round` and its kin are not in core.
//!
//! Each function is ported from [`libm`](https://github.com/rust-lang/libm)
//! (MIT), which is not a dependency: copy a function in as a caller needs it,
//! rather than linking the crate for one or two. Callers use these on every
//! target, so a build with `std` and one without round the same way.
//!
//! ```
//! # use beet_core::prelude::*;
//! math_ext::round(2.5).xpect_eq(3.);
//! math_ext::fract(-1.25).xpect_eq(-0.25);
//! ```

/// The sign bit of an `f64`.
const SIGN: u64 = 1 << 63;

/// `x` with its fractional part dropped, rounding toward zero, ie
/// `f64::trunc`. Ported from `libm`'s `trunc`.
pub fn trunc(x: f64) -> f64 {
	let mut bits = x.to_bits();
	// the exponent, offset so a value below one is under 12 and an integral
	// one, NaN and infinity at or over 64
	let mut exponent = (bits >> 52 & 0x7ff) as i64 - 0x3ff + 12;
	if exponent >= 52 + 12 {
		return x;
	}
	if exponent < 12 {
		exponent = 1;
	}
	// the mantissa bits below the binary point
	let fraction = u64::MAX >> exponent;
	if bits & fraction == 0 {
		return x;
	}
	bits &= !fraction;
	f64::from_bits(bits)
}

/// `x` rounded to the nearest integer, a half away from zero, ie
/// `f64::round`. Ported from `libm`'s `round`.
pub fn round(x: f64) -> f64 {
	// just under a half, so a value a half below an odd integer is not
	// carried past it by the addition's own rounding
	let half = f64::from_bits(
		(0.5 - 0.25 * f64::EPSILON).to_bits() & !SIGN | x.to_bits() & SIGN,
	);
	trunc(x + half)
}

/// The fractional part of `x`, its sign kept, ie `f64::fract`.
pub fn fract(x: f64) -> f64 { x - trunc(x) }

#[cfg(test)]
mod test {
	use super::*;
	use crate::prelude::*;

	/// Each agrees with `std` across halves, signs, sub-one values, the
	/// largest integral values and the non-finite.
	#[crate::test]
	fn agrees_with_std() {
		for x in [
			0.,
			-0.,
			0.4,
			0.5,
			0.49999999999999994,
			1.5,
			2.5,
			-2.5,
			-0.5,
			1.25,
			-1.25,
			1e15 + 0.5,
			4503599627370495.5,
			9007199254740993.,
			f64::MAX,
			f64::MIN,
			f64::INFINITY,
			f64::NEG_INFINITY,
		] {
			trunc(x).to_bits().xpect_eq(x.trunc().to_bits());
			round(x).to_bits().xpect_eq(x.round().to_bits());
			fract(x).to_bits().xpect_eq(x.fract().to_bits());
		}
		trunc(f64::NAN).is_nan().xpect_true();
		round(f64::NAN).is_nan().xpect_true();
	}
}
