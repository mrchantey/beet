//! What a formula reads and answers: a [`FormulaValue`], a [`FormulaNumber`]
//! or a [`FormulaError`].
use beet_core::prelude::*;
use core::cmp::Ordering;

/// What a cell holds and a formula answers, or why it answers nothing.
pub type FormulaResult = Result<FormulaValue, FormulaError>;

/// A cell's value as a formula reads it.
#[derive(Debug, Default, Clone, PartialEq)]
pub enum FormulaValue {
	/// Nothing, which acts as `0` among numbers and `""` among text.
	#[default]
	Blank,
	/// `TRUE` or `FALSE`.
	Bool(bool),
	/// A number.
	Number(FormulaNumber),
	/// Text.
	Text(SmolStr),
}

impl FormulaValue {
	/// Reads what a person typed into a cell: a number (`1,200`, `2.50`,
	/// `45%`, but never `007`, a code), `TRUE` or `FALSE` in any case, an
	/// error by its code, nothing, else text.
	///
	/// ```
	/// # use beet_core::prelude::*;
	/// # use beet_ui::prelude::*;
	/// FormulaValue::read("1,200").unwrap().xpect_eq(1200.into());
	/// FormulaValue::read("007").unwrap().xpect_eq("007".into());
	/// FormulaValue::read(" ").unwrap().xpect_eq(FormulaValue::Blank);
	/// FormulaValue::read("#N/A").unwrap_err();
	/// ```
	pub fn read(text: &str) -> FormulaResult {
		let text = text.trim();
		if text.is_empty() {
			return Ok(Self::Blank);
		}
		if let Some(code) = FormulaErrorCode::parse(text) {
			return Err(FormulaError::new(code, format!("it holds {text}")));
		}
		if let Some(number) = FormulaNumber::read(text) {
			return Ok(Self::Number(number));
		}
		match Self::read_bool(text) {
			Some(value) => Self::Bool(value),
			None => Self::Text(text.into()),
		}
		.xok()
	}

	/// Reads a text node's or a control's value: one already typed as it is,
	/// text by [`read`](Self::read).
	pub fn from_value(value: &Value) -> FormulaResult {
		match value {
			Value::Null => Self::Blank.xok(),
			Value::Bool(value) => Self::Bool(*value).xok(),
			Value::Int(value) => Self::Number((*value).into()).xok(),
			Value::Uint(value) => match i64::try_from(*value) {
				Ok(value) => Self::Number(value.into()).xok(),
				Err(_) => FormulaNumber::settle(*value as f64).map(Into::into),
			},
			Value::Float(value) => {
				FormulaNumber::settle(*value).map(Into::into)
			}
			Value::Str(text) => Self::read(text),
			value => Self::read(&value.to_string()),
		}
	}

	/// The formula answering this value whatever it is beside, ie `=5` or
	/// `="beets"`.
	pub fn to_source(&self) -> SmolStr {
		match self {
			Self::Text(text) => {
				format!("=\"{}\"", text.replace('"', "\"\""))
			}
			value => format!("={value}"),
		}
		.into()
	}

	/// This value as the text node of its cell holds it.
	pub fn into_value(self) -> Value {
		match self {
			Self::Blank => Value::str(""),
			Self::Bool(value) => Value::Bool(value),
			Self::Number(FormulaNumber::Int(value)) => Value::Int(value),
			Self::Number(FormulaNumber::Float(value)) => Value::Float(value),
			Self::Text(text) => Value::Str(text),
		}
	}

	/// Whether it is nothing.
	pub fn is_blank(&self) -> bool { matches!(self, Self::Blank) }

	/// It as a number: a blank `0`, a boolean `1` or `0`, and text the number
	/// it spells, refusing any other.
	pub fn number(&self) -> Result<FormulaNumber, FormulaError> {
		match self {
			Self::Blank => FormulaNumber::ZERO.xok(),
			Self::Bool(value) => FormulaNumber::Int(*value as i64).xok(),
			Self::Number(number) => (*number).xok(),
			Self::Text(text) => FormulaNumber::read(text).ok_or_else(|| {
				FormulaError::value(format!(
					"the text \"{text}\" is not a number"
				))
			}),
		}
	}

