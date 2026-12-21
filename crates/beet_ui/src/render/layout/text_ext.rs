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

/// Returns the display width (in terminal columns) for a character.
///
/// Wide characters (CJK, fullwidth) return 2; everything else returns 1.
pub(crate) fn unicode_width(c: char) -> u16 {
	match c as u32 {
		0x1100..=0x115F
		| 0x2E80..=0x303E
		| 0x3040..=0xA4CF
		| 0xA960..=0xA97F
		| 0xAC00..=0xD7FF
		| 0xF900..=0xFAFF
		| 0xFE10..=0xFE1F
		| 0xFE30..=0xFE4F
		| 0xFF01..=0xFF60
		| 0xFFE0..=0xFFE6
		| 0x1F300..=0x1FAFF => 2,
		_ => 1,
	}
}
