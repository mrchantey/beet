use crate::prelude::*;
use alloc::string::String;
#[cfg(feature = "serde")]
use alloc::string::ToString;
use core::fmt;

/// A count, a measure, a rate or an amount as a vendor writes it, held in
/// millionths wide enough for any [`Money`].
///
/// Reads from a string or a JSON number, and writes as a JSON number:
///
/// - A string is read digit by digit.
/// - A JSON number reaches a type through an [`f64`], as does everything serde
///   buffers for a flattened or an untagged type. A float names every number
///   of up to [`f64::DIGITS`] significant digits apart, so its shortest
///   spelling is what the vendor wrote. A longer spelling is refused rather
///   than guessed at.
/// - A value of more digits than that is written as a string, which reads back
///   exactly, as is every value in a format that is not human readable.
///
/// ```
/// # use beet_core::prelude::*;
/// Decimal::parse("0.004525").unwrap().to_string().xpect_eq("0.004525");
/// Decimal::parse("2.500").unwrap().to_string().xpect_eq("2.5");
/// Decimal::parse("0.1234567").unwrap_err();
/// ```
#[derive(
	Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Reflect,
)]
#[reflect(Debug, Default, PartialEq, Hash)]
#[reflect(@ValueSchema::F64(F64Schema::default()))]
#[cfg_attr(feature = "serde", reflect(Serialize, Deserialize))]
pub struct Decimal(i128);

impl Decimal {
	/// The digits held after the point.
	pub(super) const PLACES: u32 = 6;
	/// The millionths in one.
	#[cfg(feature = "serde")]
	const ONE: i128 = 10i128.pow(Self::PLACES);

	/// A count of millionths, ie `2_500_000` for `2.5`.
	pub const fn from_millionths(millionths: i128) -> Self { Self(millionths) }

	/// The value in millionths.
	pub const fn millionths(&self) -> i128 { self.0 }

	/// Parse digits with an optional sign and point, ie `-10.99`. `Display` is
	/// its inverse, trailing zeros aside.
	///
	/// # Errors
	/// Errors on any other shape, an exponent included, past six places rather
	/// than rounding, and out of range.
	pub fn parse(decimal: &str) -> Result<Self> {
		Self::parse_scaled(decimal, Self::PLACES).map(Self)
	}

	/// This amount in `currency`.
	///
	/// # Errors
	/// Errors where digits past the currency's own are not zero, ie `10.995`
	/// in `AUD`, and past what a [`Money`] holds.
	pub fn to_money(&self, currency: Currency) -> Result<Money> {
		let places = currency.decimal_digits() as u32;
		let unit = 10i128.pow(Self::PLACES - places);
		if self.0 % unit != 0 {
			bevybail!(
				"`{self}` is no amount of {currency}, which has {places} \
				 decimal places"
			);
		}
		i64::try_from(self.0 / unit)
			.map(|minor_units| Money::from_minor_units(minor_units, currency))
			.map_err(|_| bevyhow!("`{self} {currency}` is out of range"))
	}

	/// `decimal` counted in units of its last of `places`, ie `1099` for
	/// `10.99` at two.
	pub(super) fn parse_scaled(decimal: &str, places: u32) -> Result<i128> {
		let (negative, digits) = match decimal.strip_prefix('-') {
			Some(digits) => (true, digits),
			None => (false, decimal),
		};
		let (whole, fraction) = match digits.split_once('.') {
			Some((whole, fraction)) => (whole, Some(fraction)),
			None => (digits, None),
		};
		let is_digits = |text: &str| {
			!text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
		};
		if !is_digits(whole) || !fraction.is_none_or(is_digits) {
			bevybail!("`{decimal}` is not a decimal, ie `10.99`");
		}
		let fraction = fraction.unwrap_or_default().trim_end_matches('0');
		let Some(padding) = (places as usize).checked_sub(fraction.len())
		else {
			bevybail!("`{decimal}` has more than {places} decimal places");
		};
		// counted below zero, where an integer reaches one further
		let below = whole
			.bytes()
			.chain(fraction.bytes())
			.chain(core::iter::repeat_n(b'0', padding))
			.try_fold(0i128, |total, byte| {
				total.checked_mul(10)?.checked_sub((byte - b'0') as i128)
			});
		match negative {
			true => below,
			false => below.and_then(i128::checked_neg),
		}
		.ok_or_else(|| bevyhow!("`{decimal}` is out of range"))
	}

