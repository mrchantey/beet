use crate::prelude::*;
use crate::utils::string_serde;
use core::cmp::Ordering;
use core::fmt;

/// An exact amount in one currency, written `10.99 AUD`, counted in the
/// currency's minor units and never a float. Negative is owed the other way.
///
/// It has no order or default, since two currencies do not compare and zero is
/// zero of something.
///
/// ```
/// # use beet_core::prelude::*;
/// let aud = Currency::parse("AUD").unwrap();
/// let price = Money::parse_decimal("10.99", aud).unwrap();
/// let postage = Money::from_minor_units(500, aud);
/// price
/// 	.checked_add(postage)
/// 	.unwrap()
/// 	.to_string()
/// 	.xpect_eq("15.99 AUD");
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Reflect)]
#[reflect(Debug, PartialEq, Hash)]
#[reflect(@ValueSchema::String(StringSchema::default()))]
#[cfg_attr(feature = "serde", reflect(Serialize, Deserialize))]
pub struct Money {
	/// The count of the currency's smallest unit, ie cents.
	minor_units: i64,
	/// The currency counted.
	currency: Currency,
}

impl Money {
	/// `minor_units` of `currency`, ie 1099 cents for `10.99 AUD`.
	pub const fn from_minor_units(
		minor_units: i64,
		currency: Currency,
	) -> Self {
		Self {
			minor_units,
			currency,
		}
	}

	/// Parse the written form, ie `10.99 AUD`, the inverse of `Display`.
	///
	/// # Errors
	/// Errors on any other shape, and where
	/// [`parse_decimal`](Self::parse_decimal) or [`Currency::parse`] does.
	pub fn parse(text: &str) -> Result<Self> {
		let Some((decimal, currency)) = text.split_once(' ') else {
			bevybail!("`{text}` is not an amount of money, ie `10.99 AUD`");
		};
		Self::parse_decimal(decimal, Currency::parse(currency)?)
	}

	/// Parse a vendor's decimal, ie `10.9900`.
	///
	/// # Errors
	/// Errors where `decimal` is not one, is out of range, or has digits past
	/// the currency's own that are not zero, rather than rounding.
	pub fn parse_decimal(decimal: &str, currency: Currency) -> Result<Self> {
		let places = currency.decimal_digits() as u32;
		i64::try_from(Decimal::parse_scaled(decimal, places)?)
			.map(|minor_units| Self::from_minor_units(minor_units, currency))
			.map_err(|_| bevyhow!("`{decimal} {currency}` is out of range"))
	}

	/// The amount in the currency's smallest unit.
	pub const fn minor_units(&self) -> i64 { self.minor_units }

	/// The currency counted.
	pub const fn currency(&self) -> Currency { self.currency }

	/// The amount alone with the currency's digits, ie `10.99`.
	pub fn to_decimal(&self) -> SmolStr {
		Decimal::format_scaled(
			self.minor_units as i128,
			self.currency.decimal_digits() as u32,
		)
		.into()
	}

	/// The sum of both.
	///
	/// # Errors
	/// Errors on another currency or an overflow.
	pub fn checked_add(self, other: Self) -> Result<Self> {
		self.combine(other, "+", i64::checked_add)
	}

	/// This less `other`.
	///
	/// # Errors
	/// As [`checked_add`](Self::checked_add).
	pub fn checked_sub(self, other: Self) -> Result<Self> {
		self.combine(other, "-", i64::checked_sub)
	}

	/// How this compares to `other`.
	///
	/// # Errors
	/// Errors on another currency.
	pub fn try_cmp(&self, other: &Self) -> Result<Ordering> {
		self.assert_same_currency(other)?;
		self.minor_units.cmp(&other.minor_units).xok()
	}

	fn combine(
		self,
		other: Self,
		sign: &str,
		func: fn(i64, i64) -> Option<i64>,
	) -> Result<Self> {
		self.assert_same_currency(&other)?;
		func(self.minor_units, other.minor_units)
			.map(|minor_units| {
				Self::from_minor_units(minor_units, self.currency)
			})
			.ok_or_else(|| bevyhow!("`{self} {sign} {other}` is out of range"))
	}

	fn assert_same_currency(&self, other: &Self) -> Result {
		if self.currency != other.currency {
			bevybail!("`{self}` and `{other}` are in different currencies");
		}
		Ok(())
	}
}

impl fmt::Display for Money {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(formatter, "{} {}", self.to_decimal(), self.currency)
	}
}

string_serde!(Money);

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use core::cmp::Ordering;

	fn money(text: &str) -> Money { Money::parse(text).unwrap() }

	#[crate::test]
	fn writes_its_currencys_digits() {
		for text in [
			"10.99 AUD",
			"0.05 AUD",
			"-0.05 AUD",
			"-10.00 USD",
			"500 JPY",
			"1.250 KWD",
			"92233720368547758.07 AUD",
			"-92233720368547758.08 AUD",
		] {
			money(text).to_string().xpect_eq(text);
		}
		money("10.99 AUD").minor_units().xpect_eq(1099);
		money("-0.05 AUD").minor_units().xpect_eq(-5);
		money("10.99 AUD").to_decimal().as_str().xpect_eq("10.99");
	}

	#[crate::test]
	fn parses_a_decimal_without_rounding() {
		let aud = Currency::parse("AUD").unwrap();
		Money::parse_decimal("10.9900", aud)
			.unwrap()
			.xpect_eq(money("10.99 AUD"));
		Money::parse_decimal("10", aud)
			.unwrap()
			.xpect_eq(money("10.00 AUD"));
		for text in ["10.995", "ten", "", "$10", "99999999999999999999"] {
			Money::parse_decimal(text, aud).xpect_err();
		}
		for text in ["10.99", "10.99AUD", "10.99  AUD", "10.99 ABC", "5.5 JPY"]
		{
			Money::parse(text).xpect_err();
		}
	}

	#[crate::test]
	fn sums_only_its_own_currency() {
		let price = money("10.99 AUD");
		price
			.checked_add(money("0.01 AUD"))
			.unwrap()
			.xpect_eq(money("11.00 AUD"));
		price
			.checked_sub(money("11.00 AUD"))
			.unwrap()
			.xpect_eq(money("-0.01 AUD"));
		price
			.try_cmp(&money("11.00 AUD"))
			.unwrap()
			.xpect_eq(Ordering::Less);

		let other = money("10.99 USD");
		price
			.checked_add(other)
			.unwrap_err()
			.to_string()
			.xpect_contains("different currencies");
		price.checked_sub(other).xpect_err();
		price.try_cmp(&other).xpect_err();
		Money::from_minor_units(i64::MAX, price.currency())
			.checked_add(price)
			.unwrap_err()
			.to_string()
			.xpect_contains("out of range");
	}

	#[cfg(feature = "serde")]
	#[crate::test]
	async fn serde_is_the_written_form() {
		let mut value = Value::from_serde(money("10.99 AUD")).unwrap();
		value.clone().xpect_eq(Value::Str("10.99 AUD".into()));
		ValueSchema::of::<Money>()
			.assert_valid("money", &mut value)
			.await
			.unwrap();
		value
			.into_serde::<Money>()
			.unwrap()
			.xpect_eq(money("10.99 AUD"));
	}
}
