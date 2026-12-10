use crate::attribute::Scanner;
use crate::prelude::*;

/// The functions of a `transform`, in order.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TransformList(Vec<TransformFunction>);

/// One function of a `transform`, ie `rotate(45 5 5)`.
#[derive(Debug, Clone, PartialEq)]
struct TransformFunction {
	name: SmolStr,
	/// Each argument and its unit, empty for a plain number.
	arguments: Vec<(f32, SmolStr)>,
}

impl TransformList {
	const NAMES: [&'static str; 11] = [
		"matrix",
		"translate",
		"translateX",
		"translateY",
		"scale",
		"scaleX",
		"scaleY",
		"rotate",
		"skew",
		"skewX",
		"skewY",
	];

	/// The functions `text` writes, `None` where it is no transform.
	pub fn read(text: &str) -> Option<Self> {
		let mut scanner = Scanner::new(text);
		let mut functions = Vec::new();
		while !scanner.is_done() {
			let name = scanner.take(|ch| ch.is_ascii_alphabetic());
			scanner.skip_space();
			if !Self::NAMES.contains(&name) || !scanner.eat('(') {
				return None;
			}
			scanner.skip_space();
			let mut arguments = Vec::new();
			while !scanner.eat(')') {
				let number = scanner.number()?;
				let unit =
					scanner.take(|ch| ch.is_ascii_alphabetic() || ch == '%');
				arguments.push((number, unit.into()));
				scanner.skip_separator();
			}
			functions.push(TransformFunction {
				name: name.into(),
				arguments,
			});
			scanner.skip_separator();
		}
		(!functions.is_empty()).then_some(Self(functions))
	}

	/// The transform at `share` of the way to `other`, argument by argument,
	/// `None` where their functions differ.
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

impl TransformFunction {
	fn interpolate(&self, other: &Self, share: f32) -> Option<Self> {
		(self.name == other.name).then_some(())?;
		let count = self.arguments.len().max(other.arguments.len());
		(0..count)
			.map(|index| {
				let (from, unit) = self.argument(index)?;
				let (to, other_unit) = other.argument(index)?;
				(unit == other_unit).then(|| (from + (to - from) * share, unit))
			})
			.collect::<Option<Vec<_>>>()
			.map(|arguments| Self {
				name: self.name.clone(),
				arguments,
			})
	}

	/// The argument at `index`, or what leaving it out means: the same scale
	/// again, no second move and a turn about the origin.
	fn argument(&self, index: usize) -> Option<(f32, SmolStr)> {
		match (self.arguments.get(index), self.name.as_str(), index) {
			(Some(argument), _, _) => Some(argument.clone()),
			(None, "scale", 1) => self.arguments.first().cloned(),
			(None, "translate" | "skew", 1) => {
				self.arguments.first().map(|(_, unit)| (0., unit.clone()))
			}
			(None, "rotate", 1 | 2) => Some((0., SmolStr::default())),
			_ => None,
		}
	}
}

impl core::fmt::Display for TransformList {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		for (index, function) in self.0.iter().enumerate() {
			if index > 0 {
				f.write_str(" ")?;
			}
			write!(f, "{}(", function.name)?;
			for (index, (number, unit)) in function.arguments.iter().enumerate()
			{
				// a comma is the one separator svg and css both take
				if index > 0 {
					f.write_str(",")?;
				}
				write!(f, "{number}{unit}")?;
			}
			f.write_str(")")?;
		}
		Ok(())
	}
}