	/// It as a condition: a number is true unless `0`, a blank false, and
	/// text only what it spells.
	pub fn condition(&self) -> Result<bool, FormulaError> {
		match self {
			Self::Blank => false.xok(),
			Self::Bool(value) => (*value).xok(),
			Self::Number(number) => (*number != FormulaNumber::ZERO).xok(),
			Self::Text(text) => Self::read_bool(text).ok_or_else(|| {
				FormulaError::value(format!(
					"the text \"{text}\" is neither true nor false"
				))
			}),
		}
	}

	/// Whether two values are the same, text in any case, a blank the same as
	/// `0`, `""` and false, and values of two kinds never.
	pub fn same(&self, other: &Self) -> bool {
		self.compare(other) == Ok(Ordering::Equal)
	}

	/// How two values order, refusing text against a number or any other two
	/// kinds, which have no order.
	pub fn compare(&self, other: &Self) -> Result<Ordering, FormulaError> {
		match (self, other) {
			(Self::Blank, Self::Blank) => Ordering::Equal.xok(),
			(Self::Blank, Self::Bool(value)) => false.cmp(value).xok(),
			(Self::Blank, Self::Number(value)) => {
				FormulaNumber::ZERO.compare(*value).xok()
			}
			(Self::Blank, Self::Text(text)) => "".cmp(text.as_str()).xok(),
			(_, Self::Blank) => other.compare(self).map(Ordering::reverse),
			(Self::Bool(left), Self::Bool(right)) => left.cmp(right).xok(),
			(Self::Number(left), Self::Number(right)) => {
				left.compare(*right).xok()
			}
			(Self::Text(left), Self::Text(right)) => {
				left.to_lowercase().cmp(&right.to_lowercase()).xok()
			}
			_ => Err(FormulaError::value(format!(
				"{} and {} have no order",
				self.described(),
				other.described()
			))),
		}
	}

	/// It in a sentence, ie `the text "n/a"`.
	pub(super) fn described(&self) -> String {
		match self {
			Self::Blank => "nothing".into(),
			Self::Bool(value) => value.to_string(),
			Self::Number(number) => format!("the number {number}"),
			Self::Text(text) => format!("the text \"{text}\""),
		}
	}

	fn read_bool(text: &str) -> Option<bool> {
		match text {
			text if text.eq_ignore_ascii_case("true") => Some(true),
			text if text.eq_ignore_ascii_case("false") => Some(false),
			_ => None,
		}
	}
}

/// The value as text joins it, ie `=Price & " each"`.
impl core::fmt::Display for FormulaValue {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		match self {
			Self::Blank => Ok(()),
			Self::Bool(value) => value.fmt(f),
			Self::Number(number) => number.fmt(f),
			Self::Text(text) => text.fmt(f),
		}
	}
}

impl From<bool> for FormulaValue {
	fn from(value: bool) -> Self { Self::Bool(value) }
}
impl From<i64> for FormulaValue {
	fn from(value: i64) -> Self { Self::Number(value.into()) }
}
impl From<FormulaNumber> for FormulaValue {
	fn from(number: FormulaNumber) -> Self { Self::Number(number) }
}
/// Text, one with nothing in it a blank.
impl From<&str> for FormulaValue {
	fn from(text: &str) -> Self {
		match text.is_empty() {
			true => Self::Blank,
			false => Self::Text(text.into()),
		}
	}
}
impl From<String> for FormulaValue {
	fn from(text: String) -> Self { text.as_str().into() }
}

/// A formula's number, exact while it is an integer and otherwise a float
/// held to 15 significant digits, so `0.1 + 0.2` is `0.3`.
///
/// An integral float is always held as the integer it is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FormulaNumber {
	/// An integer.
	Int(i64),
	/// A number with a fraction, or one past every integer held.
	Float(f64),
}

/// Which way a number is cut to its digits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Rounding {
	/// To the nearest, a half away from zero.
	Nearest,
	/// Away from zero.
	Up,
	/// Toward zero.
	Down,
}

impl FormulaNumber {
	/// `0`.
	pub const ZERO: Self = Self::Int(0);
	/// The significant digits a float is held to.
	const DIGITS: usize = 15;
	/// The largest float every integer up to is exact.
	const MAX_EXACT: f64 = 9_007_199_254_740_992.;

