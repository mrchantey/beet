//! Terminal text measurement helpers.

use beet_core::prelude::*;
use unicode_width::UnicodeWidthChar;

/// Count visible columns, skipping ANSI escape sequences.
///
/// Wide (CJK/fullwidth) characters count as 2 columns, combining marks as none,
/// and an emoji made of several as one.
pub fn display_width(s: &str) -> usize {
	let mut w = 0;
	let mut in_esc = false;
	for (ch, width) in char_widths(s.chars()) {
		match ch {
			escape::ESC => in_esc = true,
			'm' if in_esc => in_esc = false,
			_ if in_esc => {}
			_ => w += width as usize,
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

/// The columns `ch` takes after `previous`: none where the two are drawn as one
/// emoji, a skin tone over the one before it or one joined on by a joiner, else
/// its own ([`unicode_width`]).
pub(crate) fn unicode_width_after(previous: Option<char>, ch: char) -> u16 {
	const JOINER: char = '\u{200d}';
	let width = unicode_width(ch);
	let is_joined = ch >= '\u{1f000}'
		&& previous.is_some_and(|previous| {
			previous == JOINER
				|| matches!(ch, '\u{1f3fb}'..='\u{1f3ff}')
					&& unicode_width(previous) == 2
		});
	match is_joined {
		true => 0,
		false => width,
	}
}

/// Each of `chars` with the columns it takes where it stands
/// ([`unicode_width_after`]).
pub(crate) fn char_widths(
	chars: impl Iterator<Item = char>,
) -> impl Iterator<Item = (char, u16)> {
	chars.scan(None, |previous, ch| {
		let width = unicode_width_after(previous.replace(ch), ch);
		Some((ch, width))
	})
}

/// Each symbol of `text`, a character with every mark drawn over it, with the
/// column it starts at and the columns it takes. A mark with nothing before it
/// has nothing to be drawn over, and is none.
pub(crate) fn place_symbols(
	text: &str,
) -> impl Iterator<Item = (SmolStr, u32, u32)> {
	let mut chars = char_widths(text.chars()).peekable();
	let mut end = 0;
	let is_mark = |(_, width): &(char, u16)| *width == 0;
	core::iter::from_fn(move || {
		// a mark or a hidden control before any base is drawn over nothing
		while chars.next_if(is_mark).is_some() {}
		let (ch, width) = chars.next()?;
		let (column, width) = (end, width as u32);
		end += width;
		let symbol = core::iter::once(ch)
			.chain(core::iter::from_fn(|| {
				// chain the marks drawn over this cell, dropping a hidden
				// control or bidi character so it never reaches the terminal
				loop {
					let (mark, _) = chars.next_if(is_mark)?;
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
		place_symbols("\u{301}e\u{301}\u{302}中a")
			.collect::<Vec<_>>()
			.xpect_eq(vec![
				("e\u{301}\u{302}".into(), 0, 1),
				("中".into(), 1, 2),
				("a".into(), 3, 1),
			]);
	}

	/// An emoji made of several is one symbol, as a terminal draws it, so what
	/// follows it on the line stands where it is drawn.
	#[beet_core::test]
	fn an_emoji_of_several_is_one_symbol() {
		for emoji in ["👍🏽", "👩\u{200d}💻"] {
			display_width(emoji).xpect_eq(2);
			place_symbols(&format!("{emoji}a"))
				.collect::<Vec<_>>()
				.xpect_eq(vec![(emoji.into(), 0, 2), ("a".into(), 2, 1)]);
		}
		// two beside each other stay two
		display_width("👍👍").xpect_eq(4);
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