	/// The inverse of [`parse_scaled`](Self::parse_scaled), every one of the
	/// `places` written.
	pub(super) fn format_scaled(scaled: i128, places: u32) -> String {
		let sign = if scaled < 0 { "-" } else { "" };
		let unit = 10u128.pow(places);
		let whole = scaled.unsigned_abs() / unit;
		let fraction = scaled.unsigned_abs() % unit;
		match places as usize {
			0 => alloc::format!("{sign}{whole}"),
			width => alloc::format!("{sign}{whole}.{fraction:0width$}"),
		}
	}

	/// The number `float` was written as, see [`Decimal`].
	#[cfg(feature = "serde")]
	fn from_float(float: f64) -> Result<Self> {
		// the shortest digits naming this float, never an exponent
		let text = float.to_string();
		let digits: String =
			text.chars().filter(char::is_ascii_digit).collect();
		if digits.trim_matches('0').len() > f64::DIGITS as usize {
			bevybail!(
				"the number `{text}` has more digits than a float holds \
				 exactly, a longer decimal is read from a string"
			);
		}
		Self::parse(&text)
	}
}

/// The digits with no trailing zeros, ie `2.5`.
impl fmt::Display for Decimal {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		let text = Self::format_scaled(self.0, Self::PLACES);
		formatter.write_str(text.trim_end_matches('0').trim_end_matches('.'))
	}
}

impl core::str::FromStr for Decimal {
	type Err = BevyError;
	fn from_str(text: &str) -> Result<Self> { Self::parse(text) }
}

/// The amount alone.
impl From<Money> for Decimal {
	fn from(money: Money) -> Self {
		// at most 63 bits times a million, which 128 always hold
		let places = money.currency().decimal_digits() as u32;
		Self(money.minor_units() as i128 * 10i128.pow(Self::PLACES - places))
	}
}

#[cfg(feature = "serde")]
impl serde::Serialize for Decimal {
	fn serialize<S: serde::Serializer>(
		&self,
		serializer: S,
	) -> core::result::Result<S::Ok, S::Error> {
		if !serializer.is_human_readable() {
			return serializer.collect_str(self);
		}
		if self.0 % Self::ONE == 0 {
			let whole = self.0 / Self::ONE;
			if let Ok(whole) = u64::try_from(whole) {
				return serializer.serialize_u64(whole);
			}
			if let Ok(whole) = i64::try_from(whole) {
				return serializer.serialize_i64(whole);
			}
		}
		// a float only where it reads back as this value
		match self.to_string().parse::<f64>() {
			Ok(float)
				if Self::from_float(float).is_ok_and(|read| read == *self) =>
			{
				serializer.serialize_f64(float)
			}
			_ => serializer.collect_str(self),
		}
	}
}

