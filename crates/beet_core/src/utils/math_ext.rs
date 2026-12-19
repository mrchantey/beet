//! Float math with no `std`, where `f64::round` and its kin are not in core.
//!
//! With the `libm` feature each function calls the [`libm`](https://docs.rs/libm) crate, the one
//! float math bevy uses on every target. Without it each falls back to a port
//! of the same function (MIT), which may lag `libm`'s fixes. Callers use these
//! on every target, so a build with `std` and one without round the same way.
//!
//! ```
//! # use beet_core::prelude::*;
//! math_ext::round(2.5).xpect_eq(3.);
//! math_ext::fract(-1.25).xpect_eq(-0.25);
//! math_ext::floor(-1.25).xpect_eq(-2.);
//! ```

/// `x` with its fractional part dropped, rounding toward zero, ie
/// `f64::trunc`.
pub fn trunc(x: f64) -> f64 {
	#[cfg(feature = "libm")]
	return libm::trunc(x);
	#[cfg(not(feature = "libm"))]
	return ported::trunc(x);
}

/// `x` rounded to the nearest integer, a half away from zero, ie
/// `f64::round`.
pub fn round(x: f64) -> f64 {
	#[cfg(feature = "libm")]
	return libm::round(x);
	#[cfg(not(feature = "libm"))]
	return ported::round(x);
}

/// The fractional part of `x`, its sign kept, ie `f64::fract`.
pub fn fract(x: f64) -> f64 { x - trunc(x) }

/// The largest integer at or below `x`, ie `f64::floor`.
pub fn floor(x: f64) -> f64 {
	#[cfg(feature = "libm")]
	return libm::floor(x);
	#[cfg(not(feature = "libm"))]
	return ported::floor(x);
}

/// `x` raised to the integer power `exponent` by repeated squaring, ie
/// `f64::powi`, exact where every partial product is, as for a power of ten
/// up to `1e22`. `libm` has no integer power, so this is the same everywhere.
pub fn powi(x: f64, exponent: i32) -> f64 {
	let mut base = x;
	let mut remaining = exponent.unsigned_abs();
	let mut result = 1.;
	while remaining > 0 {
		if remaining & 1 == 1 {
			result *= base;
		}
		base *= base;
		remaining >>= 1;
	}
	if exponent < 0 { 1. / result } else { result }
}

/// Ports of `libm`'s functions, used without the `libm` feature and tested
/// with or without it.
#[cfg_attr(feature = "libm", allow(dead_code))]
mod ported {
	/// The sign bit of an `f64`.
	const SIGN: u64 = 1 << 63;

	/// `x` with its fractional part dropped, rounding toward zero, ie
	/// `f64::trunc`.
	pub(super) fn trunc(x: f64) -> f64 {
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
	/// `f64::round`.
	pub(super) fn round(x: f64) -> f64 {
		// just under a half, so a value a half below an odd integer is not
		// carried past it by the addition's own rounding
		let half = f64::from_bits(
			(0.5 - 0.25 * f64::EPSILON).to_bits() & !SIGN | x.to_bits() & SIGN,
		);
		trunc(x + half)
	}

	/// The largest integer at or below `x`, ie `f64::floor`.
	pub(super) fn floor(x: f64) -> f64 {
		let truncated = trunc(x);
		// a negative fraction truncates up, toward zero
		if truncated > x {
			truncated - 1.
		} else {
			truncated
		}
	}
}

#[cfg(test)]
mod test {
	use super::*;
	use crate::prelude::*;

	/// Each, and each port, agrees with `std` across halves, signs, sub-one values, the
	/// largest integral values and the non-finite.
	#[crate::test]
	fn agrees_with_std() {
		type Float = fn(f64) -> f64;
		// each function and its port, as `(trunc, round, floor)`
		let implementations: [(Float, Float, Float); 2] = [
			(trunc, round, floor),
			(ported::trunc, ported::round, ported::floor),
		];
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
			for (trunc, round, floor) in implementations {
				trunc(x).to_bits().xpect_eq(x.trunc().to_bits());
				round(x).to_bits().xpect_eq(x.round().to_bits());
				floor(x).to_bits().xpect_eq(x.floor().to_bits());
			}
			fract(x).to_bits().xpect_eq(x.fract().to_bits());
		}
		for (trunc, round, floor) in implementations {
			trunc(f64::NAN).is_nan().xpect_true();
			round(f64::NAN).is_nan().xpect_true();
			floor(f64::NAN).is_nan().xpect_true();
		}
	}

	#[crate::test]
	fn powi_agrees_with_std() {
		for exponent in -22..=22 {
			powi(10., exponent).xpect_eq(10f64.powi(exponent));
		}
		powi(2., 0).xpect_eq(1.);
		powi(-3., 3).xpect_eq(-27.);
	}
}