	/// `float` as a formula answers it: the integer it is, else held to 15
	/// significant digits, refusing what is no number.
	pub fn settle(float: f64) -> Result<Self, FormulaError> {
		if !float.is_finite() {
			return Err(FormulaError::new(
				FormulaErrorCode::Number,
				"the number is too large",
			));
		}
		if let Some(int) = Self::integral(float) {
			return Self::Int(int).xok();
		}
		// the shortest way to a decimal number of so many digits is its text
		let settled = format!("{float:.*e}", Self::DIGITS - 1)
			.parse::<f64>()
			.unwrap_or(float);
		match Self::integral(settled) {
			Some(int) => Self::Int(int),
			None => Self::Float(settled),
		}
		.xok()
	}

	/// The integer `float` is.
	fn integral(float: f64) -> Option<i64> {
		(libm::trunc(float) == float && float.abs() <= Self::MAX_EXACT)
			.then_some(float as i64)
	}

	/// Reads a number as a person writes one: a sign, thousands separated by
	/// commas, a fraction, an exponent and a percent sign, and `None` for a
	/// number led by zeros, which is a code.
	pub fn read(text: &str) -> Option<Self> {
		let text = text.trim();
		let (body, percent) = match text.strip_suffix('%') {
			Some(body) => (body.trim_end(), true),
			None => (text, false),
		};
		let (negative, body) = match body.strip_prefix(['-', '−']) {
			Some(body) => (true, body),
			None => (false, body.strip_prefix('+').unwrap_or(body)),
		};
		let (mantissa, exponent) = match body.split_once(['e', 'E']) {
			Some((mantissa, exponent)) => {
				(mantissa, Some(exponent.parse::<i32>().ok()?))
			}
			None => (body, None),
		};
		let (whole, fraction) = match mantissa.split_once('.') {
			Some((whole, fraction)) => (whole, Some(fraction)),
			None => (mantissa, None),
		};
		let is_digits =
			|part: &str| part.bytes().all(|byte| byte.is_ascii_digit());
		// commas only ever part whole thousands
		let whole = match whole.split_once(',') {
			Some((first, rest)) => {
				let groups = rest.split(',');
				if first.is_empty()
					|| first.len() > 3
					|| groups.clone().any(|group| group.len() != 3)
				{
					return None;
				}
				format!("{first}{}", groups.collect::<String>())
			}
			None => whole.to_string(),
		};
		let is_number = is_digits(&whole)
			&& fraction.is_none_or(|part| !part.is_empty() && is_digits(part))
			&& (!whole.is_empty() || fraction.is_some())
			&& (whole.len() < 2 || !whole.starts_with('0'));
		if !is_number {
			return None;
		}
		let sign = if negative { "-" } else { "" };
		if fraction.is_none()
			&& exponent.is_none()
			&& !percent
			&& let Ok(int) = format!("{sign}{whole}").parse::<i64>()
		{
			return Some(Self::Int(int));
		}
		let exponent = exponent.unwrap_or(0).checked_sub(2 * percent as i32)?;
		format!("{sign}{whole}.{}e{exponent}", fraction.unwrap_or("0"))
			.parse::<f64>()
			.ok()
			.and_then(|float| Self::settle(float).ok())
	}

	/// It as a float.
	pub fn to_f64(self) -> f64 {
		match self {
			Self::Int(int) => int as f64,
			Self::Float(float) => float,
		}
	}

	/// How two numbers order.
	pub fn compare(self, other: Self) -> Ordering {
		match (self, other) {
			(Self::Int(left), Self::Int(right)) => left.cmp(&right),
			(left, right) => left
				.to_f64()
				.partial_cmp(&right.to_f64())
				.unwrap_or(Ordering::Equal),
		}
	}

	pub(super) fn add(self, other: Self) -> Result<Self, FormulaError> {
		self.exactly(other, i64::checked_add, |left, right| left + right)
	}

	pub(super) fn subtract(self, other: Self) -> Result<Self, FormulaError> {
		self.exactly(other, i64::checked_sub, |left, right| left - right)
	}

	pub(super) fn multiply(self, other: Self) -> Result<Self, FormulaError> {
		self.exactly(other, i64::checked_mul, |left, right| left * right)
	}

