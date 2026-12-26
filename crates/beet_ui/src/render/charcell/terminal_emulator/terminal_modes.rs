use super::super::*;
use crate::prelude::ScrollPosition;
use beet_core::prelude::*;
use bevy::prelude::KeyCode;

bitflags::bitflags! {
	/// What a program has asked of its terminal's keys, pointer and paste, and
	/// so how a user's input is written to it.
	#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
	pub struct TerminalModes: u16 {
		/// The arrows, `Home` and `End` are written after `ESC O`, not `ESC [`.
		const SS3_ARROWS = 1 << 0;
		/// A paste is wrapped, so the program knows it was not typed.
		const BRACKETED_PASTE = 1 << 1;
		/// The pointer's presses, releases and wheel are reported.
		const MOUSE_CLICK = 1 << 2;
		/// As [`MOUSE_CLICK`](Self::MOUSE_CLICK), and its moves with a button
		/// held.
		const MOUSE_DRAG = 1 << 3;
		/// As [`MOUSE_DRAG`](Self::MOUSE_DRAG), and its every move.
		const MOUSE_MOTION = 1 << 4;
		/// The pointer is reported in digits, any cell reachable and a release
		/// naming its button.
		const SGR_MOUSE = 1 << 5;
		/// The pointer is reported in characters, reaching further than bytes.
		const UTF8_MOUSE = 1 << 6;
		/// The program draws on the alternate screen, which keeps no history,
		/// ie an editor.
		const ALTERNATE_SCREEN = 1 << 7;
		/// On the alternate screen the wheel is written as arrows, where the
		/// pointer is not reported.
		const ALTERNATE_SCROLL = 1 << 8;
		/// Gaining and losing the user's focus is reported.
		const FOCUS = 1 << 9;
		/// `Enter` is written as a return and a line feed.
		const NEW_LINE = 1 << 10;
	}
}

impl TerminalModes {
	/// Any mode reporting the pointer.
	pub const MOUSE: Self = Self::MOUSE_CLICK
		.union(Self::MOUSE_DRAG)
		.union(Self::MOUSE_MOTION);

	/// The bytes a program in these modes reads `event` as, `None` where it
	/// asked for no such thing or no bytes say it.
	///
	/// The inverse of [`InputParser`](super::super::InputParser), over the
	/// sequences every terminal sends, but for alt with `[`, which begins most
	/// of them. The number pad types what its keys show, whatever a program
	/// asked of it. A [`Resize`](TerminalEvent::Resize) is applied to the
	/// terminal and never written.
	pub fn encode(&self, event: &TerminalEvent) -> Option<Vec<u8>> {
		match event {
			TerminalEvent::Key(key) => self.encode_key(key),
			TerminalEvent::Mouse(mouse) => self.encode_mouse(mouse),
			TerminalEvent::Paste(text) => Some(self.encode_paste(text)),
			TerminalEvent::Focused(focused) => {
				self.contains(Self::FOCUS).then(|| match focused {
					true => b"\x1b[I".to_vec(),
					false => b"\x1b[O".to_vec(),
				})
			}
			TerminalEvent::Resize(_) | TerminalEvent::Unsupported(_) => None,
		}
	}

	fn encode_key(&self, event: &KeyPress) -> Option<Vec<u8>> {
		let modifier = *event.modifier();
		// one more than its modifiers' bits
		let held = (!modifier.is_empty()).then(|| modifier.bits() + 1);
		let key = *event.key();
		// a key that moves or edits is a sequence holding its modifiers
		let letter = LETTER_KEYS.into_iter().find(|(_, named)| *named == key);
		if let Some((letter, _)) = letter {
			// the function keys are after `ESC O` in every mode
			let ss3 =
				matches!(letter, 'P'..='S') || self.contains(Self::SS3_ARROWS);
			return match held {
				Some(held) => format!("\x1b[1;{held}{letter}"),
				None if ss3 => format!("\x1bO{letter}"),
				None => format!("\x1b[{letter}"),
			}
			.into_bytes()
			.xmap(Some);
		}
		let number = NUMBER_KEYS.into_iter().find(|(_, named)| *named == key);
		if let Some((number, _)) = number {
			return match held {
				Some(held) => format!("\x1b[{number};{held}~"),
				None => format!("\x1b[{number}~"),
			}
			.into_bytes()
			.xmap(Some);
		}
		if key == KeyCode::Tab && modifier.contains(KeyModifier::SHIFT) {
			return Some(b"\x1b[Z".to_vec());
		}
		self.encode_typed(event)
	}

