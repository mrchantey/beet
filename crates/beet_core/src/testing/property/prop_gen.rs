use crate::prelude::*;

/// The source of made-up values a property test draws from: a reproducible
/// [`FastRandom`] and a `size` budget bounding how large a generated string or
/// collection may be.
///
/// Seeded from a `u64`, so the same seed yields the same values on every run
/// and every target ([`FastRandom`] pins its algorithm). A landing seeds it
/// the same way each time; the night seeds it from entropy and prints the
/// seed, so a failure it finds is reproducible.
pub struct PropGen {
	rng: FastRandom,
	size: usize,
}

impl PropGen {
	/// A generator seeded with `seed`, bounding a string or collection to
	/// `size` elements.
	pub fn new(seed: u64, size: usize) -> Self {
		Self {
			rng: FastRandom::from_seed(seed),
			size,
		}
	}

	/// The string/collection length budget.
	pub fn size(&self) -> usize { self.size }

	/// A uniform `u64`, the primitive the leaf generators build on.
	pub fn next_u64(&mut self) -> u64 { self.rng.random() }

	/// A value uniformly in `0..end`, or 0 when `end` is 0.
	pub fn below(&mut self, end: usize) -> usize {
		if end == 0 {
			0
		} else {
			self.rng.random_range(0..end)
		}
	}

	/// True with probability `numerator / denominator`.
	pub fn ratio(&mut self, numerator: u32, denominator: u32) -> bool {
		self.rng.random_ratio(numerator, denominator)
	}

	/// A coin flip.
	pub fn bool(&mut self) -> bool { self.rng.random_bool(0.5) }
}