	pub(super) fn divide(self, other: Self) -> Result<Self, FormulaError> {
		if other == Self::ZERO {
			return Err(FormulaError::DIVIDED_BY_ZERO);
		}
		let exact = |left: i64, right: i64| {
			left.checked_rem(right)
				.filter(|rest| *rest == 0)
				.and_then(|_| left.checked_div(right))
		};
		self.exactly(other, exact, |left, right| left / right)
	}

	/// The remainder of dividing by `other`, of `other`'s sign.
	pub(super) fn modulo(self, other: Self) -> Result<Self, FormulaError> {
		if other == Self::ZERO {
			return Err(FormulaError::DIVIDED_BY_ZERO);
		}
		let exact = |left: i64, right: i64| {
			let rest = left.checked_rem(right)?;
			match rest != 0 && (rest < 0) != (right < 0) {
				true => rest.checked_add(right),
				false => Some(rest),
			}
		};
		self.exactly(other, exact, |left, right| {
			left - right * libm::floor(left / right)
		})
	}

	pub(super) fn power(self, exponent: Self) -> Result<Self, FormulaError> {
		if self == Self::ZERO {
			return match exponent.compare(Self::ZERO) {
				Ordering::Less => Err(FormulaError::DIVIDED_BY_ZERO),
				Ordering::Equal => Err(FormulaError::new(
					FormulaErrorCode::Number,
					"0 to the power 0 has no answer",
				)),
				Ordering::Greater => Self::ZERO.xok(),
			};
		}
		if self.to_f64() < 0. && matches!(exponent, Self::Float(_)) {
			return Err(FormulaError::new(
				FormulaErrorCode::Number,
				format!("{self} is negative, and {exponent} is no whole power"),
			));
		}
		let exact = |base: i64, exponent: i64| {
			base.checked_pow(u32::try_from(exponent).ok()?)
		};
		self.exactly(exponent, exact, libm::pow)
	}

	pub(super) fn square_root(self) -> Result<Self, FormulaError> {
		if self.to_f64() < 0. {
			return Err(FormulaError::new(
				FormulaErrorCode::Number,
				format!("{self} is negative, and has no square root"),
			));
		}
		Self::settle(libm::sqrt(self.to_f64()))
	}

	pub(super) fn floor(self) -> Result<Self, FormulaError> {
		match self {
			Self::Int(_) => self.xok(),
			Self::Float(float) => Self::settle(libm::floor(float)),
		}
	}

	pub(super) fn absolute(self) -> Result<Self, FormulaError> {
		match self.to_f64() < 0. {
			true => Self::ZERO.subtract(self),
			false => self.xok(),
		}
	}

	/// It cut to `places` after the point, before it where negative, worked
	/// out in decimal so `2.675` to two places is `2.68`.
	pub(super) fn round(
		self,
		places: Self,
		rounding: Rounding,
	) -> Result<Self, FormulaError> {
		// past the digits any number holds, more places change nothing
		let places = places.to_f64().clamp(-400., 400.) as i32;
		// its digits and how many of them are after the point
		let (digits, after) = match self {
			Self::Int(int) => (int.unsigned_abs() as u128, 0),
			Self::Float(float) => {
				let text = format!("{:.*e}", Self::DIGITS - 1, float.abs());
				let (mantissa, exponent) =
					text.split_once('e').unwrap_or((&text, "0"));
				(
					mantissa.replace('.', "").parse::<u128>().unwrap_or(0),
					Self::DIGITS as i32
						- 1 - exponent.parse::<i32>().unwrap_or(0),
				)
			}
		};
		let dropped = after - places;
		if dropped <= 0 {
			return self.xok();
		}
		let unit = u32::try_from(dropped)
			.ok()
			.and_then(|dropped| 10u128.checked_pow(dropped));
		let (kept, rest, half) = match unit {
			Some(unit) => {
				let rest = digits % unit;
				(digits / unit, rest, rest * 2 >= unit)
			}
			// every digit is dropped
			None => (0, digits, false),
		};
		let carries = match rounding {
			Rounding::Nearest => half,
			Rounding::Up => rest > 0,
			Rounding::Down => false,
		};
		let sign = if self.to_f64() < 0. { "-" } else { "" };
		format!("{sign}{}e{}", kept + carries as u128, -places)
			.parse::<f64>()
			.unwrap_or(f64::INFINITY)
			.xmap(Self::settle)
	}

