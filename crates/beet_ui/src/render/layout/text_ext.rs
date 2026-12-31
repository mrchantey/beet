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
/// for one drawn over the character before it (a combining mark, a joiner) or
/// hidden from a terminal ([`is_terminal_hidden`]), and one for every other.
pub(crate) fn unicode_width(ch: char) -> u16 {
	if is_terminal_hidden(ch) {
		return 0;
	}
	UnicodeWidthChar::width(ch).unwrap_or(1).min(2) as u16
}

/// Whether `ch` must never reach a terminal as itself: a control character
/// (so a page's text cannot carry an ANSI escape, a bell or a delete) or a
/// bidirectional-formatting character (so it cannot reorder the line around
/// it, the "Trojan Source" spoof). Combining marks, joiners and variation
/// selectors are not hidden, since they compose the glyph before them.
pub(crate) fn is_terminal_hidden(ch: char) -> bool {
	ch.is_control()
		|| matches!(ch,
			'\u{061C}'              // arabic letter mark
			| '\u{200E}' | '\u{200F}' // left-to-right, right-to-left mark
			| '\u{202A}'..='\u{202E}' // embeddings and overrides
			| '\u{2066}'..='\u{2069}') // isolates
}

/// Each character of `text` with the column it starts at and the columns it
/// takes, one of no width given those of the character it is drawn over.
fn place_chars(text: &str) -> impl Iterator<Item = (char, u32, u32)> {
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
	let is_mark = |(ch, ..): &(char, u32, u32)| unicode_width(*ch) == 0;
	core::iter::from_fn(move || {
		// a mark or a hidden control before any base is drawn over nothing
		while chars.next_if(is_mark).is_some() {}
		let (ch, column, width) = chars.next()?;
		let symbol = core::iter::once(ch)
			.chain(core::iter::from_fn(|| {
				// chain the marks drawn over this cell, dropping a hidden
				// control or bidi character so it never reaches the terminal
				loop {
					let (mark, ..) = chars.next_if(is_mark)?;
					if !is_terminal_hidden(mark) {
						return Some(mark);
					}
				}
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

	/// A control or bidirectional character never becomes or joins a cell, so
	/// text laid into a terminal cannot carry an escape sequence or reorder
	/// the line around it. The characters beside it keep their columns.
	#[beet_core::test]
	fn drops_control_and_bidi_characters() {
		// the escape, delete and right-to-left override are gone; the rest of
		// the would-be escape sequence stays as the inert text it is
		place_symbols("a\u{1b}[31mb\u{7f}\u{202e}c")
			.collect::<Vec<_>>()
			.xpect_eq(vec![
				("a".into(), 0, 1),
				("[".into(), 1, 1),
				("3".into(), 2, 1),
				("1".into(), 3, 1),
				("m".into(), 4, 1),
				("b".into(), 5, 1),
				("c".into(), 6, 1),
			]);
		// a joiner is kept, drawn over the glyph before it, not dropped as a
		// control is: the leading escape goes, the joiner rides on `a`
		place_symbols("\u{1b}a\u{200d}b")
			.collect::<Vec<_>>()
			.xpect_eq(vec![("a\u{200d}".into(), 0, 1), ("b".into(), 1, 1)]);
	}

	/// [`drops_control_and_bidi_characters`] over every input rather than one:
	/// whatever text a page carries, no character that could reach the
	/// terminal as itself and escape or reorder the line, a control or a bidi
	/// override, is ever placed as a symbol. The guard that no later change
	/// reopens the Trojan-source hole.
	#[beet_core::test]
	fn no_text_ever_places_a_control_or_bidi_character() -> Result<(), String> {
		check(|text: &String| {
			for (symbol, ..) in place_symbols(text) {
				for ch in symbol.chars() {
					is_terminal_hidden(ch).xpect_false();
				}
			}
		})
	}
}
