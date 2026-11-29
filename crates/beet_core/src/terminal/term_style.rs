//! Real terminal colors and styling.
//!
//! [`TermStyle`] is the only way to apply genuine terminal colors: a
//! [`TermColor`] resolves to the terminal's own 16-color palette (or a
//! 256-color / 24-bit sequence) rather than an approximated bevy `Color`.
//! Build a style, then [`paint`](TermStyle::paint) a value to wrap it in the
//! matching escape sequences.
//!
//! ```
//! use beet_core::prelude::*;
//! let message = TermStyle::green().bold().paint("Success!");
//! println!("{message}");
//! ```
use crate::prelude::escape;
use crate::prelude::escape::RESET;
use alloc::format;
use alloc::string::String;
use alloc::string::ToString;
use core::fmt::Display;

/// A terminal color, resolved against the terminal's own palette.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TermColor {
	/// Palette color 0.
	Black,
	/// Palette color 1.
	Red,
	/// Palette color 2.
	Green,
	/// Palette color 3.
	Yellow,
	/// Palette color 4.
	Blue,
	/// Palette color 5.
	Magenta,
	/// Palette color 6.
	Cyan,
	/// Palette color 7.
	White,
	/// Bright palette color 8.
	BrightBlack,
	/// Bright palette color 9.
	BrightRed,
	/// Bright palette color 10.
	BrightGreen,
	/// Bright palette color 11.
	BrightYellow,
	/// Bright palette color 12.
	BrightBlue,
	/// Bright palette color 13.
	BrightMagenta,
	/// Bright palette color 14.
	BrightCyan,
	/// Bright palette color 15.
	BrightWhite,
	/// A 256-color palette index.
	Fixed(u8),
	/// A 24-bit true color.
	Rgb(u8, u8, u8),
}

impl TermColor {
	/// The `0..16` palette index for a named color, or `None` for
	/// [`Fixed`](TermColor::Fixed) and [`Rgb`](TermColor::Rgb).
	pub fn palette_index(&self) -> Option<u8> {
		use TermColor::*;
		let index = match self {
			Black => 0,
			Red => 1,
			Green => 2,
			Yellow => 3,
			Blue => 4,
			Magenta => 5,
			Cyan => 6,
			White => 7,
			BrightBlack => 8,
			BrightRed => 9,
			BrightGreen => 10,
			BrightYellow => 11,
			BrightBlue => 12,
			BrightMagenta => 13,
			BrightCyan => 14,
			BrightWhite => 15,
			Fixed(_) | Rgb(..) => return None,
		};
		Some(index)
	}

	/// The SGR sequence that sets this color as the foreground, using the
	/// 16-color, 256-color or 24-bit form as appropriate. The no_std core
	/// shared by [`escape::foreground_term`](crate::terminal::escape) and
	/// [`TermStyle::prefix`].
	pub fn foreground_sgr(&self) -> String {
		match self.palette_index() {
			Some(index) if index < 8 => format!("\x1b[{}m", 30 + index),
			Some(index) => format!("\x1b[{}m", 90 + index - 8),
			None => match self {
				TermColor::Fixed(n) => format!("\x1b[38;5;{n}m"),
				TermColor::Rgb(r, g, b) => format!("\x1b[38;2;{r};{g};{b}m"),
				_ => unreachable!("named colors return a palette index"),
			},
		}
	}

	/// The SGR sequence that sets this color as the background.
	/// See [`foreground_sgr`](TermColor::foreground_sgr).
	pub fn background_sgr(&self) -> String {
		match self.palette_index() {
			Some(index) if index < 8 => format!("\x1b[{}m", 40 + index),
			Some(index) => format!("\x1b[{}m", 100 + index - 8),
			None => match self {
				TermColor::Fixed(n) => format!("\x1b[48;5;{n}m"),
				TermColor::Rgb(r, g, b) => format!("\x1b[48;2;{r};{g};{b}m"),
				_ => unreachable!("named colors return a palette index"),
			},
		}
	}
}

/// A real-terminal text style: palette colors plus the common attributes.
///
/// A default [`TermStyle`] applies nothing, so [`paint`](TermStyle::paint)
/// returns the value unchanged. This makes the no-color case a plain default
/// rather than a global toggle.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct TermStyle {
	/// Foreground color.
	pub foreground: Option<TermColor>,
	/// Background color.
	pub background: Option<TermColor>,
	/// Bold attribute.
	pub bold: bool,
	/// Dim/faint attribute.
	pub dimmed: bool,
	/// Italic attribute.
	pub italic: bool,
	/// Underline attribute.
	pub underline: bool,
}

