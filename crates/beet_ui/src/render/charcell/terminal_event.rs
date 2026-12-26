use beet_core::prelude::*;
#[cfg(feature = "tui")]
use bevy::input::keyboard::NativeKeyCode;
use bevy::prelude::KeyCode;
use bevy::prelude::MouseButton;

/// A user's input at a terminal, as its bytes say it: read from a
/// terminal's bytes by [`InputParser`](super::InputParser) and written as a
/// program's by [`TerminalModes::encode`](super::TerminalModes::encode).
///
/// Not an ECS event: the whole world reads bevy's own input messages, which
/// `terminal_input_bridge` translates this into.
#[derive(Debug, Clone, PartialEq)]
pub enum TerminalEvent {
	Key(KeyPress),
	Mouse(MouseEvent),
	/// A paste whole, which a program asks for, ie Beet under
	/// `TerminalConfig::bracketed_paste`.
	Paste(String),
	/// The terminal gained its user's focus or lost it, which a program asks
	/// for.
	Focused(bool),
	/// Terminal was resized, ie via `SIGWINCH`.
	Resize(UVec2),
	Unsupported(Vec<u8>),
}

/// A mouse input event.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub struct MouseEvent {
	/// Zero-indexed charcell coordinates.
	pub position: UVec2,
	/// The kind of event.
	pub kind: MouseEventKind,
	/// The modifiers held.
	pub modifier: KeyModifier,
}

/// Kind of mouse event.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum MouseEventKind {
	/// A button was pressed.
	Press(MouseButton),
	/// A button was released.
	Release(MouseButton),
	/// Mouse moved without any button held (any-motion tracking).
	Move,
	/// Mouse moved while a button was held (drag).
	Drag(MouseButton),
	/// Scroll wheel event.
	Scroll(ScrollDirection),
}

/// Scroll wheel direction.
#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum ScrollDirection {
	Up,
	Down,
	Left,
	Right,
}

impl ScrollDirection {
	/// How many lines one notch of the wheel scrolls.
	pub(super) const NOTCH_LINES: i32 = 3;
}

impl MouseEventKind {
	/// Each button and the code a mouse sequence holds it as.
	const BUTTONS: [(MouseButton, u16); 3] = [
		(MouseButton::Left, 0),
		(MouseButton::Middle, 1),
		(MouseButton::Right, 2),
	];
	/// Each way the wheel turns and its code.
	const SCROLLS: [(ScrollDirection, u16); 4] = [
		(ScrollDirection::Up, 64),
		(ScrollDirection::Down, 65),
		(ScrollDirection::Left, 66),
		(ScrollDirection::Right, 67),
	];
	/// Added to a button's code where it is held through a move.
	const DRAG: u16 = 32;
	/// The code of a move with none held.
	const MOVE: u16 = 35;

	/// The kind a sequence's `code` is, its modifiers taken off, `None` for a
	/// button Beet has no name for.
	#[cfg(feature = "tui")]
	pub(super) fn from_code(code: u16, released: bool) -> Option<Self> {
		let button = |code| {
			Self::BUTTONS
				.into_iter()
				.find(|(_, button)| *button == code)
				.map(|(button, _)| button)
		};
		match code {
			_ if released => button(code).map(Self::Release),
			Self::MOVE => Some(Self::Move),
			32..=34 => button(code - Self::DRAG).map(Self::Drag),
			64.. => Self::SCROLLS
				.into_iter()
				.find(|(_, scroll)| *scroll == code)
				.map(|(direction, _)| Self::Scroll(direction)),
			_ => button(code).map(Self::Press),
		}
	}

	/// The code a sequence holds this kind as, a release its button's, the
	/// inverse of [`Self::from_code`].
	#[cfg(feature = "terminal_emulator")]
	pub(super) fn code(self) -> Option<u16> {
		let button = |button| {
			Self::BUTTONS
				.into_iter()
				.find(|(named, _)| *named == button)
				.map(|(_, code)| code)
		};
		match self {
			Self::Press(pressed) => button(pressed),
			Self::Release(released) => button(released),
			Self::Drag(held) => button(held).map(|code| code + Self::DRAG),
			Self::Move => Some(Self::MOVE),
			Self::Scroll(direction) => Self::SCROLLS
				.into_iter()
				.find(|(scroll, _)| *scroll == direction)
				.map(|(_, code)| code),
		}
	}
}

bitflags::bitflags! {
	/// Keyboard modifier keys, the bits those an escape sequence holds them as.
	#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord)]
	pub struct KeyModifier: u8 {
		const SHIFT = 1 << 0;
		const ALT   = 1 << 1;
		const CTRL  = 1 << 2;
	}
}

/// A keyboard press event.
#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Get)]
pub struct KeyPress {
	key: KeyCode,
	modifier: KeyModifier,
	/// Printed character for this key, ie `Some('a')` for the A key, `None` for F1.
	pub char: Option<char>,
}

impl KeyPress {
	/// Ctrl+C shortcut constant.
	pub const CTRL_C: Self = Self {
		key: KeyCode::KeyC,
		modifier: KeyModifier::CTRL,
		char: None,
	};