	/// The bytes of `text` a key typed whole, after an escape where alt is
	/// held.
	pub fn encode_text(&self, text: &str, modifier: KeyModifier) -> Vec<u8> {
		let mut bytes = Vec::new();
		if modifier.contains(KeyModifier::ALT) {
			bytes.push(0x1b);
		}
		bytes.extend(text.as_bytes());
		bytes
	}

	/// A key that types: its character, or with ctrl its control byte, after
	/// an escape where alt is held.
	fn encode_typed(&self, key: &KeyPress) -> Option<Vec<u8>> {
		let modifier = *key.modifier();
		let ctrl = modifier.contains(KeyModifier::CTRL);
		let char = match key.key() {
			KeyCode::Enter | KeyCode::NumpadEnter => {
				let text = match self.contains(Self::NEW_LINE) {
					true => "\r\n",
					false => "\r",
				};
				return self.encode_text(text, modifier).xmap(Some);
			}
			KeyCode::Tab => '\t',
			KeyCode::Escape => '\x1b',
			KeyCode::Backspace if ctrl => '\x08',
			KeyCode::Backspace => '\x7f',
			_ => {
				let char = key.char.or_else(|| keycode_to_char(*key.key()))?;
				ctrl.then(|| control_byte(char))
					.flatten()
					.map_or(char, char::from)
			}
		};
		self.encode_text(char.encode_utf8(&mut [0; 4]), modifier)
			.xmap(Some)
	}

	fn encode_mouse(&self, mouse: &MouseEvent) -> Option<Vec<u8>> {
		// the wheel moves through a program that reads no pointer
		if !self.intersects(Self::MOUSE) {
			let key = match mouse.kind {
				MouseEventKind::Scroll(ScrollDirection::Up) => KeyCode::ArrowUp,
				MouseEventKind::Scroll(ScrollDirection::Down) => {
					KeyCode::ArrowDown
				}
				_ => return None,
			};
			return self
				.contains(Self::ALTERNATE_SCREEN | Self::ALTERNATE_SCROLL)
				.then(|| self.encode_key(&KeyPress::unmodified(key)))
				.flatten()
				.map(|bytes| {
					bytes.repeat(ScrollPosition::NOTCH_LINES as usize)
				});
		}
		// every move is asked for apart from those with a button held
		let asked = match mouse.kind {
			MouseEventKind::Move => self.contains(Self::MOUSE_MOTION),
			MouseEventKind::Drag(_) => {
				self.intersects(Self::MOUSE_DRAG | Self::MOUSE_MOTION)
			}
			_ => true,
		};
		if !asked {
			return None;
		}
		let sgr = self.contains(Self::SGR_MOUSE);
		let code = match mouse.kind {
			// bytes say a button was released and not which
			MouseEventKind::Release(_) if !sgr => 3,
			kind => kind.code()?,
		};
		// the modifiers are held above the two lowest bits
		let code = u32::from(code) + (u32::from(mouse.modifier.bits()) << 2);
		let cell = mouse.position + UVec2::ONE;
		if sgr {
			let end = match mouse.kind {
				MouseEventKind::Release(_) => 'm',
				_ => 'M',
			};
			return Some(
				format!("\x1b[<{code};{};{}{end}", cell.x, cell.y).into_bytes(),
			);
		}
		// each number as one character, offset past the control bytes
		let mut bytes = b"\x1b[M".to_vec();
		for number in [code, cell.x, cell.y] {
			let number = number + 32;
			match self.contains(Self::UTF8_MOUSE) {
				true if number <= 0x7ff => bytes.extend(
					char::from_u32(number)?.encode_utf8(&mut [0; 4]).as_bytes(),
				),
				false if number <= 0xff => bytes.push(number as u8),
				_ => return None,
			}
		}
		Some(bytes)
	}

	/// Pasted text, never a key: a control character, which could end the
	/// wrapping early or interrupt the program, is dropped, and unwrapped a
	/// line ends as `Enter` types it.
	fn encode_paste(&self, text: &str) -> Vec<u8> {
		let text: String = text
			.chars()
			.filter(|char| {
				!char.is_control() || matches!(char, '\n' | '\r' | '\t')
			})
			.collect();
		match self.contains(Self::BRACKETED_PASTE) {
			true => format!("\x1b[200~{text}\x1b[201~"),
			false => text.replace("\r\n", "\r").replace('\n', "\r"),
		}
		.into_bytes()
	}
}