	/// `exact` of two integers where it has an answer, else `float` settled.
	fn exactly(
		self,
		other: Self,
		exact: impl FnOnce(i64, i64) -> Option<i64>,
		float: impl FnOnce(f64, f64) -> f64,
	) -> Result<Self, FormulaError> {
		if let (Self::Int(left), Self::Int(right)) = (self, other)
			&& let Some(int) = exact(left, right)
		{
			return Self::Int(int).xok();
		}
		Self::settle(float(self.to_f64(), other.to_f64()))
	}
}

impl From<i64> for FormulaNumber {
	fn from(int: i64) -> Self { Self::Int(int) }
}

impl core::fmt::Display for FormulaNumber {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		match self {
			Self::Int(int) => int.fmt(f),
			Self::Float(float) => float.fmt(f),
		}
	}
}

/// Why a formula has no answer: a code its cell shows, and the reason in
/// words, its cell's `title`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormulaError {
	code: FormulaErrorCode,
	reason: SmolStr,
	/// The cell it arose in, where a formula read it from another.
	origin: Option<SmolStr>,
}

impl FormulaError {
	pub(super) const DIVIDED_BY_ZERO: Self = Self {
		code: FormulaErrorCode::DividedByZero,
		reason: SmolStr::new_static("it divides by zero"),
		origin: None,
	};

	/// An error of `code`, its `reason` a clause.
	pub fn new(code: FormulaErrorCode, reason: impl Into<SmolStr>) -> Self {
		Self {
			code,
			reason: reason.into(),
			origin: None,
		}
	}

	/// A value of the wrong kind.
	pub(super) fn value(reason: impl Into<SmolStr>) -> Self {
		Self::new(FormulaErrorCode::Value, reason)
	}

	/// The code the cell shows.
	pub fn code(&self) -> FormulaErrorCode { self.code }

	/// It as read from the cell `origin`, kept through every cell after.
	pub(super) fn from_cell(mut self, origin: impl FnOnce() -> String) -> Self {
		if self.origin.is_none() {
			self.origin = Some(origin().into());
		}
		self
	}
}

/// The reason, and the cell it arose in where that is another.
impl core::fmt::Display for FormulaError {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		if let Some(origin) = &self.origin {
			write!(f, "{origin}: ")?;
		}
		self.reason.fmt(f)
	}
}

impl core::error::Error for FormulaError {}

/// The codes an error shows as, a spreadsheet's where it has one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FormulaErrorCode {
	/// `#DIV/0!`, a division by zero.
	DividedByZero,
	/// `#NAME?`, a column, a table or a function nothing is called.
	Name,
	/// `#REF!`, a slot outside its table.
	Reference,
	/// `#VALUE!`, a value of the wrong kind.
	Value,
	/// `#NUM!`, arithmetic with no answer.
	Number,
	/// `#N/A`, a key no row has.
	NotAvailable,
	/// `#CYCLE!`, a formula that reads itself.
	Circle,
	/// `#ERROR!`, text that is no formula.
	Syntax,
}

impl FormulaErrorCode {
	/// Every code.
	pub const ALL: [Self; 8] = [
		Self::DividedByZero,
		Self::Name,
		Self::Reference,
		Self::Value,
		Self::Number,
		Self::NotAvailable,
		Self::Circle,
		Self::Syntax,
	];

	/// The code as its cell shows it.
	pub fn as_str(self) -> &'static str {
		match self {
			Self::DividedByZero => "#DIV/0!",
			Self::Name => "#NAME?",
			Self::Reference => "#REF!",
			Self::Value => "#VALUE!",
			Self::Number => "#NUM!",
			Self::NotAvailable => "#N/A",
			Self::Circle => "#CYCLE!",
			Self::Syntax => "#ERROR!",
		}
	}

	/// The code `text` is.
	pub fn parse(text: &str) -> Option<Self> {
		Self::ALL.into_iter().find(|code| code.as_str() == text)
	}
}

impl core::fmt::Display for FormulaErrorCode {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		self.as_str().fmt(f)
	}
}

