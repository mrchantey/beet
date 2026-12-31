use super::PropGen;
use crate::prelude::*;

/// A value a property test can make up and cut down.
///
/// [`arbitrary`](Self::arbitrary) draws one from the generator;
/// [`shrink`](Self::shrink) returns smaller candidates to try when a case
/// fails, so the runner can report the simplest input that still breaks the
/// rule rather than the first random one it hit.
pub trait Arbitrary: Sized + Clone + core::fmt::Debug {
	/// Makes up one value from the generator.
	fn arbitrary(source: &mut PropGen) -> Self;

	/// Smaller candidates to try, simplest first. The default shrinks to
	/// nothing, which leaves the first failing value as the report.
	fn shrink(&self) -> Vec<Self> { Vec::new() }
}

impl Arbitrary for bool {
	fn arbitrary(source: &mut PropGen) -> Self { source.bool() }
	fn shrink(&self) -> Vec<Self> {
		// false is the simpler of the two.
		if *self { vec![false] } else { vec![] }
	}
}

macro_rules! unsigned_arbitrary {
	($($ty:ty),*) => {$(
		impl Arbitrary for $ty {
			fn arbitrary(source: &mut PropGen) -> Self {
				// a quarter of the time an edge value, else uniform, so the
				// corners get hit far more often than chance would hit them.
				match source.below(4) {
					0 => 0,
					1 => 1,
					2 => <$ty>::MAX,
					_ => source.next_u64() as $ty,
				}
			}
			fn shrink(&self) -> Vec<Self> {
				// Zero and the halfway point jump most of the distance fast;
				// one less then creeps the last steps onto the exact boundary
				// a rule crosses, so the report lands on it, not near it.
				if *self == 0 {
					return Vec::new();
				}
				let mut out = vec![0];
				let half = self / 2;
				if half != 0 {
					out.push(half);
				}
				let less = self - 1;
				if less != 0 && less != half {
					out.push(less);
				}
				out
			}
		}
	)*};
}
unsigned_arbitrary!(u8, u16, u32, u64, usize);

macro_rules! signed_arbitrary {
	($($ty:ty),*) => {$(
		impl Arbitrary for $ty {
			fn arbitrary(source: &mut PropGen) -> Self {
				match source.below(6) {
					0 => 0,
					1 => 1,
					2 => -1,
					3 => <$ty>::MAX,
					4 => <$ty>::MIN,
					_ => source.next_u64() as $ty,
				}
			}
			fn shrink(&self) -> Vec<Self> {
				if *self == 0 {
					return Vec::new();
				}
				let mut out = vec![0];
				let half = self / 2;
				if half != 0 {
					out.push(half);
				}
				// one step toward zero, so the creep reaches the boundary from
				// either side.
				let nearer = if *self > 0 { self - 1 } else { self + 1 };
				if nearer != 0 && nearer != half {
					out.push(nearer);
				}
				// a negative value also shrinks to its magnitude, which reads
				// simpler and often fails the same way.
				if *self < 0 {
					let magnitude = self.wrapping_neg();
					if magnitude != nearer {
						out.push(magnitude);
					}
				}
				out
			}
		}
	)*};
}
signed_arbitrary!(i8, i16, i32, i64, isize);

macro_rules! float_arbitrary {
	($($ty:ty => $bits:ty),*) => {$(
		impl Arbitrary for $ty {
			fn arbitrary(source: &mut PropGen) -> Self {
				match source.below(6) {
					0 => 0.0,
					1 => 1.0,
					2 => -1.0,
					3 => <$ty>::NAN,
					4 => <$ty>::INFINITY,
					// any bit pattern, so subnormals and the odd NaN turn up.
					_ => <$ty>::from_bits(source.next_u64() as $bits),
				}
			}
			fn shrink(&self) -> Vec<Self> {
				let mut out = Vec::new();
				if self.is_finite() && *self != 0.0 {
					out.push(0.0);
					let truncated = self.trunc();
					if truncated != *self {
						out.push(truncated);
					}
				}
				out
			}
		}
	)*};
}
float_arbitrary!(f32 => u32, f64 => u64);

/// Characters that bite a terminal or a parser: an escape, a bell, a delete,
/// a null, the segment breaks, a bidi override, a zero-width space, a
/// combining mark, a soft hyphen, a byte-order mark.
const BITING_CHARS: &[char] = &[
	'\u{1b}', '\u{7}', '\u{7f}', '\u{0}', '\n', '\t', '\r', '\u{202e}',
	'\u{200f}', '\u{2066}', '\u{200b}', '\u{301}', '\u{ad}', '\u{feff}',
];