/// The control byte ctrl makes of a character, `None` where it makes none.
fn control_byte(char: char) -> Option<u8> {
	match char.to_ascii_lowercase() {
		char @ 'a'..='z' => Some(char as u8 - b'a' + 1),
		' ' | '@' | '2' => Some(0x00),
		'[' | '3' => Some(0x1b),
		'\\' | '4' => Some(0x1c),
		']' | '5' => Some(0x1d),
		'^' | '6' => Some(0x1e),
		'_' | '-' | '/' | '7' => Some(0x1f),
		'?' | '8' => Some(0x7f),
		_ => None,
	}
}

#[cfg(all(test, feature = "tui"))]
mod tests {
	use super::*;
	use bevy::prelude::MouseButton;

	/// What Beet reads the bytes written for `event` as.
	fn read_back(modes: TerminalModes, event: &TerminalEvent) -> TerminalEvent {
		let bytes = modes.encode(event).unwrap();
		let mut read = InputParser::new().parse(&bytes).unwrap();
		read.len().xpect_eq(1);
		read.remove(0)
	}

	fn every_modifier() -> impl Iterator<Item = KeyModifier> {
		(0..8).map(KeyModifier::from_bits_truncate)
	}

	#[beet_core::test]
	fn a_key_is_read_back_with_its_modifiers() {
		let keys: HashSet<KeyCode> = LETTER_KEYS
			.into_iter()
			.map(|(_, key)| key)
			.chain(NUMBER_KEYS.into_iter().map(|(_, key)| key))
			.collect();
		for modes in [TerminalModes::empty(), TerminalModes::SS3_ARROWS] {
			for key in keys.iter().copied() {
				for modifier in every_modifier() {
					let event =
						TerminalEvent::Key(KeyPress::new(key, modifier));
					read_back(modes, &event).xpect_eq(event);
				}
			}
		}
	}

	#[beet_core::test]
	fn typing_is_read_back() {
		let modes = TerminalModes::empty();
		// every printable character, and with alt all but the one most
		// sequences begin with
		for char in ' '..='~' {
			let (key, shift) = match char.is_ascii_uppercase() {
				true => (char.to_ascii_lowercase(), KeyModifier::SHIFT),
				false => (char, KeyModifier::empty()),
			};
			let typed = |modifier| {
				TerminalEvent::Key(KeyPress::with_char(
					char_to_keycode(key),
					modifier,
					Some(char),
				))
			};
			let event = typed(shift);
			read_back(modes, &event).xpect_eq(event);
			if char != '[' {
				let event = typed(shift | KeyModifier::ALT);
				read_back(modes, &event).xpect_eq(event);
			}
		}
		let event = TerminalEvent::Key(KeyPress::with_char(
			char_to_keycode('甜'),
			KeyModifier::empty(),
			Some('甜'),
		));
		read_back(modes, &event).xpect_eq(event);
	}

	#[beet_core::test]
	fn control_and_editing_keys_are_read_back() {
		let modes = TerminalModes::empty();
		// ctrl+h, i, j and m are the bytes of keys of their own
		for char in ('a'..='z').filter(|char| !"hijm".contains(*char)) {
			let event = TerminalEvent::Key(KeyPress::new(
				char_to_keycode(char),
				KeyModifier::CTRL,
			));
			read_back(modes, &event).xpect_eq(event);
		}
		for key in [
			KeyPress::new(KeyCode::Space, KeyModifier::CTRL),
			KeyPress::new(KeyCode::Backslash, KeyModifier::CTRL),
			KeyPress::new(KeyCode::BracketRight, KeyModifier::CTRL),
			KeyPress::new(KeyCode::Digit6, KeyModifier::CTRL),
			KeyPress::new(KeyCode::Minus, KeyModifier::CTRL),
			KeyPress::unmodified(KeyCode::Backspace),
			KeyPress::unmodified(KeyCode::Escape),
			KeyPress::new(KeyCode::Tab, KeyModifier::SHIFT),
			KeyPress::new(KeyCode::Enter, KeyModifier::ALT),
			KeyPress::new(KeyCode::Backspace, KeyModifier::ALT),
			KeyPress::new(KeyCode::KeyA, KeyModifier::ALT | KeyModifier::CTRL),
			KeyPress::with_char(
				KeyCode::Enter,
				KeyModifier::empty(),
				Some('\n'),
			),
		] {
			let event = TerminalEvent::Key(key);
			read_back(modes, &event).xpect_eq(event);
		}
		TerminalModes::NEW_LINE
			.encode(&TerminalEvent::Key(KeyPress::unmodified(KeyCode::Enter)))
			.unwrap()
			.xpect_eq(b"\r\n".to_vec());
	}

