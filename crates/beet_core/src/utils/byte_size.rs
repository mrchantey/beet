use crate::prelude::*;

/// A count of bytes, displayed in the largest binary unit it fills to one
/// decimal.
///
/// ```
/// # use beet_core::prelude::*;
/// ByteSize(512).to_string().xpect_eq("512.0 B");
/// ByteSize(1536).to_string().xpect_eq("1.5 KiB");
/// ByteSize(15_931_539_456).to_string().xpect_eq("14.8 GiB");
/// ```
#[derive(
	Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Reflect,
)]
pub struct ByteSize(pub u64);

impl ByteSize {
	/// Each unit, 1024 of the one before it.
	const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
}

impl core::fmt::Display for ByteSize {
	fn fmt(&self, fmt: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		let mut size = self.0 as f64;
		let mut units = Self::UNITS.iter().peekable();
		while let Some(unit) = units.next() {
			if size < 1024.0 || units.peek().is_none() {
				return write!(fmt, "{size:.1} {unit}");
			}
			size /= 1024.0;
		}
		Ok(())
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	#[crate::test]
	fn takes_the_largest_unit_filled() {
		for (bytes, text) in [
			(0, "0.0 B"),
			(1023, "1023.0 B"),
			(1024, "1.0 KiB"),
			(17_500_000, "16.7 MiB"),
			(1 << 40, "1.0 TiB"),
			// nothing is past the last unit
			(1 << 50, "1024.0 TiB"),
		] {
			ByteSize(bytes).to_string().xpect_eq(text);
		}
	}
}
