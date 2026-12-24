//! The functions a formula calls, each meaning what a spreadsheet's of the
//! same name does.
use super::formula_value::Rounding;
use super::*;
use beet_core::prelude::*;

/// Declares every function by its name, the fewest and the most values it
/// takes, and what it answers.
macro_rules! functions {
	($($(#[$docs:meta])* $variant:ident $name:literal $fewest:literal $most:expr;)*) => {
		/// A function a formula calls, its name read in any case.
		#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
		pub enum FormulaFunction {
			$($(#[$docs])* $variant,)*
		}

		impl FormulaFunction {
			/// Every function.
			pub const ALL: &'static [Self] = &[$(Self::$variant,)*];

			/// Its name in lowercase.
			pub fn name(self) -> &'static str {
				match self { $(Self::$variant => $name,)* }
			}

			/// The fewest and the most values it takes.
			pub fn arity(self) -> (usize, usize) {
				match self { $(Self::$variant => ($fewest, $most),)* }
			}
		}
	};
}

/// As many values as are given.
const ANY: usize = usize::MAX;

functions! {
	/// Every number added.
	Sum "sum" 1 ANY;
	/// The mean of every number.
	Average "average" 1 ANY;
	/// The least number, `0` among none.
	Min "min" 1 ANY;
	/// The greatest number, `0` among none.
	Max "max" 1 ANY;
	/// How many values are numbers.
	Count "count" 1 ANY;
	/// How many values are anything.
	CountA "counta" 1 ANY;
	/// Every number multiplied.
	Product "product" 1 ANY;
	/// The middle number.
	Median "median" 1 ANY;
	/// Whether every condition holds.
	And "and" 1 ANY;
	/// Whether any condition holds.
	Or "or" 1 ANY;
	/// Every value joined as text.
	Concat "concat" 1 ANY;
	/// The second value where the first holds, else the third.
	If "if" 2 3;
	/// The first value, or the second where that is an error.
	IfError "iferror" 2 2;
	/// Whether a condition does not hold.
	Not "not" 1 1;
	/// Whether a cell holds nothing.
	IsBlank "isblank" 1 1;
	/// A number without its sign.
	Abs "abs" 1 1;
	/// A number to so many places, a half away from zero.
	Round "round" 2 2;
	/// A number to so many places, away from zero.
	RoundUp "roundup" 2 2;
	/// A number to so many places, toward zero.
	RoundDown "rounddown" 2 2;
	/// The integer at or below a number.
	Int "int" 1 1;
	/// The remainder of a division, of the divisor's sign.
	Mod "mod" 2 2;
	/// A number's square root.
	Sqrt "sqrt" 1 1;
	/// A number raised to a power.
	Power "power" 2 2;
	/// How many characters text has.
	Len "len" 1 1;
	/// Text in capitals.
	Upper "upper" 1 1;
	/// Text in small letters.
	Lower "lower" 1 1;
	/// Text with single spaces between its words and none around it.
	Trim "trim" 1 1;
	/// The first characters of text, one unless told.
	Left "left" 1 2;
	/// The last characters of text, one unless told.
	Right "right" 1 2;
	/// Characters of text from a place, counted from 1, and how many.
	Mid "mid" 3 3;
	/// A number as text with so many places, two unless told, its thousands
	/// parted by commas unless the third value says not to.
	Fixed "fixed" 1 3;
}

impl FormulaFunction {
	/// The function called `name`, in any case.
	pub fn parse(name: &str) -> Option<Self> {
		Self::ALL
			.iter()
			.copied()
			.find(|function| function.name().eq_ignore_ascii_case(name))
	}

	/// Whether it folds as many values as it is given into one, so it reads
	/// a range, and a column whole where that is all it is given.
	pub fn is_aggregate(self) -> bool { self.arity().1 == ANY }

	/// Whether it reads the value at `index` as a number, and refuses one
	/// that is none. An aggregate, which passes over some, never does.
	pub(super) fn reads_number(self, index: usize) -> bool {
		match self {
			Self::Left | Self::Right | Self::Mid => index > 0,
			Self::Fixed => index < 2,
			Self::Abs
			| Self::Round
			| Self::RoundUp
			| Self::RoundDown
			| Self::Int
			| Self::Mod
			| Self::Sqrt
			| Self::Power => true,
			_ => false,
		}
	}

	/// How many values it takes, in words.
	pub(super) fn takes(self) -> String {
		let count = |count: usize| match count {
			1 => "1 value".to_string(),
			count => format!("{count} values"),
		};
		match self.arity() {
			(fewest, ANY) => format!("at least {}", count(fewest)),
			(fewest, most) if fewest == most => count(fewest),
			(fewest, most) => format!("{fewest} to {}", count(most)),
		}
	}

	/// Its answer for `values`, already worked out. An aggregate folds
	/// through a [`FormulaFold`], and `if`, `iferror` and `isblank` choose
	/// what to work out, so the evaluator answers those.
	pub(super) fn answer(
		self,
		numbers: &[FormulaNumber],
		text: &FormulaValue,
	) -> FormulaResult {
		let number = |index: usize| {
			numbers.get(index).copied().unwrap_or(FormulaNumber::ZERO)
		};
		let answer = match self {
			Self::Abs => number(0).absolute()?.into(),
			Self::Round => {
				number(0).round(number(1), Rounding::Nearest)?.into()
			}
			Self::RoundUp => number(0).round(number(1), Rounding::Up)?.into(),
			Self::RoundDown => {
				number(0).round(number(1), Rounding::Down)?.into()
			}
			Self::Int => number(0).floor()?.into(),
			Self::Mod => number(0).modulo(number(1))?.into(),
			Self::Sqrt => number(0).square_root()?.into(),
			Self::Power => number(0).power(number(1))?.into(),
			Self::Not => (!text.condition()?).into(),
			Self::Len => (text.to_string().chars().count() as i64).into(),
			Self::Upper => text.to_string().to_uppercase().into(),
			Self::Lower => text.to_string().to_lowercase().into(),
			Self::Trim => text
				.to_string()
				.split(' ')
				.filter(|word| !word.is_empty())
				.collect::<Vec<_>>()
				.join(" ")
				.into(),
			_ => FormulaValue::Blank,
		};
		Ok(answer)
	}

	/// Characters `start` to `start + count` of `text`.
	pub(super) fn characters(
		text: &str,
		start: usize,
		count: usize,
	) -> FormulaValue {
		text.chars()
			.skip(start)
			.take(count)
			.collect::<String>()
			.into()
	}

	/// How many characters `number` asks for, refusing a negative count.
	pub(super) fn character_count(
		number: FormulaNumber,
	) -> Result<usize, FormulaError> {
		let count = number.to_f64();
		match count < 0. {
			true => Err(FormulaError::value(format!(
				"{number} is no count of characters"
			))),
			// a float to an integer saturates
			false => (count as usize).xok(),
		}
	}

	/// `number` as text of `places`, its thousands parted by `separator`.
	pub(super) fn fixed(
		number: FormulaNumber,
		places: FormulaNumber,
		separator: &str,
	) -> FormulaResult {
		let rounded = number.round(places, Rounding::Nearest)?;
		let places = places.to_f64().clamp(0., 127.) as usize;
		let text = match rounded {
			// an integer keeps every digit
			FormulaNumber::Int(int) if places == 0 => int.to_string(),
			FormulaNumber::Int(int) => format!("{int}.{:0<places$}", ""),
			FormulaNumber::Float(float) => format!("{float:.places$}"),
		};
		let (sign, digits) = match text.strip_prefix('-') {
			Some(digits) => ("-", digits),
			None => ("", text.as_str()),
		};
		let (whole, fraction) = match digits.split_once('.') {
			Some((whole, fraction)) => (whole, format!(".{fraction}")),
			None => (digits, String::new()),
		};
		let mut out = sign.to_string();
		for (index, digit) in whole.char_indices() {
			if index > 0 && (whole.len() - index).is_multiple_of(3) {
				out.push_str(separator);
			}
			out.push(digit);
		}
		out.push_str(&fraction);
		// text, however much it looks a number
		FormulaValue::Text(out.into()).xok()
	}
}

/// An aggregate part way through the values it folds.
#[derive(Debug)]
pub(super) struct FormulaFold {
	function: FormulaFunction,
	/// How many values it took.
	count: usize,
	/// The sum, the product, the least or the greatest so far.
	number: Option<FormulaNumber>,
	/// The numbers a median orders.
	numbers: Vec<FormulaNumber>,
	/// Whether `and` or `or` is settled against its default.
	is_flipped: bool,
	/// The text `concat` joined.
	text: String,
}

impl FormulaFold {
	pub fn new(function: FormulaFunction) -> Self {
		Self {
			function,
			count: 0,
			number: None,
			numbers: Vec::new(),
			is_flipped: false,
			text: String::new(),
		}
	}

	/// Whether it folds numbers, so text given it is a mistake.
	pub fn reads_numbers(&self) -> bool {
		!matches!(
			self.function,
			FormulaFunction::Count
				| FormulaFunction::CountA
				| FormulaFunction::And
				| FormulaFunction::Or
				| FormulaFunction::Concat
		)
	}

	/// Whether it reads `value` where a slot holds it, `and` and `or`
	/// passing over the text a range covers.
	pub fn reads(&self, value: &FormulaValue) -> bool {
		let is_condition =
			matches!(self.function, FormulaFunction::And | FormulaFunction::Or);
		!(is_condition && matches!(value, FormulaValue::Text(_)))
	}

	/// Folds in `value`, which the evaluator gives only where the function
	/// reads its kind.
	pub fn push(&mut self, value: &FormulaValue) -> Result<(), FormulaError> {
		match self.function {
			FormulaFunction::Count => {
				self.count += matches!(value, FormulaValue::Number(_)) as usize;
				return Ok(());
			}
			FormulaFunction::CountA => {
				self.count += !value.is_blank() as usize;
				return Ok(());
			}
			FormulaFunction::Concat => {
				self.text.push_str(&value.to_string());
				return Ok(());
			}
			_ if value.is_blank() => return Ok(()),
			FormulaFunction::And => self.is_flipped |= !value.condition()?,
			FormulaFunction::Or => self.is_flipped |= value.condition()?,
			FormulaFunction::Median => self.numbers.push(value.number()?),
			function => {
				let next = value.number()?;
				self.number = match (self.number, function) {
					(None, _) => next,
					(Some(number), FormulaFunction::Product) => {
						number.multiply(next)?
					}
					(Some(number), FormulaFunction::Min) => {
						match next.compare(number).is_lt() {
							true => next,
							false => number,
						}
					}
					(Some(number), FormulaFunction::Max) => {
						match next.compare(number).is_gt() {
							true => next,
							false => number,
						}
					}
					(Some(number), _) => number.add(next)?,
				}
				.xmap(Some);
			}
		}
		self.count += 1;
		Ok(())
	}

	/// What the values fold to.
	pub fn finish(mut self) -> FormulaResult {
		let count = FormulaNumber::Int(self.count as i64);
		let none = |code, what: &str| {
			Err(FormulaError::new(
				code,
				format!("there are no numbers to {what}"),
			))
		};
		let answer = match self.function {
			FormulaFunction::Count | FormulaFunction::CountA => count.into(),
			FormulaFunction::And => (!self.is_flipped).into(),
			FormulaFunction::Or => self.is_flipped.into(),
			FormulaFunction::Concat => self.text.into(),
			FormulaFunction::Average => match self.number {
				Some(sum) => sum.divide(count)?.into(),
				None => {
					return none(FormulaErrorCode::DividedByZero, "average");
				}
			},
			FormulaFunction::Median => {
				self.numbers.sort_by(|left, right| left.compare(*right));
				let middle = self.numbers.len() / 2;
				match (
					self.numbers.get(middle),
					middle
						.checked_sub(1)
						.and_then(|below| self.numbers.get(below)),
				) {
					(Some(upper), Some(lower))
						if self.numbers.len().is_multiple_of(2) =>
					{
						lower.add(*upper)?.divide(2.into())?.into()
					}
					(Some(middle), _) => (*middle).into(),
					(None, _) => {
						return none(
							FormulaErrorCode::Number,
							"find the middle of",
						);
					}
				}
			}
			_ => self.number.unwrap_or(FormulaNumber::ZERO).into(),
		};
		Ok(answer)
	}
}