impl TermStyle {
	/// An empty style that applies no attributes.
	pub fn new() -> Self { Self::default() }

	/// Set the foreground color.
	pub fn fg(mut self, color: TermColor) -> Self {
		self.foreground = Some(color);
		self
	}

	/// Set the background color.
	pub fn on(mut self, color: TermColor) -> Self {
		self.background = Some(color);
		self
	}

	/// Enable the bold attribute.
	pub fn bold(mut self) -> Self {
		self.bold = true;
		self
	}

	/// Enable the dim/faint attribute.
	pub fn dimmed(mut self) -> Self {
		self.dimmed = true;
		self
	}

	/// Enable the italic attribute.
	pub fn italic(mut self) -> Self {
		self.italic = true;
		self
	}

	/// Enable the underline attribute.
	pub fn underline(mut self) -> Self {
		self.underline = true;
		self
	}

	/// A red foreground style.
	pub fn red() -> Self { Self::new().fg(TermColor::Red) }
	/// A green foreground style.
	pub fn green() -> Self { Self::new().fg(TermColor::Green) }
	/// A cyan foreground style.
	pub fn cyan() -> Self { Self::new().fg(TermColor::Cyan) }
	/// A yellow foreground style.
	pub fn yellow() -> Self { Self::new().fg(TermColor::Yellow) }
	/// A blue foreground style.
	pub fn blue() -> Self { Self::new().fg(TermColor::Blue) }

	/// Whether this style would emit no escape codes.
	pub fn is_plain(&self) -> bool {
		self.foreground.is_none()
			&& self.background.is_none()
			&& !self.bold
			&& !self.dimmed
			&& !self.italic
			&& !self.underline
	}

	/// Returns this style, or the plain default style when `color` is `false`.
	///
	/// Used in place of a global color toggle: callers pass their own
	/// color-enabled flag (eg `!config.no_color`).
	pub fn or_plain(self, color: bool) -> Self {
		if color { self } else { Self::default() }
	}

	/// The opening SGR sequence for this style, or empty when
	/// [`is_plain`](TermStyle::is_plain).
	pub fn prefix(&self) -> String {
		if self.is_plain() {
			return String::new();
		}
		let mut buf = String::new();
		if let Some(color) = self.foreground {
			buf.push_str(&color.foreground_sgr());
		}
		if let Some(color) = self.background {
			buf.push_str(&color.background_sgr());
		}
		if self.bold {
			buf.push_str(escape::BOLD);
		}
		if self.dimmed {
			buf.push_str(escape::FAINT);
		}
		if self.italic {
			buf.push_str(escape::ITALIC);
		}
		if self.underline {
			buf.push_str(escape::UNDERLINE);
		}
		buf
	}

	/// Wrap `val` in this style's prefix and a trailing [`RESET`].
	///
	/// Plain styles return the value unchanged.
	pub fn paint(&self, val: impl Display) -> String {
		if self.is_plain() {
			return val.to_string();
		}
		format!("{}{val}{RESET}", self.prefix())
	}
}

#[cfg(test)]
mod tests {
	use crate::prelude::*;

	#[crate::test]
	fn plain_style_emits_nothing() {
		TermStyle::new().is_plain().xpect_true();
		TermStyle::new().prefix().xpect_eq("");
		TermStyle::new().paint("hi").xpect_eq("hi");
	}

	#[crate::test]
	fn or_plain_strips_when_disabled() {
		TermStyle::red().or_plain(false).paint("hi").xpect_eq("hi");
		TermStyle::red()
			.or_plain(true)
			.paint("hi")
			.xpect_contains("\x1b[31m");
	}

	#[crate::test]
	fn paint_wraps_named_and_resets() {
		TermStyle::new()
			.fg(TermColor::Red)
			.on(TermColor::Green)
			.bold()
			.paint("hi")
			.xpect_eq("\x1b[31m\x1b[42m\x1b[1mhi\x1b[0m");
	}

	#[crate::test]
	fn fixed_and_rgb_sequences() {
		TermStyle::new()
			.fg(TermColor::Fixed(22))
			.paint("x")
			.xpect_eq("\x1b[38;5;22mx\x1b[0m");
		TermStyle::new()
			.on(TermColor::Rgb(1, 2, 3))
			.paint("x")
			.xpect_eq("\x1b[48;2;1;2;3mx\x1b[0m");
	}
}
