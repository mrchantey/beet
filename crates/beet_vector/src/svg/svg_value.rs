use crate::prelude::*;
use crate::svg::PathData;
use crate::svg::Scanner;
use crate::svg::TransformList;
use beet_scene::prelude::AttributeInterpolation;
use bevy::math::MismatchedUnitsError;
#[cfg(feature = "ui")]
use bevy::math::StableInterpolate;
use bevy::math::TryStableInterpolate;

/// The value of an attribute as svg writes it, read once so that what lies
/// between two of them is arithmetic.
///
/// Markup has no types, so what lies between is decided by what both ends
/// read as, the first of these that they do:
///
/// | both ends are | between them |
/// | --- | --- |
/// | numbers, or numeric text | the number |
/// | numbers in the same unit, ie `12px` | the number, its unit kept |
/// | paints, ie `#006C4F`, `none`, `var(..)`, with the `ui` feature | as `Paint` |
/// | the same transform functions in the same order | each argument |
/// | path data with the same commands once made absolute, arc flags equal | each coordinate |
/// | lists of as many numbers, ie `points`, `viewBox` | each number |
/// | style declarations of the same properties | each declaration by this table |
/// | anything else of one kind, ie two words or two unlike paths | a step, the second from the start |
/// | two different kinds above, two different units among them | an error |
///
/// ```
/// # use beet_vector::prelude::*;
/// # use beet_core::prelude::*;
/// # use bevy::math::TryStableInterpolate;
/// let read = |text| SvgValue::new(Value::str(text));
/// read("rotate(0 5 5)")
/// 	.try_interpolate_stable(&read("rotate(360 5 5)"), 0.5)
/// 	.unwrap()
/// 	.value()
/// 	.xpect_eq(Value::str("rotate(180,5,5)"));
/// read("12px").try_interpolate_stable(&read("50%"), 0.5).xpect_err();
/// ```
#[derive(Debug, Clone, PartialEq, Get)]
pub struct SvgValue {
	/// The value as markup holds it.
	value: Value,
	/// What the value reads as.
	#[get(skip)]
	kind: SvgKind,
}

/// What an [`SvgValue`] reads as.
#[derive(Debug, Clone, PartialEq)]
enum SvgKind {
	Number(f64),
	Length(f64, SmolStr),
	#[cfg(feature = "ui")]
	Paint(Paint),
	Transform(TransformList),
	Path(PathData),
	Numbers(Vec<f32>),
	Style(Vec<(SmolStr, SvgValue)>),
	/// Anything else, a word, a sentence or a flag.
	Text,
}

impl SvgValue {
	/// Read `value` as svg would.
	pub fn new(value: impl Into<Value>) -> Self {
		let value = value.into();
		Self {
			kind: SvgKind::read(&value),
			value,
		}
	}
}

impl SvgValue {
	/// This table as a timeline's [`AttributeInterpolation`], what an
	/// attribute eases by, inserted by [`VectorPlugin`].
	pub const INTERPOLATION: AttributeInterpolation =
		AttributeInterpolation::new(Self::interpolate_values);

	/// The value at `share` of the way between two attribute values, `None`
	/// where nothing lies between them.
	fn interpolate_values(
		from: &Value,
		to: &Value,
		share: f32,
	) -> Option<Value> {
		Self::new(from.clone())
			.try_interpolate_stable(&Self::new(to.clone()), share)
			.ok()
			.map(Value::from)
	}
}

impl From<SvgValue> for Value {
	fn from(svg_value: SvgValue) -> Self { svg_value.value }
}

impl TryStableInterpolate for SvgValue {
	type Error = MismatchedUnitsError;

	fn try_interpolate_stable(
		&self,
		other: &Self,
		share: f32,
	) -> Result<Self, Self::Error> {
		match self.kind.interpolate(&other.kind, share)? {
			Some(kind) => {
				let is_text = matches!(self.value, Value::Str(_))
					&& matches!(other.value, Value::Str(_));
				Ok(Self {
					value: kind.write(is_text),
					kind,
				})
			}
			None => Ok(other.clone()),
		}
	}
}

