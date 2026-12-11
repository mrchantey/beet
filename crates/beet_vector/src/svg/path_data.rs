use crate::prelude::*;
use crate::svg::Scanner;
use bevy::math::StableInterpolate;

/// The commands of a path's `d`, each made absolute, so two paths drawn with
/// the same commands morph coordinate by coordinate.
///
/// ```
/// # use beet_vector::prelude::*;
/// # use beet_core::prelude::*;
/// # use bevy::math::StableInterpolate;
/// let path = |text| PathData::parse(text).unwrap();
/// path("m0 0 l10 0")
/// 	.interpolate_stable(&path("M0 10L10 10"), 0.5)
/// 	.to_string()
/// 	.xpect_eq("M0 5L10 5");
/// // unlike commands step, the second from the start
/// path("M0 0L1 1")
/// 	.interpolate_stable(&path("M0 0H1"), 0.1)
/// 	.to_string()
/// 	.xpect_eq("M0 0H1");
/// ```
#[derive(Debug, Default, Clone, PartialEq, Reflect)]
#[reflect(opaque)]
#[reflect(Debug, Default, Clone, PartialEq, Interpolate)]
#[cfg_attr(feature = "serde", reflect(Serialize, Deserialize))]
pub struct PathData(Vec<PathCommand>);

/// One command of a path, its letter upper case and its coordinates absolute.
#[derive(Debug, Clone, PartialEq)]
struct PathCommand {
	letter: char,
	arguments: Vec<f32>,
}

impl PathData {
	/// The path `text` draws, nothing where it is empty.
	///
	/// # Errors
	/// Errors naming `text` where it is no path data.
	pub fn parse(text: &str) -> Result<Self> {
		match text.trim() {
			"" => Ok(Self::default()),
			text => Self::read(text).ok_or_else(|| {
				bevyhow!("`{text}` is no path data, ie `M0 0L1 1Z`")
			}),
		}
	}

	/// A closed path through `points`, each corner cut by a quadratic curve
	/// of up to `radius`, never past half either edge it joins. A `radius` of
	/// zero leaves the corners sharp.
	///
	/// ```
	/// # use beet_vector::prelude::*;
	/// # use beet_core::prelude::*;
	/// let square = [Vec2::ZERO, Vec2::X, Vec2::ONE, Vec2::Y];
	/// PathData::rounded_polygon(&square, 0.)
	/// 	.to_string()
	/// 	.xpect_eq("M0 0L1 0L1 1L0 1Z");
	/// PathData::rounded_polygon(&square[..3], 0.25)
	/// 	.to_string()
	/// 	.xpect_eq("M0.17677669 0.17677669Q0 0 0.25 0L0.75 0Q1 0 1 0.25L1 0.75Q1 1 0.8232233 0.8232233Z");
	/// ```
	pub fn rounded_polygon(points: &[Vec2], radius: f32) -> Self {
		let count = points.len();
		let mut commands = Vec::new();
		for (index, point) in points.iter().copied().enumerate() {
			let previous = points[(index + count - 1) % count];
			let next = points[(index + 1) % count];
			let cut = radius
				.min(point.distance(previous) / 2.)
				.min(point.distance(next) / 2.);
			let toward =
				|other: Vec2| point + (other - point).normalize() * cut;
			let letter = if index == 0 { 'M' } else { 'L' };
			match cut > 0. {
				true => {
					let (start, end) = (toward(previous), toward(next));
					commands.push(PathCommand::new(letter, [start.x, start.y]));
					commands.push(PathCommand::new('Q', [
						point.x, point.y, end.x, end.y,
					]));
				}
				false => {
					commands.push(PathCommand::new(letter, [point.x, point.y]))
				}
			}
		}
		if !commands.is_empty() {
			commands.push(PathCommand::new('Z', []));
		}
		Self(commands)
	}

	/// The path `text` draws, `None` where it is no path data. An implied
	/// command is written out, ie the line after a move's second point.
	pub(crate) fn read(text: &str) -> Option<Self> {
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

	/// Every point the path names, each end and control point, whose bounds
	/// hold the whole path, a curve never leaving its control points' hull.
	/// An arc names its end alone, so one bulging past both ends is
	/// undercounted.
	///
	/// ```
	/// # use beet_vector::prelude::*;
	/// # use beet_core::prelude::*;
	/// PathData::parse("M1 2h3v4Q0 0 1 1Z")
	/// 	.unwrap()
	/// 	.points()
	/// 	.xpect_eq(vec![
	/// 		Vec2::new(1., 2.),
	/// 		Vec2::new(4., 2.),
	/// 		Vec2::new(4., 6.),
	/// 		Vec2::new(0., 0.),
	/// 		Vec2::new(1., 1.),
	/// 	]);
	/// ```
	pub fn points(&self) -> Vec<Vec2> {
		let mut pen = Vec2::ZERO;
		let mut points = Vec::new();
		for command in &self.0 {
			let named = match (command.letter, command.arguments.as_slice()) {
				('Z', _) => Vec::new(),
				('H', [x]) => vec![Vec2::new(*x, pen.y)],
				('V', [y]) => vec![Vec2::new(pen.x, *y)],
				('A', [.., x, y]) => vec![Vec2::new(*x, *y)],
				(_, arguments) => arguments
					.chunks_exact(2)
					.map(|point| Vec2::new(point[0], point[1]))
					.collect(),
			};
			if let Some(last) = named.last() {
				pen = *last;
			}
			points.extend(named);
		}
		points
	}

	/// The path at `share` of the way to `other`, coordinate by coordinate,
	/// `None` where their commands or their arcs' flags differ.
	pub(crate) fn interpolate(&self, other: &Self, share: f32) -> Option<Self> {
		(self.0.len() == other.0.len()).then_some(())?;
		self.0
			.iter()
			.zip(&other.0)
			.map(|(from, to)| from.interpolate(to, share))
			.collect::<Option<Vec<_>>>()
			.map(Self)
	}
}

/// Coordinate by coordinate where both draw the same commands, else a step,
/// the second from the start.
impl StableInterpolate for PathData {
	fn interpolate_stable(&self, other: &Self, share: f32) -> Self {
		self.interpolate(other, share)
			.unwrap_or_else(|| other.clone())
	}
}

/// The path text, which [`PathData::parse`] reads back.
#[cfg(feature = "serde")]
impl serde::Serialize for PathData {
	fn serialize<S: serde::Serializer>(
		&self,
		serializer: S,
	) -> Result<S::Ok, S::Error> {
		serializer.collect_str(self)
	}
}

#[cfg(feature = "serde")]
impl<'de> serde::Deserialize<'de> for PathData {
	fn deserialize<D: serde::Deserializer<'de>>(
		deserializer: D,
	) -> Result<Self, D::Error> {
		let text = <SmolStr as serde::Deserialize>::deserialize(deserializer)?;
		Self::parse(&text).map_err(serde::de::Error::custom)
	}
}

impl PathCommand {
	fn new(letter: char, arguments: impl Into<Vec<f32>>) -> Self {
		Self {
			letter,
			arguments: arguments.into(),
		}
	}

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
	fn parses_an_empty_path() {
		PathData::parse(" ").unwrap().xpect_eq(PathData::default());
		PathData::parse("L1 2")
			.unwrap_err()
			.to_string()
			.xpect_contains("L1 2");
	}

	#[beet_core::test]
	fn refuses_other_text() {
		for text in ["", "L1 2", "M1", "M1 2X", "Monday", "M1 1a2 2 0 2 1 5 5"]
		{
			PathData::read(text).xpect_none();
		}
	}
}
