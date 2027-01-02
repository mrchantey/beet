use crate::prelude::*;
use core::fmt;

/// A cap on a string's length, in each unit a vendor or a lexicon counts:
/// the pair every atproto lexicon string limit is expressed as is
/// [`graphemes`](Self::graphemes) and [`bytes`](Self::bytes).
///
/// A unit left out is unlimited, held as [`usize::MAX`] and absent from the
/// serde form.
///
/// ```
/// # use beet_core::prelude::*;
/// let limit = TextLimit {
/// 	utf16: 4,
/// 	..default()
/// };
/// limit.exceeded_by("beet").xpect_none();
/// limit.exceeded_by("beets").unwrap().utf16.xpect_eq(5);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Reflect)]
#[reflect(Debug, Default, PartialEq, Hash)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "serde", serde(default))]
#[cfg_attr(feature = "serde", reflect(Serialize, Deserialize))]
pub struct TextLimit {
	/// The most graphemes, ie the units a reader sees.
	#[reflect(default = "TextLimit::unlimited")]
	#[cfg_attr(
		feature = "serde",
		serde(skip_serializing_if = "TextLimit::is_unlimited")
	)]
	pub graphemes: usize,
	/// The most utf-8 bytes.
	#[reflect(default = "TextLimit::unlimited")]
	#[cfg_attr(
		feature = "serde",
		serde(skip_serializing_if = "TextLimit::is_unlimited")
	)]
	pub bytes: usize,
	/// The most Unicode scalars, ie Rust's [`char`].
	#[reflect(default = "TextLimit::unlimited")]
	#[cfg_attr(
		feature = "serde",
		serde(skip_serializing_if = "TextLimit::is_unlimited")
	)]
	pub chars: usize,
	/// The most utf-16 code units, ie JavaScript's `length`.
	#[reflect(default = "TextLimit::unlimited")]
	#[cfg_attr(
		feature = "serde",
		serde(skip_serializing_if = "TextLimit::is_unlimited")
	)]
	pub utf16: usize,
}

impl TextLimit {
	/// No limit in any unit.
	pub const UNLIMITED: Self = Self {
		graphemes: usize::MAX,
		bytes: usize::MAX,
		chars: usize::MAX,
		utf16: usize::MAX,
	};

	/// The `app.bsky.feed.post.text` limit, 300 graphemes and 3000 bytes:
	/// the whole text of a Bluesky post.
	pub const BSKY_POST_TEXT: Self = Self::new(300, 3000);

	/// A limit of `graphemes` and `bytes`.
	pub const fn new(graphemes: usize, bytes: usize) -> Self {
		Self {
			graphemes,
			bytes,
			..Self::UNLIMITED
		}
	}

	/// The [`TextLength`] of `text` when it exceeds this limit in any unit.
	pub fn exceeded_by(&self, text: &str) -> Option<TextLength> {
		let length = TextLength::of(text);
		(length.graphemes > self.graphemes
			|| length.bytes > self.bytes
			|| length.chars > self.chars
			|| length.utf16 > self.utf16)
			.then_some(length)
	}

	/// `length` in the units this limit caps, ie `301 graphemes and 903 bytes`.
	pub fn describe(&self, length: &TextLength) -> String {
		[
			(self.graphemes, length.graphemes, "graphemes"),
			(self.bytes, length.bytes, "bytes"),
			(self.chars, length.chars, "characters"),
			(self.utf16, length.utf16, "utf-16 units"),
		]
		.into_iter()
		.filter(|(limit, ..)| !Self::is_unlimited(limit))
		.map(|(_, length, unit)| format!("{length} {unit}"))
		.collect::<Vec<_>>()
		.join(" and ")
	}

	fn unlimited() -> usize { usize::MAX }

	fn is_unlimited(limit: &usize) -> bool { *limit == usize::MAX }
}

impl Default for TextLimit {
	fn default() -> Self { Self::UNLIMITED }
}

/// Each unit it caps, ie `300 graphemes and 3000 bytes`.
impl fmt::Display for TextLimit {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		if *self == Self::UNLIMITED {
			return formatter.write_str("unlimited");
		}
		formatter.write_str(&self.describe(&TextLength {
			graphemes: self.graphemes,
			bytes: self.bytes,
			chars: self.chars,
			utf16: self.utf16,
		}))
	}
}

/// A string's length in every unit a [`TextLimit`] caps.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Reflect)]
#[reflect(Debug, Default, PartialEq, Hash)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "serde", reflect(Serialize, Deserialize))]
pub struct TextLength {
	/// The extended grapheme clusters.
	pub graphemes: usize,
	/// The utf-8 bytes.
	pub bytes: usize,
	/// The Unicode scalars.
	pub chars: usize,
	/// The utf-16 code units.
	pub utf16: usize,
}

impl TextLength {
	/// The length of `text`.
	pub fn of(text: &str) -> Self {
		use unicode_segmentation::UnicodeSegmentation;
		Self {
			graphemes: text.graphemes(true).count(),
			bytes: text.len(),
			chars: text.chars().count(),
			utf16: text.encode_utf16().count(),
		}
	}

	/// Each grapheme of `text`, what a caret steps over, beside the byte it
	/// starts at.
	pub fn grapheme_indices(
		text: &str,
	) -> impl DoubleEndedIterator<Item = (usize, &str)> {
		use unicode_segmentation::UnicodeSegmentation;
		text.grapheme_indices(true)
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	/// A thumbs up with a skin tone: one thing a reader sees.
	const THUMB: &str = "👍🏽";

	#[crate::test]
	fn counts_each_unit() {
		TextLength::of(THUMB).xpect_eq(TextLength {
			graphemes: 1,
			bytes: 8,
			chars: 2,
			utf16: 4,
		});
		TextLength::of("").xpect_eq(TextLength::default());
	}

	#[crate::test]
	fn caps_only_the_units_it_names() {
		let long = THUMB.repeat(1_000);
		TextLimit::default().exceeded_by(&long).xpect_none();
		for (limit, over) in [
			(
				TextLimit {
					graphemes: 1,
					..default()
				},
				2,
			),
			(
				TextLimit {
					bytes: 8,
					..default()
				},
				2,
			),
			(
				TextLimit {
					chars: 2,
					..default()
				},
				2,
			),
			(
				TextLimit {
					utf16: 4,
					..default()
				},
				2,
			),
		] {
			limit.exceeded_by(THUMB).xpect_none();
			limit.exceeded_by(&THUMB.repeat(over)).xpect_some();
		}
		let post = TextLimit::BSKY_POST_TEXT;
		post.exceeded_by(&"a".repeat(300)).xpect_none();
		post.exceeded_by(&"a".repeat(301)).xpect_some();
	}

	#[crate::test]
	fn describes_the_units_it_caps() {
		let limit = TextLimit::BSKY_POST_TEXT;
		limit.to_string().xpect_eq("300 graphemes and 3000 bytes");
		limit
			.describe(&TextLength::of(THUMB))
			.xpect_eq("1 graphemes and 8 bytes");
		TextLimit::default().to_string().xpect_eq("unlimited");
	}

	/// An unlimited unit is absent rather than a number only this target's
	/// `usize` holds.
	#[cfg(feature = "serde")]
	#[crate::test]
	fn serde_leaves_out_an_unlimited_unit() {
		let limit = TextLimit {
			utf16: 4096,
			..default()
		};
		let json = json_ext::to_string(&limit).unwrap();
		json.as_str().xpect_eq(r#"{"utf16":4096}"#);
		json_ext::from_str::<TextLimit>(&json)
			.unwrap()
			.xpect_eq(limit);
	}
}