impl Arbitrary for char {
	fn arbitrary(source: &mut PropGen) -> Self {
		// a quarter of the time a character known to bite, so a rule about
		// what may reach the terminal is exercised hard rather than by luck.
		if source.ratio(1, 4) {
			BITING_CHARS[source.below(BITING_CHARS.len())]
		} else {
			loop {
				let code = (source.next_u64() as u32) % 0x11_0000;
				if let Some(ch) = char::from_u32(code) {
					return ch;
				}
			}
		}
	}

	fn shrink(&self) -> Vec<Self> {
		let mut out = Vec::new();
		if *self != 'a' {
			out.push('a');
		}
		let code = *self as u32;
		if code > 0x20
			&& let Some(ch) = char::from_u32(code / 2)
			&& ch != *self
		{
			out.push(ch);
		}
		out
	}
}

impl Arbitrary for String {
	fn arbitrary(source: &mut PropGen) -> Self {
		let len = source.below(source.size() + 1);
		(0..len).map(|_| char::arbitrary(source)).collect()
	}

	fn shrink(&self) -> Vec<Self> {
		let chars: Vec<char> = self.chars().collect();
		if chars.is_empty() {
			return Vec::new();
		}
		let mut out = Vec::new();
		// bisect: drop the first half, then the second half.
		if chars.len() > 1 {
			let mid = chars.len() / 2;
			out.push(chars[mid..].iter().collect());
			out.push(chars[..mid].iter().collect());
		}
		// drop one character at a time.
		for idx in 0..chars.len() {
			let mut shorter = chars.clone();
			shorter.remove(idx);
			out.push(shorter.into_iter().collect());
		}
		// simplify the first character that can be simplified.
		for idx in 0..chars.len() {
			if let Some(simpler) = chars[idx].shrink().into_iter().next() {
				let mut replaced = chars.clone();
				replaced[idx] = simpler;
				out.push(replaced.into_iter().collect());
				break;
			}
		}
		out
	}
}

impl Arbitrary for SmolStr {
	fn arbitrary(source: &mut PropGen) -> Self {
		String::arbitrary(source).into()
	}
	fn shrink(&self) -> Vec<Self> {
		self.to_string()
			.shrink()
			.into_iter()
			.map(Into::into)
			.collect()
	}
}

impl<T: Arbitrary> Arbitrary for Option<T> {
	fn arbitrary(source: &mut PropGen) -> Self {
		// None is the simpler case, so lean toward Some while generating.
		if source.ratio(1, 4) {
			None
		} else {
			Some(T::arbitrary(source))
		}
	}
	fn shrink(&self) -> Vec<Self> {
		match self {
			None => Vec::new(),
			Some(value) => core::iter::once(None)
				.chain(value.shrink().into_iter().map(Some))
				.collect(),
		}
	}
}

impl<T: Arbitrary> Arbitrary for Vec<T> {
	fn arbitrary(source: &mut PropGen) -> Self {
		let len = source.below(source.size() + 1);
		(0..len).map(|_| T::arbitrary(source)).collect()
	}
	fn shrink(&self) -> Vec<Self> {
		if self.is_empty() {
			return Vec::new();
		}
		let mut out = Vec::new();
		// bisect the vec.
		if self.len() > 1 {
			let mid = self.len() / 2;
			out.push(self[mid..].to_vec());
			out.push(self[..mid].to_vec());
		}
		// drop one element at a time.
		for idx in 0..self.len() {
			let mut shorter = self.clone();
			shorter.remove(idx);
			out.push(shorter);
		}
		out
	}
}

macro_rules! tuple_arbitrary {
	($($name:ident => $idx:tt),+) => {
		impl<$($name: Arbitrary),+> Arbitrary for ($($name,)+) {
			fn arbitrary(source: &mut PropGen) -> Self {
				($($name::arbitrary(source),)+)
			}
			fn shrink(&self) -> Vec<Self> {
				let mut out = Vec::new();
				// shrink one field at a time, holding the rest.
				$(
					for shrunk in self.$idx.shrink() {
						let mut candidate = self.clone();
						candidate.$idx = shrunk;
						out.push(candidate);
					}
				)+
				out
			}
		}
	};
}
tuple_arbitrary!(A => 0, B => 1);
tuple_arbitrary!(A => 0, B => 1, C => 2);
