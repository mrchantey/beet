use crate::attribute::Scanner;
use crate::prelude::*;

/// The commands of a path's `d`, each made absolute.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PathData(Vec<PathCommand>);

/// One command of a path, its letter upper case and its coordinates absolute.
#[derive(Debug, Clone, PartialEq)]
struct PathCommand {
	letter: char,
	arguments: Vec<f32>,
}

impl PathData {
	/// The path `text` draws, `None` where it is no path data. An implied
	/// command is written out, ie the line after a move's second point.
	pub fn read(text: &str) -> Option<Self> {
		if !text.starts_with(['M', 'm']) {
			return None;
		}
		let mut scanner = Scanner::new(text);
		let mut commands = Vec::new();
		// where the pen is, and where its subpath began
		let (mut pen, mut start) = (Vec2::ZERO, Vec2::ZERO);
		while let Some(written) = scanner.rest().chars().next() {
			scanner.eat(written);
			scanner.skip_space();
			let relative = written.is_ascii_lowercase();
			let mut letter = written.to_ascii_uppercase();
			let count = PathCommand::argument_count(letter)?;
			loop {
				let mut arguments = (0..count)
					.map(|index| {
						let number = match (letter, index) {
							// a flag is one digit, so nothing need follow it
							('A', 3 | 4) if scanner.eat('0') => Some(0.),
							('A', 3 | 4) if scanner.eat('1') => Some(1.),
							('A', 3 | 4) => None,
							_ => scanner.number(),
						};
						if index + 1 < count {
							scanner.skip_separator();
						}
						number
					})
					.collect::<Option<Vec<_>>>()?;
				if relative {
					PathCommand::offset(letter, &mut arguments, pen);
				}
				pen = match (letter, arguments.as_slice()) {
					('Z', _) => start,
					('H', [x]) => Vec2::new(*x, pen.y),
					('V', [y]) => Vec2::new(pen.x, *y),
					(_, [.., x, y]) => Vec2::new(*x, *y),
					_ => pen,
				};
				if letter == 'M' {
					start = pen;
				}
				commands.push(PathCommand { letter, arguments });
				// more arguments repeat the command, a move's as lines
				scanner.skip_space();
				let repeats = scanner.rest().starts_with(|ch: char| {
					ch.is_ascii_digit() || matches!(ch, '.' | ',' | '+' | '-')
				});
				if count == 0 || !repeats {
					break;
				}
				scanner.skip_separator();
				if letter == 'M' {
					letter = 'L';
				}
			}
		}
		Some(Self(commands))
	}

	/// The path at `share` of the way to `other`, coordinate by coordinate,
	/// `None` where their commands or their arcs' flags differ.
	pub fn interpolate(&self, other: &Self, share: f32) -> Option<Self> {
		(self.0.len() == other.0.len()).then_some(())?;
		self.0
			.iter()
			.zip(&other.0)
			.map(|(from, to)| from.interpolate(to, share))
			.collect::<Option<Vec<_>>>()
			.map(Self)
	}
}

impl PathCommand {
	/// How many numbers each `letter` takes, `None` for no command.
	fn argument_count(letter: char) -> Option<usize> {
		match letter {
			'Z' => 0,
			'H' | 'V' => 1,
			'M' | 'L' | 'T' => 2,
			'S' | 'Q' => 4,
			'C' => 6,
			'A' => 7,
			_ => return None,
		}
		.xsome()
	}

	/// Moves the coordinates among `arguments` by `pen`.
	fn offset(letter: char, arguments: &mut [f32], pen: Vec2) {
		match letter {
			'H' => arguments[0] += pen.x,
			'V' => arguments[0] += pen.y,
			// an arc's radii, rotation and flags are no coordinates
			'A' => {
				arguments[5] += pen.x;
				arguments[6] += pen.y;
			}
			_ => {
				for point in arguments.chunks_exact_mut(2) {
					point[0] += pen.x;
					point[1] += pen.y;
				}
			}
		}
	}

	fn interpolate(&self, other: &Self, share: f32) -> Option<Self> {
		let flags = |command: &Self| match command.letter {
			'A' => Some((command.arguments[3], command.arguments[4])),
			_ => None,
		};
		(self.letter == other.letter && flags(self) == flags(other)).then(
			|| Self {
				letter: self.letter,
				arguments: self
					.arguments
					.iter()
					.zip(&other.arguments)
					.map(|(from, to)| from + (to - from) * share)
					.collect(),
			},
		)
	}
}

impl core::fmt::Display for PathData {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		for command in &self.0 {
			write!(f, "{}", command.letter)?;
			for (index, argument) in command.arguments.iter().enumerate() {
				if index > 0 {
					f.write_str(" ")?;
				}
				write!(f, "{argument}")?;
			}
		}
		Ok(())
	}
}

#[cfg(test)]
mod test {
	use crate::attribute::PathData;
	use crate::prelude::*;

	fn absolute(text: &str) -> String {
		PathData::read(text).unwrap().to_string()
	}

	#[beet_core::test]
	fn makes_every_command_absolute() {
		for (text, expected) in [
			("M1 2L3 4Z", "M1 2L3 4Z"),
			// a close returns the pen to where its subpath began
			("m1 2l3 4zl1 1", "M1 2L4 6ZL2 3"),
			("M1 2 3 4", "M1 2L3 4"),
			("m1,2,3,4 5,6", "M1 2L4 6L9 12"),
			("M1 1h2v3H0V0", "M1 1H3V4H0V0"),
			("M1 1c1 2 3 4 5 6s1 1 2 2", "M1 1C2 3 4 5 6 7S7 8 8 9"),
			("M1 1q1 2 3 4t1 1", "M1 1Q2 3 4 5T5 6"),
			// flags run into what follows them
			("M1 1a2 2 0 01.5.5", "M1 1A2 2 0 0 1 1.5 1.5"),
			("M 1 1 L 2 2 ", "M1 1L2 2"),
		] {
			absolute(text).xpect_eq(expected);
		}
	}

	#[beet_core::test]
	fn refuses_other_text() {
		for text in ["", "L1 2", "M1", "M1 2X", "Monday", "M1 1a2 2 0 2 1 5 5"]
		{
			PathData::read(text).xpect_none();
		}
	}
}