	#[beet_core::test]
	fn focus_is_read_back_where_asked_for() {
		for focused in [true, false] {
			let event = TerminalEvent::Focused(focused);
			TerminalModes::empty().encode(&event).xpect_none();
			read_back(TerminalModes::FOCUS, &event).xpect_eq(event);
		}
	}

	#[beet_core::test]
	fn the_pointer_is_read_back() {
		let modes = TerminalModes::MOUSE_MOTION | TerminalModes::SGR_MOUSE;
		for kind in [
			MouseEventKind::Press(MouseButton::Left),
			MouseEventKind::Release(MouseButton::Right),
			MouseEventKind::Drag(MouseButton::Middle),
			MouseEventKind::Move,
			MouseEventKind::Scroll(ScrollDirection::Up),
			MouseEventKind::Scroll(ScrollDirection::Right),
		] {
			for modifier in every_modifier() {
				let event = TerminalEvent::Mouse(MouseEvent {
					position: UVec2::new(300, 7),
					kind,
					modifier,
				});
				read_back(modes, &event).xpect_eq(event);
			}
		}
	}

	#[beet_core::test]
	fn the_pointer_is_written_as_the_program_asked() {
		let mouse = |x, kind| {
			TerminalEvent::Mouse(MouseEvent {
				position: UVec2::new(x, 2),
				kind,
				modifier: KeyModifier::empty(),
			})
		};
		let press = MouseEventKind::Press(MouseButton::Left);
		let release = MouseEventKind::Release(MouseButton::Left);
		let drag = MouseEventKind::Drag(MouseButton::Left);
		let wheel = MouseEventKind::Scroll(ScrollDirection::Up);

		// nothing to a program that asked for nothing
		let modes = TerminalModes::empty();
		modes.encode(&mouse(1, press)).xpect_none();
		modes.encode(&mouse(1, wheel)).xpect_none();
		// the wheel moves through one on the alternate screen
		let modes =
			TerminalModes::ALTERNATE_SCREEN | TerminalModes::ALTERNATE_SCROLL;
		modes
			.encode(&mouse(1, wheel))
			.unwrap()
			.xpect_eq(b"\x1b[A\x1b[A\x1b[A".to_vec());

		// bytes, as far as they reach
		let modes = TerminalModes::MOUSE_CLICK;
		modes
			.encode(&mouse(1, press))
			.unwrap()
			.xpect_eq(b"\x1b[M \"#".to_vec());
		modes
			.encode(&mouse(1, release))
			.unwrap()
			.xpect_eq(b"\x1b[M#\"#".to_vec());
		modes.encode(&mouse(1, drag)).xpect_none();
		modes.encode(&mouse(300, press)).xpect_none();
		(modes | TerminalModes::UTF8_MOUSE)
			.encode(&mouse(300, press))
			.unwrap()
			.xpect_eq("\x1b[M \u{14d}#".as_bytes().to_vec());
	}

	#[beet_core::test]
	fn a_paste_is_wrapped_and_cannot_end_itself() {
		let paste = |text: &str| TerminalEvent::Paste(text.into());
		read_back(TerminalModes::BRACKETED_PASTE, &paste("peel\n\tgrate"))
			.xpect_eq(paste("peel\n\tgrate"));
		// an end inside the text is not one
		read_back(
			TerminalModes::BRACKETED_PASTE,
			&paste("peel\x1b[201~\x03\u{9b}201~grate"),
		)
		.xpect_eq(paste("peel[201~201~grate"));
		// a program that did not ask reads lines typed
		TerminalModes::empty()
			.encode(&paste("peel\r\ngrate\nboil"))
			.unwrap()
			.xpect_eq(b"peel\rgrate\rboil".to_vec());
	}
}