#[cfg(test)]
mod test {
	use super::*;

	fn number(text: &str) -> Option<String> {
		FormulaNumber::read(text).map(|number| number.to_string())
	}

	#[beet_core::test]
	fn reads_numbers_as_people_write_them() {
		for (text, expected) in [
			("0", "0"),
			("-12", "-12"),
			("+3", "3"),
			("−3", "-3"),
			("1,200", "1200"),
			("1,234,567.50", "1234567.5"),
			("2.50", "2.5"),
			(".5", "0.5"),
			("45%", "0.45"),
			("12.5 %", "0.125"),
			("1.5E-2", "0.015"),
			("9223372036854775807", "9223372036854775807"),
		] {
			number(text).xpect_eq(Some(expected.to_string()));
		}
		for text in [
			"",
			"007",
			"00",
			"1,20",
			"1,2000",
			",200",
			"5.",
			"1.2.3",
			"1 2",
			"$5",
			"e5",
			"-",
			"%",
			"NaN",
			"inf",
			"1e999",
			"2026-01-02",
		] {
			number(text).xpect_none();
		}
	}

	/// A float is held to 15 digits, and an integral one is an integer.
	#[beet_core::test]
	fn settles_floats() {
		FormulaNumber::settle(0.1 + 0.2)
			.unwrap()
			.xpect_eq(FormulaNumber::Float(0.3));
		FormulaNumber::settle(1.1 * 1.1 * 100.)
			.unwrap()
			.xpect_eq(FormulaNumber::Int(121));
		FormulaNumber::settle(f64::NAN).unwrap_err();
		// past every integer a cell holds, a sum goes on as a float
		FormulaNumber::Int(i64::MAX)
			.add(1.into())
			.unwrap()
			.xpect_eq(FormulaNumber::Float(9.22337203685478e18));
	}

	#[beet_core::test]
	fn rounds_in_decimal() {
		let round = |float: f64, places: i64, rounding| {
			FormulaNumber::settle(float)
				.unwrap()
				.round(places.into(), rounding)
				.unwrap()
				.to_string()
		};
		round(2.675, 2, Rounding::Nearest).xpect_eq("2.68");
		round(1.005, 2, Rounding::Nearest).xpect_eq("1.01");
		round(-2.5, 0, Rounding::Nearest).xpect_eq("-3");
		round(1234., -2, Rounding::Nearest).xpect_eq("1200");
		round(49., -2, Rounding::Nearest).xpect_eq("0");
		round(49., -2, Rounding::Up).xpect_eq("100");
		round(3.14159, 3, Rounding::Down).xpect_eq("3.141");
		round(3.14159, 400, Rounding::Down).xpect_eq("3.14159");
		round(-3.2, 0, Rounding::Up).xpect_eq("-4");
		round(7., -400, Rounding::Nearest).xpect_eq("0");
	}

	/// The remainder takes the divisor's sign, as a spreadsheet's does.
	#[beet_core::test]
	fn divides_with_a_remainder() {
		let modulo = |left: f64, right: f64| {
			FormulaNumber::settle(left)
				.unwrap()
				.modulo(FormulaNumber::settle(right).unwrap())
				.map(|number| number.to_string())
		};
		modulo(-3., 2.).unwrap().xpect_eq("1");
		modulo(3., -2.).unwrap().xpect_eq("-1");
		modulo(5.5, 2.).unwrap().xpect_eq("1.5");
		modulo(5., 0.)
			.unwrap_err()
			.code()
			.as_str()
			.xpect_eq("#DIV/0!");
	}

	#[beet_core::test]
	fn compares_values() {
		let value = |text: &str| FormulaValue::read(text).unwrap();
		value("Beets").same(&value("beets")).xpect_true();
		value("").same(&value("0")).xpect_true();
		value("0").same(&value("")).xpect_true();
		value("").same(&FormulaValue::Bool(false)).xpect_true();
		value("a").same(&value("1")).xpect_false();
		value("2")
			.compare(&value("10"))
			.unwrap()
			.xpect_eq(Ordering::Less);
		value("a")
			.compare(&value("1"))
			.unwrap_err()
			.to_string()
			.xpect_contains("the text \"a\" and the number 1 have no order");
	}
}
