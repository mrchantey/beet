use super::*;
use beet_core::prelude::*;
use bevy::prelude::KeyCode;
use vte::Params;
use vte::Perform;

// ── InputParser ───────────────────────────────────────────────────────────────

/// Stateful terminal input parser built on [`vte::Parser`].
///
/// The parser is stateful across calls so partial escape sequences
/// spanning multiple reads are handled correctly.
pub struct InputParser {
	parser: vte::Parser,
	performer: Performer,
}

impl Default for InputParser {
	fn default() -> Self {
		Self {
			parser: vte::Parser::new(),
			performer: Performer::default(),
		}
	}
}

impl InputParser {
	pub fn new() -> Self { Self::default() }

	/// Parse a byte slice and return all complete [`TerminalEvent`]s.
	///
	/// A chunk-final `ESC` (or one directly followed by another `ESC`) is the
	/// Escape key: a real escape sequence's continuation bytes arrive in the
	/// same read chunk, so feeding a dangling `ESC` to vte would park it in the
	/// escape state and corrupt the next chunk (eg a following `a` would parse
	/// as Alt+a). The same heuristic crossterm uses.
	///
	/// By the same rule an `ESC` and one character are that key with alt held,
	/// where the character would otherwise begin a sequence. `ESC [` alone is
	/// left waiting for the rest, as every key and pointer sequence begins with
	/// it.
	pub fn parse(&mut self, bytes: &[u8]) -> Result<Vec<TerminalEvent>> {
		let mut start = 0;
		while let Some(escape) = bytes[start..]
			.iter()
			.position(|byte| *byte == 0x1b)
			.map(|offset| start + offset)
		{
			self.parser
				.advance(&mut self.performer, &bytes[start..escape]);
			let (key, read) = match bytes.get(escape + 1) {
				// pasted text holds no keys, and its end may be split anywhere
				_ if self.performer.in_paste => (None, 1),
				None | Some(0x1b) => {
					(Some(KeyPress::unmodified(KeyCode::Escape)), 1)
				}
				Some(byte) => {
					let last =
						matches!(bytes.get(escape + 2), None | Some(0x1b));
					match alt_key(*byte, last) {
						Some(key) => (Some(key), 2),
						None => (None, 1),
					}
				}
			};
			match key {
				Some(key) => self.performer.push_key(key),
				None => self
					.parser
					.advance(&mut self.performer, &bytes[escape..=escape]),
			}
			start = escape + read;
		}
		self.parser.advance(&mut self.performer, &bytes[start..]);
		Ok(core::mem::take(&mut self.performer.events))
	}
}

// ── VTE performer ─────────────────────────────────────────────────────────────

/// Stateful VTE performer that accumulates [`TerminalEvent`]s.
#[derive(Default)]
struct Performer {
	events: Vec<TerminalEvent>,
	/// Set when `ESC O` is received; the next `print` completes an SS3 sequence.
	ss3_pending: bool,
	/// Set during a bracketed paste sequence (`CSI 200~` … `CSI 201~`).
	in_paste: bool,
	/// Accumulator for bracketed paste content.
	paste_buf: String,
}

impl Performer {
	fn push_key(&mut self, key: KeyPress) {
		self.events.push(TerminalEvent::Key(key));
	}

	fn push_mouse(&mut self, event: MouseEvent) {
		self.events.push(TerminalEvent::Mouse(event));
	}

	/// Parse an SGR mouse event: `ESC [ < cb ; cx ; cy M/m`.
	///
	/// `released` is true when the final character is `m`, false for `M`.
	fn parse_sgr_mouse(&mut self, cb: u16, cx: u16, cy: u16, released: bool) {
		// Convert from 1-indexed to 0-indexed coordinates.
		let position = UVec2::new(
			cx.saturating_sub(1) as u32,
			cy.saturating_sub(1) as u32,
		);

		// the modifiers are held above the two lowest bits of the code
		let modifiers = (KeyModifier::all().bits() as u16) << 2;
		let Some(kind) = MouseEventKind::from_code(cb & !modifiers, released)
		else {
			return;
		};
		let modifier =
			KeyModifier::from_bits_truncate(((cb & modifiers) >> 2) as u8);

		self.push_mouse(MouseEvent {
			position,
			kind,
			modifier,
		});
	}
}

impl Perform for Performer {
	/// Handle printable characters and SS3 follow-up bytes.
	fn print(&mut self, c: char) {
		// Accumulate paste content when inside a bracketed paste sequence.
		if self.in_paste {
			self.paste_buf.push(c);
			return;
		}

		// Complete a pending SS3 sequence (ESC O ...) for F1-F4 and cursor keys.
		if self.ss3_pending {
			self.ss3_pending = false;
			let Some(key) = letter_to_keycode(c) else {
				self.events.push(TerminalEvent::Unsupported(vec![
					0x1b, b'O', c as u8,
				]));
				return;
			};
			self.push_key(KeyPress::unmodified(key));
			return;
		}

		// DEL byte (0x7F) — sent by Backspace in most terminals.
		if c == '\x7f' {
			self.push_key(KeyPress::unmodified(KeyCode::Backspace));
			return;
		}

		// Regular printable character.
		let (key, modifier) = char_to_key(c);
		self.push_key(KeyPress::with_char(key, modifier, Some(c)));
	}