#[cfg(feature = "serde")]
impl<'de> serde::Deserialize<'de> for Decimal {
	fn deserialize<D: serde::Deserializer<'de>>(
		deserializer: D,
	) -> core::result::Result<Self, D::Error> {
		use serde::de::Error;

		struct DecimalVisitor;

		impl serde::de::Visitor<'_> for DecimalVisitor {
			type Value = Decimal;

			fn expecting(
				&self,
				formatter: &mut fmt::Formatter<'_>,
			) -> fmt::Result {
				formatter.write_str("a decimal, a number or a string of one")
			}

			fn visit_i64<E: Error>(
				self,
				whole: i64,
			) -> core::result::Result<Decimal, E> {
				self.visit_str(&whole.to_string())
			}

			fn visit_u64<E: Error>(
				self,
				whole: u64,
			) -> core::result::Result<Decimal, E> {
				self.visit_str(&whole.to_string())
			}

			fn visit_f64<E: Error>(
				self,
				float: f64,
			) -> core::result::Result<Decimal, E> {
				Decimal::from_float(float).map_err(E::custom)
			}

			fn visit_str<E: Error>(
				self,
				text: &str,
			) -> core::result::Result<Decimal, E> {
				Decimal::parse(text).map_err(E::custom)
			}
		}

		match deserializer.is_human_readable() {
			true => deserializer.deserialize_any(DecimalVisitor),
			false => deserializer.deserialize_str(DecimalVisitor),
		}
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	fn decimal(text: &str) -> Decimal { Decimal::parse(text).unwrap() }

	#[crate::test]
	fn parses_and_displays() {
		for text in ["0", "3", "-3", "0.5", "-0.000001", "10.99", "0.004525"] {
			decimal(text).to_string().xpect_eq(text);
		}
		decimal("10.990000000").to_string().xpect_eq("10.99");
		decimal("100").to_string().xpect_eq("100");
		decimal("-0").xpect_eq(Decimal::default());
		for end in [i128::MAX, i128::MIN] {
			let end = Decimal::from_millionths(end);
			decimal(&end.to_string()).xpect_eq(end);
		}
	}

	#[crate::test]
	fn refuses_rather_than_rounds() {
		for text in [
			"", "-", ".5", "5.", "+5", "1e3", "1,000", " 1", "1.2.3", "NaN",
			"--1", "٣",
		] {
			Decimal::parse(text)
				.unwrap_err()
				.to_string()
				.xpect_contains("is not a decimal");
		}
		Decimal::parse("0.1234567")
			.unwrap_err()
			.to_string()
			.xpect_contains("more than 6 decimal places");
		Decimal::parse(&"9".repeat(40))
			.unwrap_err()
			.to_string()
			.xpect_contains("out of range");
	}

	#[crate::test]
	fn converts_to_money_and_back() {
		let currency = |code: &str| Currency::parse(code).unwrap();
		let money = decimal("10.99").to_money(currency("AUD")).unwrap();
		money.minor_units().xpect_eq(1099);
		Decimal::from(money).xpect_eq(decimal("10.99"));
		decimal("10.995").to_money(currency("AUD")).xpect_err();
		decimal("10.995")
			.to_money(currency("KWD"))
			.unwrap()
			.minor_units()
			.xpect_eq(10995);
		decimal("500")
			.to_money(currency("JPY"))
			.unwrap()
			.minor_units()
			.xpect_eq(500);
		decimal("0.5").to_money(currency("JPY")).xpect_err();
	}

	/// The widest money of every number of digits is a decimal, and nothing
	/// wider is money.
	#[crate::test]
	fn holds_any_money() {
		for code in ["JPY", "AUD", "KWD", "CLF"] {
			let currency = Currency::parse(code).unwrap();
			for minor_units in [i64::MAX, i64::MIN] {
				let money = Money::from_minor_units(minor_units, currency);
				Decimal::from(money)
					.to_money(currency)
					.unwrap()
					.xpect_eq(money);
			}
			decimal("9223372036854775808")
				.to_money(currency)
				.unwrap_err()
				.to_string()
				.xpect_contains("out of range");
		}
	}

	#[cfg(feature = "serde")]
	mod serde_form {
		use crate::prelude::*;
		use serde::Deserialize;
		use serde::Serialize;

		fn decimal(text: &str) -> Decimal { Decimal::parse(text).unwrap() }

		fn read(json: &str) -> Result<Decimal> {
			json_ext::from_str::<Decimal>(json)
		}

		#[derive(Debug, PartialEq, Serialize, Deserialize)]
		struct Price {
			amount: Decimal,
		}

		#[derive(Debug, PartialEq, Serialize, Deserialize)]
		struct Line {
			name: SmolStr,
			#[serde(flatten)]
			price: Price,
		}

		#[derive(Debug, PartialEq, Serialize, Deserialize)]
		#[serde(untagged)]
		enum Charge {
			Priced(Price),
			Bare(Decimal),
		}

		/// Spellings binary floating point does not hold, each the number
		/// that was written.
		const WRITTEN: &[&str] = &[
			"0.1",
			"0.3",
			"1.005",
			"10.99",
			"-4.35",
			"0.004525",
			"0.000001",
			"1234567.891234",
			"999999999.999999",
			"9007199254740.99",
			"7",
			"-7",
			"9223372036854",
			"18446744073709551615",
		];

		#[crate::test]
		fn reads_a_number_as_written() {
			for text in WRITTEN {
				read(text).unwrap().xpect_eq(decimal(text));
				read(&alloc::format!("\"{text}\""))
					.unwrap()
					.xpect_eq(decimal(text));
				// a number, whose spelling is the writer's, ie `1e-6`
				let json = json_ext::to_string(&decimal(text)).unwrap();
				json.starts_with('"').xpect_false();
				read(&json).unwrap().xpect_eq(decimal(text));
			}
			read("10.9900").unwrap().xpect_eq(decimal("10.99"));
			read("1099e-2").unwrap().xpect_eq(decimal("10.99"));
		}

		/// Serde buffers both, where only the float is left.
		#[crate::test]
		fn reads_as_written_when_flattened_or_untagged() {
			for text in WRITTEN {
				let price = || Price {
					amount: decimal(text),
				};
				let object = alloc::format!("{{\"amount\":{text}}}");
				let line =
					alloc::format!("{{\"name\":\"tea\",\"amount\":{text}}}");
				json_ext::from_str::<Line>(&line).unwrap().xpect_eq(Line {
					name: "tea".into(),
					price: price(),
				});
				json_ext::from_str::<Charge>(&object)
					.unwrap()
					.xpect_eq(Charge::Priced(price()));
				json_ext::from_str::<Charge>(text)
					.unwrap()
					.xpect_eq(Charge::Bare(decimal(text)));
				// another reader hands over the same float
				serde_json::from_str::<Line>(&line)
					.unwrap()
					.price
					.xpect_eq(price());
			}
		}

		#[crate::test]
		fn refuses_a_number_a_float_does_not_hold() {
			// arithmetic left its error in the digits
			read("0.30000000000000004")
				.unwrap_err()
				.to_string()
				.xpect_contains("more digits than a float holds");
			read("9223372036854.775807").xpect_err();
			read("0.1234567")
				.unwrap_err()
				.to_string()
				.xpect_contains("more than 6 decimal places");
			read("true").xpect_err();
		}

		/// Past a float's digits the string form reads back exactly.
		#[crate::test]
		fn writes_a_long_value_as_a_string() {
			let long = Decimal::from_millionths(i64::MAX as i128);
			let json = json_ext::to_string(&long).unwrap();
			json.as_str().xpect_eq("\"9223372036854.775807\"");
			read(&json).unwrap().xpect_eq(long);
		}

		#[cfg(feature = "postcard")]
		#[crate::test]
		fn round_trips_a_binary_format() {
			let bytes = postcard::to_allocvec(&decimal("10.99")).unwrap();
			postcard::from_bytes::<Decimal>(&bytes)
				.unwrap()
				.xpect_eq(decimal("10.99"));
		}

		#[crate::test]
		async fn schema_is_a_number() {
			let mut value = Value::from_serde(decimal("10.99")).unwrap();
			value.clone().xpect_eq(Value::Float(10.99));
			ValueSchema::of::<Decimal>()
				.assert_valid("decimal", &mut value)
				.await
				.unwrap();
		}
	}
}
