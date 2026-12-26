//! Terminal text measurement helpers.

use beet_core::prelude::*;
use unicode_width::UnicodeWidthChar;

/// Count visible columns, skipping ANSI escape sequences.
///
/// Wide (CJK/fullwidth) characters count as 2 columns, combining marks as none.
pub fn display_width(s: &str) -> usize {
	let mut w = 0;
	let mut in_esc = false;
	for ch in s.chars() {
		match ch {
			escape::ESC => in_esc = true,
			'm' if in_esc => in_esc = false,
			_ if in_esc => {}
			_ => w += unicode_width(ch) as usize,
		}
	}
	w
}

/// The columns `ch` takes: two for a wide one (CJK, fullwidth, an emoji), none
/// for one drawn over the character before it (a combining mark, a joiner)
/// and one for every other.
pub(crate) fn unicode_width(ch: char) -> u16 {
	UnicodeWidthChar::width(ch).unwrap_or(1).min(2) as u16
}

/// Each character of `text` with the column it starts at and the columns it
/// takes, one of no width given those of the character it is drawn over.
pub(crate) fn place_chars(
	text: &str,
) -> impl Iterator<Item = (char, u32, u32)> {
	text.chars().scan((0, 0), |(end, last), ch| {
		match unicode_width(ch) as u32 {
			0 => {}
			width => {
				*last = width;
				*end += width;
			}
		}
		Some((ch, *end - *last, *last))
	})
}

/// Each symbol of `text`, a character with every mark drawn over it, with the
/// column it starts at and the columns it takes. A mark with nothing before it
/// has nothing to be drawn over, and is none.
pub(crate) fn place_symbols(
	text: &str,
) -> impl Iterator<Item = (SmolStr, u32, u32)> {
	let mut chars = place_chars(text).peekable();
	core::iter::from_fn(move || {
		let is_mark = |(ch, ..): &(char, u32, u32)| unicode_width(*ch) == 0;
		while chars.next_if(is_mark).is_some() {}
		let (ch, column, width) = chars.next()?;
		let symbol = core::iter::once(ch)
			.chain(core::iter::from_fn(|| {
				chars.next_if(is_mark).map(|(mark, ..)| mark)
			}))
			.collect();
		Some((symbol, column, width))
	})
}

/// Whether `ch` draws nothing: a space, a control or one Unicode has ignored
/// wherever it is not acted on, ie a joiner or a variation selector.
pub(crate) fn is_blank(ch: char) -> bool {
	ch.is_whitespace()
		|| ch.is_control()
		|| matches!(ch,
			'\u{AD}'
			| '\u{34F}'
			| '\u{61C}'
			| '\u{115F}'..='\u{1160}'
			| '\u{17B4}'..='\u{17B5}'
			| '\u{180B}'..='\u{180F}'
			| '\u{200B}'..='\u{200F}'
			| '\u{202A}'..='\u{202E}'
			| '\u{2060}'..='\u{206F}'
			| '\u{3164}'
			| '\u{FE00}'..='\u{FE0F}'
			| '\u{FEFF}'
			| '\u{FFA0}'
			| '\u{E0000}'..='\u{E0FFF}')
}

#[cfg(test)]
mod test {
	use super::*;

	#[beet_core::test]
	fn a_mark_takes_no_column() {
		display_width("e\u{301}a").xpect_eq(2);
		display_width("中\u{3099}").xpect_eq(2);
		place_chars("e\u{301}中\u{3099}a")
			.map(|(_, column, width)| (column, width))
			.collect::<Vec<_>>()
			.xpect_eq(vec![(0, 1), (0, 1), (1, 2), (1, 2), (3, 1)]);
		place_symbols("\u{301}e\u{301}\u{302}中a")
			.collect::<Vec<_>>()
			.xpect_eq(vec![
				("e\u{301}\u{302}".into(), 0, 1),
				("中".into(), 1, 2),
				("a".into(), 3, 1),
			]);
	}
}