	/// Handle C0 control characters (0x00–0x1F).
	fn execute(&mut self, byte: u8) {
		// a paste holds its lines and tabs
		if self.in_paste {
			if matches!(byte, b'\n' | b'\r' | b'\t') {
				self.paste_buf.push(byte as char);
			}
			return;
		}
		if let Some(key) = control_key(byte) {
			self.push_key(key);
		}
	}

	/// Handle CSI sequences: arrow keys, F-keys, mouse, special keys.
	fn csi_dispatch(
		&mut self,
		params: &Params,
		intermediates: &[u8],
		_ignore: bool,
		c: char,
	) {
		// a sequence in pasted text is text, but for the paste's end
		let first = params.iter().next().and_then(|sub| sub.first());
		if self.in_paste && (c, first) != ('~', Some(&201)) {
			return;
		}

		// Collect first sub-param from each `;`-separated group.
		let p: Vec<u16> = params
			.iter()
			.map(|sub| sub.iter().next().copied().unwrap_or(0))
			.collect();

		match (intermediates, c) {
			// ── SGR mouse: ESC [ < cb ; cx ; cy M/m ──────────────────────────
			(b"<", 'M') | (b"<", 'm') if p.len() >= 3 => {
				self.parse_sgr_mouse(p[0], p[1], p[2], c == 'm');
			}

			// ── Arrow, nav and F1-F4 keys: ESC [ X, or ESC [ 1 ; N X ──────────
			// a first number other than 1 is some other sequence, ie a report
			// of the cursor's position
			(b"", letter)
				if p.len() <= 2
					&& p.first().is_none_or(|number| *number <= 1)
					&& letter_to_keycode(letter).is_some() =>
			{
				let modifier = decode_modifier(p.get(1).copied().unwrap_or(1));
				self.events.extend(
					letter_to_keycode(letter)
						.map(|key| KeyPress::new(key, modifier))
						.map(TerminalEvent::Key),
				);
			}

			// ── Focus gained and lost ─────────────────────────────────────────
			(b"", 'I') => self.events.push(TerminalEvent::Focused(true)),
			(b"", 'O') => self.events.push(TerminalEvent::Focused(false)),

			// ── Backward tab ─────────────────────────────────────────────────
			(b"", 'Z') => {
				self.push_key(KeyPress::new(KeyCode::Tab, KeyModifier::SHIFT))
			}

			// ── Bracketed paste: CSI 200~ start, CSI 201~ end ────────────────────
			(b"", '~') if p.first() == Some(&200) => {
				self.in_paste = true;
				self.paste_buf.clear();
			}
			(b"", '~') if p.first() == Some(&201) => {
				self.in_paste = false;
				// however the terminal ended its lines
				let text = core::mem::take(&mut self.paste_buf)
					.replace("\r\n", "\n")
					.replace('\r', "\n");
				self.events.push(TerminalEvent::Paste(text));
			}

			// ── Tilde-terminated special keys and F-keys ──────────────────────────
			(b"", '~') if !p.is_empty() => {
				let Some((_, key)) =
					NUMBER_KEYS.into_iter().find(|(number, _)| *number == p[0])
				else {
					return;
				};
				let modifier = decode_modifier(p.get(1).copied().unwrap_or(1));
				self.push_key(KeyPress::new(key, modifier));
			}

			_ => {} // Unknown CSI — ignore silently
		}
	}

	/// Handle ESC sequences: Alt-key combos and SS3 prefix (F1-F4, cursor).
	fn esc_dispatch(&mut self, intermediates: &[u8], _ignore: bool, byte: u8) {
		if !intermediates.is_empty() || self.in_paste {
			return;
		}
		match byte {
			// SS3 prefix — the next `print` call completes the sequence.
			b'O' => self.ss3_pending = true,
			// Alt+char: ESC followed by a printable byte.
			c if c.is_ascii_graphic() => self.push_key(alt_char(c)),
			_ => {}
		}
	}
}

// ── Helpers ───────────────────────────────────────────────────────────────────

/// Map a CSI modifier number to [`KeyModifier`] bitflags, one more than their
/// bits.
fn decode_modifier(code: u16) -> KeyModifier {
	KeyModifier::from_bits_truncate(code.saturating_sub(1) as u8)
}

/// The key whose sequence ends in `letter`.
fn letter_to_keycode(letter: char) -> Option<KeyCode> {
	LETTER_KEYS
		.into_iter()
		.find(|(ending, _)| *ending == letter)
		.map(|(_, key)| key)
}

