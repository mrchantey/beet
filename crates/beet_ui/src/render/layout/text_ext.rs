//! Terminal text measurement helpers.

use beet_core::prelude::*;

/// Count visible columns, skipping ANSI escape sequences.
///
/// Wide (CJK/fullwidth) characters count as 2 columns.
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

/// Returns the display width (in terminal columns) for a character, by the
/// table terminals place characters with.
///
/// Wide characters (CJK, fullwidth, most emoji) return 2; everything else,
/// a combining mark among it, returns 1.
pub(crate) fn unicode_width(char: char) -> u16 {
	unicode_width::UnicodeWidthChar::width(char)
		.unwrap_or(1)
		.max(1) as u16
}
