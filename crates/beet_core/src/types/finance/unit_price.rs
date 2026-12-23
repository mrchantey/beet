use crate::prelude::*;
use core::fmt;

/// A price held to more places than its currency has, ie `0.004525 AUD`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Reflect)]
#[reflect(Debug, PartialEq, Hash)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "serde", reflect(Serialize, Deserialize))]
pub struct UnitPrice {
	/// The price of one.
	pub amount: Decimal,
	/// The currency it is in.
	pub currency: Currency,
}

impl UnitPrice {
	/// The price of `quantity`, the one place a price is rounded: half away
	/// from zero, to the currency.
	///
	/// ```
	/// # use beet_core::prelude::*;
	/// let price = UnitPrice {
	/// 	amount: Decimal::parse("0.004525").unwrap(),
	/// 	currency: Currency::parse("AUD").unwrap(),
	/// };
	/// price
	/// 	.times(Decimal::parse("1000").unwrap())
	/// 	.unwrap()
	/// 	.to_string()
	/// 	.xpect_eq("4.53 AUD");
	/// ```
	///
	/// # Errors
	/// Errors where the price is out of range.
	pub fn times(&self, quantity: Decimal) -> Result<Money> {
		let places = self.currency.decimal_digits() as u32;
		let unit = 10i128.pow(2 * Decimal::PLACES - places);
		// millionths of millionths
		self.amount
			.millionths()
			.checked_mul(quantity.millionths())
			.and_then(|product| {
				product.checked_add(unit / 2 * product.signum())
			})
			.and_then(|product| i64::try_from(product / unit).ok())
			.map(|minor_units| {
				Money::from_minor_units(minor_units, self.currency)
			})
			.ok_or_else(|| {
				bevyhow!("`{self}` times {quantity} is out of range")
			})
	}
}

impl fmt::Display for UnitPrice {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(formatter, "{} {}", self.amount, self.currency)
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	fn times(amount: &str, currency: &str, quantity: &str) -> String {
		UnitPrice {
			amount: Decimal::parse(amount).unwrap(),
			currency: Currency::parse(currency).unwrap(),
		}
		.times(Decimal::parse(quantity).unwrap())
		.unwrap()
		.to_string()
	}

	#[crate::test]
	fn rounds_half_away_from_zero() {
		times("0.005", "AUD", "1").xpect_eq("0.01 AUD");
		times("-0.005", "AUD", "1").xpect_eq("-0.01 AUD");
		times("0.004999", "AUD", "1").xpect_eq("0.00 AUD");
		times("0.005", "AUD", "-1").xpect_eq("-0.01 AUD");
		times("0.015", "AUD", "1").xpect_eq("0.02 AUD");
		times("0.5", "JPY", "1").xpect_eq("1 JPY");
		times("0.0005", "KWD", "1").xpect_eq("0.001 KWD");
		times("10.99", "AUD", "2.5").xpect_eq("27.48 AUD");
		times("0", "AUD", "5").xpect_eq("0.00 AUD");
	}

	#[crate::test]
	fn refuses_an_overflow() {
		// past an `i64` of cents, then past an `i128` of the product
		for huge in [i64::MAX as i128, i128::MAX] {
			let huge = Decimal::from_millionths(huge);
			UnitPrice {
				amount: huge,
				currency: Currency::parse("AUD").unwrap(),
			}
			.times(huge)
			.unwrap_err()
			.to_string()
			.xpect_contains("out of range");
		}
	}

	#[cfg(feature = "serde")]
	#[crate::test]
	fn serde_is_its_fields() {
		let price = UnitPrice {
			amount: Decimal::parse("0.004525").unwrap(),
			currency: Currency::parse("AUD").unwrap(),
		};
		let json = json_ext::to_string(&price).unwrap();
		json.as_str()
			.xpect_eq(r#"{"amount":0.004525,"currency":"AUD"}"#);
		json_ext::from_str::<UnitPrice>(&json)
			.unwrap()
			.xpect_eq(price);
	}
}