/// The key a control byte (0x00-0x1F) is typed by.
fn control_key(byte: u8) -> Option<KeyPress> {
	let ctrl = |char: u8| {
		let (key, _) = char_to_key(char as char);
		KeyPress::new(key, KeyModifier::CTRL)
	};
	match byte {
		0x08 => KeyPress::unmodified(KeyCode::Backspace),
		b'\t' => {
			KeyPress::with_char(KeyCode::Tab, KeyModifier::empty(), Some('\t'))
		}
		b'\n' | b'\r' => KeyPress::with_char(
			KeyCode::Enter,
			KeyModifier::empty(),
			Some('\n'),
		),
		0x00 => ctrl(b' '),
		// Ctrl+A through Ctrl+Z
		0x01..=0x1A => ctrl(byte - 0x01 + b'a'),
		// the keys whose character each one is with ctrl held, as Ctrl+] is
		// 0x1D
		0x1C => ctrl(b'\\'),
		0x1D => ctrl(b']'),
		0x1E => ctrl(b'6'),
		0x1F => ctrl(b'-'),
		_ => return None,
	}
	.xmap(Some)
}

/// The key with alt held that `ESC` and `byte` are, `None` where they begin a
/// sequence, as some characters do unless `last` in their read.
fn alt_key(byte: u8, last: bool) -> Option<KeyPress> {
	let alt = |key: KeyPress| {
		KeyPress::new(*key.key(), *key.modifier() | KeyModifier::ALT)
	};
	match byte {
		0x7f => Some(alt(KeyPress::unmodified(KeyCode::Backspace))),
		0x00..=0x1f => control_key(byte).map(alt),
		// what no terminal sends begins with these
		b' '..=b'/' => Some(alt_char(byte)),
		b'O' | b'P' | b'X' | b']' | b'^' | b'_' if last => Some(alt_char(byte)),
		_ => None,
	}
}

/// An ascii character typed with alt held.
fn alt_char(byte: u8) -> KeyPress {
	let char = byte as char;
	let (key, modifier) = char_to_key(char);
	KeyPress::with_char(key, modifier | KeyModifier::ALT, Some(char))
}

/// Map a `char` to a [`KeyCode`] and infer a Shift modifier for uppercase.
fn char_to_key(c: char) -> (KeyCode, KeyModifier) {
	let modifier = if c.is_ascii_uppercase() {
		KeyModifier::SHIFT
	} else {
		KeyModifier::empty()
	};
	let key = char_to_keycode(c.to_ascii_lowercase());
	(key, modifier)
}

#[cfg(test)]
mod tests {
	use super::*;

	/// A paste longer than one read ends where its end does, however the
	/// reads split it.
	#[beet_core::test]
	fn a_paste_ends_wherever_it_is_split() {
		let bytes = b"\x1b[200~peel\x1b[201~q";
		for split in 7..bytes.len() {
			let mut parser = InputParser::new();
			let mut events = parser.parse(&bytes[..split]).unwrap();
			events.extend(parser.parse(&bytes[split..]).unwrap());
			events.xpect_eq(vec![
				TerminalEvent::Paste("peel".into()),
				TerminalEvent::Key(KeyPress::with_char(
					KeyCode::KeyQ,
					KeyModifier::empty(),
					Some('q'),
				)),
			]);
		}
	}

	/// A paste's lines and tabs are kept, and what looks like a key in it is
	/// not one.
	#[beet_core::test]
	fn a_paste_keeps_its_lines_and_tabs() {
		InputParser::new()
			.parse(b"\x1b[200~fn peel()\r\n\tgrate\rboil\x1b[A\x1bx\x1b[201~")
			.unwrap()
			.xpect_eq(vec![TerminalEvent::Paste(
				"fn peel()\n\tgrate\nboil".into(),
			)]);
	}

	/// Alt with any key leaves the next one alone, in the same read or another.
	#[beet_core::test]
	fn alt_takes_no_other_key() {
		let key_a = TerminalEvent::Key(KeyPress::with_char(
			KeyCode::KeyA,
			KeyModifier::empty(),
			Some('a'),
		));
		for byte in [b'\r', b'\t', 0x7f, 0x01, b' ', b'.', b'/', b'x'] {
			let mut events =
				InputParser::new().parse(&[0x1b, byte, b'a']).unwrap();
			events.len().xpect_eq(2);
			events.remove(1).xpect_eq(key_a.clone());
		}
		for byte in *b"OPX]^_" {
			let mut parser = InputParser::new();
			parser.parse(&[0x1b, byte]).unwrap().len().xpect_eq(1);
			parser.parse(b"a").unwrap().xpect_eq(vec![key_a.clone()]);
		}
	}

	/// Where the cursor is was reported, and F3 was not pressed.
	#[beet_core::test]
	fn a_report_is_no_key() {
		InputParser::new()
			.parse(b"\x1b[24;80R")
			.unwrap()
			.xpect_empty();
	}
}