	/// Create a key press with a modifier.
	pub fn new(key: KeyCode, modifier: KeyModifier) -> Self {
		Self {
			key,
			modifier,
			char: None,
		}
	}

	/// Create a key press with no modifier.
	pub fn unmodified(key: KeyCode) -> Self {
		Self {
			key,
			modifier: KeyModifier::empty(),
			char: None,
		}
	}

	/// Add an additional modifier, preserving any already set.
	pub fn with_modifier(mut self, modifier: KeyModifier) -> Self {
		self.modifier |= modifier;
		self
	}

	/// Create a key press with full field control.
	pub fn with_char(
		key: KeyCode,
		modifier: KeyModifier,
		char: Option<char>,
	) -> Self {
		Self {
			key,
			modifier,
			char,
		}
	}
}

/// Each key whose sequence ends in a letter of its own, ie `ESC [ A`.
pub(super) const LETTER_KEYS: [(char, KeyCode); 10] = [
	('A', KeyCode::ArrowUp),
	('B', KeyCode::ArrowDown),
	('C', KeyCode::ArrowRight),
	('D', KeyCode::ArrowLeft),
	('H', KeyCode::Home),
	('F', KeyCode::End),
	('P', KeyCode::F1),
	('Q', KeyCode::F2),
	('R', KeyCode::F3),
	('S', KeyCode::F4),
];

/// Each key whose sequence holds a number, ie `ESC [ 5 ~`, a key of
/// [`LETTER_KEYS`] among them where some terminal sends it so.
pub(super) const NUMBER_KEYS: [(u16, KeyCode); 20] = [
	(1, KeyCode::Home),
	(2, KeyCode::Insert),
	(3, KeyCode::Delete),
	(4, KeyCode::End),
	(5, KeyCode::PageUp),
	(6, KeyCode::PageDown),
	(7, KeyCode::Home),
	(8, KeyCode::End),
	(11, KeyCode::F1),
	(12, KeyCode::F2),
	(13, KeyCode::F3),
	(14, KeyCode::F4),
	(15, KeyCode::F5),
	(17, KeyCode::F6),
	(18, KeyCode::F7),
	(19, KeyCode::F8),
	(20, KeyCode::F9),
	(21, KeyCode::F10),
	(23, KeyCode::F11),
	(24, KeyCode::F12),
];

/// Each printable character a key of its own types, unshifted.
const PRINTABLE_KEYS: [(char, KeyCode); 48] = [
	('a', KeyCode::KeyA),
	('b', KeyCode::KeyB),
	('c', KeyCode::KeyC),
	('d', KeyCode::KeyD),
	('e', KeyCode::KeyE),
	('f', KeyCode::KeyF),
	('g', KeyCode::KeyG),
	('h', KeyCode::KeyH),
	('i', KeyCode::KeyI),
	('j', KeyCode::KeyJ),
	('k', KeyCode::KeyK),
	('l', KeyCode::KeyL),
	('m', KeyCode::KeyM),
	('n', KeyCode::KeyN),
	('o', KeyCode::KeyO),
	('p', KeyCode::KeyP),
	('q', KeyCode::KeyQ),
	('r', KeyCode::KeyR),
	('s', KeyCode::KeyS),
	('t', KeyCode::KeyT),
	('u', KeyCode::KeyU),
	('v', KeyCode::KeyV),
	('w', KeyCode::KeyW),
	('x', KeyCode::KeyX),
	('y', KeyCode::KeyY),
	('z', KeyCode::KeyZ),
	('0', KeyCode::Digit0),
	('1', KeyCode::Digit1),
	('2', KeyCode::Digit2),
	('3', KeyCode::Digit3),
	('4', KeyCode::Digit4),
	('5', KeyCode::Digit5),
	('6', KeyCode::Digit6),
	('7', KeyCode::Digit7),
	('8', KeyCode::Digit8),
	('9', KeyCode::Digit9),
	(' ', KeyCode::Space),
	('-', KeyCode::Minus),
	('=', KeyCode::Equal),
	('[', KeyCode::BracketLeft),
	(']', KeyCode::BracketRight),
	('\\', KeyCode::Backslash),
	(';', KeyCode::Semicolon),
	('\'', KeyCode::Quote),
	(',', KeyCode::Comma),
	('.', KeyCode::Period),
	('/', KeyCode::Slash),
	('`', KeyCode::Backquote),
];

/// The key a character is typed with, [`KeyCode::Unidentified`] where no key
/// types it unshifted.
#[cfg(feature = "tui")]
pub(super) fn char_to_keycode(char: char) -> KeyCode {
	match char {
		'\n' | '\r' => KeyCode::Enter,
		'\t' => KeyCode::Tab,
		_ => PRINTABLE_KEYS
			.iter()
			.find(|(typed, _)| *typed == char)
			.map(|(_, key)| *key)
			.unwrap_or(KeyCode::Unidentified(NativeKeyCode::Unidentified)),
	}
}

/// The printable character a key types unshifted, the inverse of
/// [`char_to_keycode`].
#[cfg(feature = "terminal_emulator")]
pub(super) fn keycode_to_char(key: KeyCode) -> Option<char> {
	PRINTABLE_KEYS
		.iter()
		.find(|(_, typed)| *typed == key)
		.map(|(char, _)| *char)
}
