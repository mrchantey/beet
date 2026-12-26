use beet_core::prelude::*;

/// The colors a program names without giving, ie `red`, and those it leaves
/// to its terminal.
#[derive(Debug, Clone, PartialEq, Reflect)]
pub struct TerminalPalette {
	/// Text a program gives no color, read only where a color is needed: it
	/// is drawn reversed or dim, or the program asks what it is.
	pub foreground: Color,
	/// Behind text a program gives no color, read as
	/// [`foreground`](Self::foreground) is.
	pub background: Color,
	/// Black, red, green, yellow, blue, magenta, cyan and white, then the
	/// bright eight.
	pub named: [Color; 16],
}

/// Xterm's own colors, white on black.
impl Default for TerminalPalette {
	fn default() -> Self {
		Self {
			foreground: Color::srgb_u8(229, 229, 229),
			background: Color::srgb_u8(0, 0, 0),
			named: [
				Color::srgb_u8(0, 0, 0),
				Color::srgb_u8(205, 0, 0),
				Color::srgb_u8(0, 205, 0),
				Color::srgb_u8(205, 205, 0),
				Color::srgb_u8(0, 0, 238),
				Color::srgb_u8(205, 0, 205),
				Color::srgb_u8(0, 205, 205),
				Color::srgb_u8(229, 229, 229),
				Color::srgb_u8(127, 127, 127),
				Color::srgb_u8(255, 0, 0),
				Color::srgb_u8(0, 255, 0),
				Color::srgb_u8(255, 255, 0),
				Color::srgb_u8(92, 92, 255),
				Color::srgb_u8(255, 0, 255),
				Color::srgb_u8(0, 255, 255),
				Color::srgb_u8(255, 255, 255),
			],
		}
	}
}

impl TerminalPalette {
	/// The color at `index` of the 256 a program may name by number: the
	/// sixteen named, a cube of six levels a channel, then 24 grays.
	pub fn indexed(&self, index: u8) -> Color {
		let level = |step: u8| match step {
			0 => 0,
			_ => 55 + step * 40,
		};
		match index {
			0..16 => self.named[index as usize],
			16..232 => {
				let step = index - 16;
				Color::srgb_u8(
					level(step / 36),
					level(step / 6 % 6),
					level(step % 6),
				)
			}
			232.. => {
				let gray = 8 + (index - 232) * 10;
				Color::srgb_u8(gray, gray, gray)
			}
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[beet_core::test]
	fn indexes_the_cube_and_the_grays() {
		let palette = TerminalPalette::default();
		palette.indexed(9).xpect_eq(Color::srgb_u8(255, 0, 0));
		palette.indexed(16).xpect_eq(Color::srgb_u8(0, 0, 0));
		palette.indexed(69).xpect_eq(Color::srgb_u8(95, 135, 255));
		palette.indexed(231).xpect_eq(Color::srgb_u8(255, 255, 255));
		palette.indexed(232).xpect_eq(Color::srgb_u8(8, 8, 8));
		palette.indexed(255).xpect_eq(Color::srgb_u8(238, 238, 238));
	}
}