impl SvgKind {
	/// The units a number may carry. Any other suffix makes it a word, ie
	/// `3d`.
	const UNITS: [&'static str; 20] = [
		"%", "px", "em", "rem", "ex", "ch", "pt", "pc", "cm", "mm", "in", "vw",
		"vh", "vmin", "vmax", "deg", "rad", "turn", "s", "ms",
	];

	fn read(value: &Value) -> Self {
		match value {
			Value::Int(number) => Self::Number(*number as f64),
			Value::Uint(number) => Self::Number(*number as f64),
			Value::Float(number) => Self::Number(*number),
			Value::Str(text) => Self::read_text(text.trim()),
			_ => Self::Text,
		}
	}

	fn read_text(text: &str) -> Self {
		Self::read_number(text)
			.or_else(|| Self::read_paint(text))
			.or_else(|| TransformList::read(text).map(Self::Transform))
			.or_else(|| PathData::read(text).map(Self::Path))
			.or_else(|| {
				Scanner::numbers(text)
					.filter(|numbers| numbers.len() > 1)
					.map(Self::Numbers)
			})
			.or_else(|| Self::read_style(text))
			.unwrap_or(Self::Text)
	}

	/// A paint, which without the `ui` feature is a word.
	fn read_paint(_text: &str) -> Option<Self> {
		cfg_if! {
			if #[cfg(feature = "ui")] {
				Paint::read(_text).map(Self::Paint)
			} else {
				None
			}
		}
	}

	/// One number and its unit, if any.
	fn read_number(text: &str) -> Option<Self> {
		let mut scanner = Scanner::new(text);
		scanner.number()?;
		let unit = scanner.rest();
		let number = text[..text.len() - unit.len()].parse::<f64>().ok()?;
		match unit {
			"" => Some(Self::Number(number)),
			unit => Self::UNITS
				.contains(&unit)
				.then(|| Self::Length(number, unit.into())),
		}
	}

	/// Declarations, each a property and its value. A url or a sentence with
	/// a colon in it is no declaration.
	fn read_style(text: &str) -> Option<Self> {
		let declarations = Scanner::split(text, ';')
			.into_iter()
			.filter(|declaration| !declaration.is_empty())
			.map(|declaration| {
				let (property, value) = declaration.split_once(':')?;
				let property = property.trim();
				let is_property = !property.is_empty()
					&& property.chars().all(|ch| {
						ch.is_ascii_lowercase()
							|| ch.is_ascii_digit()
							|| ch == '-' || ch == '_'
					}) || property.starts_with("--");
				(is_property && !value.starts_with("//"))
					.then(|| (property.into(), SvgValue::new(value.trim())))
			})
			.collect::<Option<Vec<_>>>()?;
		(!declarations.is_empty()).then_some(Self::Style(declarations))
	}

	/// What lies at `share` of the way to `other`, `None` for a step.
	fn interpolate(
		&self,
		other: &Self,
		share: f32,
	) -> Result<Option<Self>, MismatchedUnitsError> {
		let lerp = |from: f64, to: f64| from + (to - from) * share as f64;
		match (self, other) {
			(Self::Number(from), Self::Number(to)) => {
				Some(Self::Number(lerp(*from, *to)))
			}
			(Self::Length(from, unit), Self::Length(to, other_unit))
				if unit == other_unit =>
			{
				Some(Self::Length(lerp(*from, *to), unit.clone()))
			}
			#[cfg(feature = "ui")]
			(Self::Paint(from), Self::Paint(to)) => {
				Some(Self::Paint(from.interpolate_stable(to, share)))
			}
			(Self::Transform(from), Self::Transform(to)) => {
				from.interpolate(to, share).map(Self::Transform)
			}
			(Self::Path(from), Self::Path(to)) => {
				from.interpolate(to, share).map(Self::Path)
			}
			(Self::Numbers(from), Self::Numbers(to)) => {
				(from.len() == to.len()).then(|| {
					from.iter()
						.zip(to)
						.map(|(from, to)| from + (to - from) * share)
						.collect::<Vec<_>>()
						.xmap(Self::Numbers)
				})
			}
			(Self::Style(from), Self::Style(to)) => {
				Self::interpolate_style(from, to, share)?
			}
			(Self::Text, Self::Text) => None,
			// `none` is a word as well as a paint, ie a `display`
			#[cfg(feature = "ui")]
			(Self::Paint(Paint::None), Self::Text)
			| (Self::Text, Self::Paint(Paint::None)) => None,
			_ => return Err(MismatchedUnitsError),
		}
		.xok()
	}

	/// Each declaration of `from` on its way to the same property's in `to`,
	/// `None` where their properties differ.
	fn interpolate_style(
		from: &[(SmolStr, SvgValue)],
		to: &[(SmolStr, SvgValue)],
		share: f32,
	) -> Result<Option<Self>, MismatchedUnitsError> {
		let pairs = from
			.iter()
			.map(|(property, value)| {
				to.iter()
					.find(|(other, _)| other == property)
					.map(|(_, other)| (property, value, other))
			})
			.collect::<Option<Vec<_>>>()
			.filter(|pairs| pairs.len() == to.len());
		let Some(pairs) = pairs else {
			return Ok(None);
		};
		pairs
			.into_iter()
			.map(|(property, from, to)| {
				Ok((property.clone(), from.try_interpolate_stable(to, share)?))
			})
			.collect::<Result<Vec<_>, _>>()
			.map(|declarations| Some(Self::Style(declarations)))
	}

	/// This as markup holds it, a number staying one unless `is_text`.
	fn write(&self, is_text: bool) -> Value {
		match self {
			Self::Number(number) if !is_text => Value::Float(*number),
			// as precise as a renderer, which keeps the text short
			Self::Number(number) => Value::str(format!("{}", *number as f32)),
			Self::Length(number, unit) => {
				Value::str(format!("{}{unit}", *number as f32))
			}
			#[cfg(feature = "ui")]
			Self::Paint(paint) => Value::str(paint.to_string()),
			Self::Transform(transform) => Value::str(transform.to_string()),
			Self::Path(path) => Value::str(path.to_string()),
			Self::Numbers(numbers) => numbers
				.iter()
				.map(|number| number.to_string())
				.collect::<Vec<_>>()
				.join(" ")
				.xmap(Value::str),
			Self::Style(declarations) => declarations
				.iter()
				.map(|(property, value)| format!("{property}:{}", value.value))
				.collect::<Vec<_>>()
				.join(";")
				.xmap(Value::str),
			Self::Text => Value::Null,
		}
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use bevy::math::TryStableInterpolate;

	fn between(
		from: impl Into<Value>,
		to: impl Into<Value>,
		share: f32,
	) -> Option<Value> {
		SvgValue::new(from)
			.try_interpolate_stable(&SvgValue::new(to), share)
			.ok()
			.map(Value::from)
	}

	/// Asserts what lies a quarter of the way between each pair of texts.
	fn quarters(cases: &[(&str, &str, &str)]) {
		for (from, to, expected) in cases {
			between(*from, *to, 0.25).xpect_eq(Some(Value::str(*expected)));
		}
	}

	#[beet_core::test]
	fn numbers() {
		between(0, 10., 0.25).xpect_eq(Some(Value::Float(2.5)));
		between("0", 10u32, 0.25).xpect_eq(Some(Value::Float(2.5)));
		quarters(&[("0", "10", "2.5"), ("-.5", "1.5e1", "3.375")]);
	}

	#[beet_core::test]
	fn numbers_in_one_unit() {
		quarters(&[("0px", "10px", "2.5px"), ("0%", "100%", "25%")]);
	}

	#[cfg(feature = "ui")]
	#[beet_core::test]
	fn paints() {
		quarters(&[
			("#000000", "#CCCCCC", "#333333"),
			(
				"var(--leaf)",
				"#CCC",
				"color-mix(in srgb, var(--leaf), #CCCCCC 25%)",
			),
			("none", "#CCCCCC", "#CCCCCC"),
			// a paint among declarations
			("fill:#000000", "fill:#CCCCCC", "fill:#333333"),
		]);
	}

	/// Without the `ui` feature two paints are words, and step.
	#[cfg(not(feature = "ui"))]
	#[beet_core::test]
	fn paints_step() { quarters(&[("#000000", "#CCCCCC", "#CCCCCC")]); }

	#[beet_core::test]
	fn transforms() {
		quarters(&[
			("rotate(0 5 5)", "rotate(360 5 5)", "rotate(90,5,5)"),
			(
				"translate(0, 4) scale(1)",
				"translate(8 0) scale(5)",
				"translate(2,3) scale(2)",
			),
			// what is left out is what svg takes it for
			("scale(1)", "scale(1 5)", "scale(1,2)"),
			("rotate(0)", "rotate(40 4 8)", "rotate(10,1,2)"),
			("rotate(0deg)", "rotate(40deg)", "rotate(10deg)"),
			// other functions step
			("rotate(0)", "scale(2)", "scale(2)"),
		]);
	}

	#[beet_core::test]
	fn paths() {
		quarters(&[
			("M0 0L4 4", "M4 0L8 4", "M1 0L5 4"),
			// alike once absolute
			("M0 0l4 4z", "M4 0 8 4Z", "M1 0L5 4Z"),
			(
				"M0 0A1 1 0 0 1 4 4",
				"M0 0A5 5 0 0 1 8 8",
				"M0 0A2 2 0 0 1 5 5",
			),
			// other commands or flags step
			("M0 0L4 4", "M0 0H4", "M0 0H4"),
			(
				"M0 0A1 1 0 0 1 4 4",
				"M0 0A1 1 0 1 1 4 4",
				"M0 0A1 1 0 1 1 4 4",
			),
		]);
	}

	#[beet_core::test]
	fn lists() {
		quarters(&[
			("0 0 10 10", "4,4,20,20", "1 1 12.5 12.5"),
			// as many numbers or a step
			("0 0", "4 4 4", "4 4 4"),
		]);
	}

	#[beet_core::test]
	fn styles() {
		quarters(&[
			(
				"opacity: 0; width: 0px",
				"width:4px;opacity:1;",
				"opacity:0.25;width:1px",
			),
			// a word among them steps alone
			(
				"display:none;opacity:0",
				"display:inline;opacity:1",
				"display:inline;opacity:0.25",
			),
			// other properties step
			("opacity:0", "width:4px", "width:4px"),
		]);
		// and one that cannot be refuses them all
		between("opacity:0;width:1px", "opacity:1;width:1%", 0.5).xpect_none();
	}

	#[beet_core::test]
	fn words() {
		quarters(&[
			("round", "butt", "butt"),
			("none", "inline", "inline"),
			("inline", "none", "none"),
			("Beet: a root", "a leaf", "a leaf"),
			("https://beetmania.beet.org", "#a", "#a"),
		]);
		between(true, false, 0.).xpect_eq(Some(Value::Bool(false)));
	}

	#[beet_core::test]
	fn refuses_two_kinds() {
		for (from, to) in [
			("12px", "50%"),
			("12", "12px"),
			("12", "auto"),
			("#006C4F", "12"),
			("M0 0L1 1", "rotate(5)"),
			("0 0", "0"),
		] {
			between(from, to, 0.5).xpect_none();
		}
	}
}
