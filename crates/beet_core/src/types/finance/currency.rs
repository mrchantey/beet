use crate::prelude::*;
use crate::utils::string_serde;
use core::fmt;

/// An [ISO 4217](https://www.iso.org/iso-4217-currency-codes.html) currency,
/// uppercase, ie `AUD`.
///
/// The codes that count no minor units, the metals, the testing code and
/// their kind, are not currencies here. Those withdrawn since 2020 are, since
/// an old invoice still names them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Reflect)]
#[reflect(Debug, PartialEq, Hash)]
#[reflect(@ValueSchema::String(StringSchema::default()))]
#[cfg_attr(feature = "serde", reflect(Serialize, Deserialize))]
pub struct Currency([u8; 3]);

impl Currency {
	/// Every code by its digits after the point. Withdrawn since 2020: `ANG`,
	/// `BGN`, `CUC`, `HRK`, `SLL` and `ZWL`.
	#[rustfmt::skip]
	const TABLE: &'static [(u8, &'static [[u8; 3]])] = &[
		(0, &[
			*b"BIF", *b"CLP", *b"DJF", *b"GNF", *b"ISK", *b"JPY", *b"KMF", *b"KRW",
			*b"PYG", *b"RWF", *b"UGX", *b"UYI", *b"VND", *b"VUV", *b"XAF", *b"XOF",
			*b"XPF",
		]),
		(2, &[
			*b"AED", *b"AFN", *b"ALL", *b"AMD", *b"ANG", *b"AOA", *b"ARS", *b"AUD",
			*b"AWG", *b"AZN", *b"BAM", *b"BBD", *b"BDT", *b"BGN", *b"BMD", *b"BND",
			*b"BOB", *b"BOV", *b"BRL", *b"BSD", *b"BTN", *b"BWP", *b"BYN", *b"BZD",
			*b"CAD", *b"CDF", *b"CHE", *b"CHF", *b"CHW", *b"CNY", *b"COP", *b"COU",
			*b"CRC", *b"CUC", *b"CUP", *b"CVE", *b"CZK", *b"DKK", *b"DOP", *b"DZD",
			*b"EGP", *b"ERN", *b"ETB", *b"EUR", *b"FJD", *b"FKP", *b"GBP", *b"GEL",
			*b"GHS", *b"GIP", *b"GMD", *b"GTQ", *b"GYD", *b"HKD", *b"HNL", *b"HRK",
			*b"HTG", *b"HUF", *b"IDR", *b"ILS", *b"INR", *b"IRR", *b"JMD", *b"KES",
			*b"KGS", *b"KHR", *b"KPW", *b"KYD", *b"KZT", *b"LAK", *b"LBP", *b"LKR",
			*b"LRD", *b"LSL", *b"MAD", *b"MDL", *b"MGA", *b"MKD", *b"MMK", *b"MNT",
			*b"MOP", *b"MRU", *b"MUR", *b"MVR", *b"MWK", *b"MXN", *b"MXV", *b"MYR",
			*b"MZN", *b"NAD", *b"NGN", *b"NIO", *b"NOK", *b"NPR", *b"NZD", *b"PAB",
			*b"PEN", *b"PGK", *b"PHP", *b"PKR", *b"PLN", *b"QAR", *b"RON", *b"RSD",
			*b"RUB", *b"SAR", *b"SBD", *b"SCR", *b"SDG", *b"SEK", *b"SGD", *b"SHP",
			*b"SLE", *b"SLL", *b"SOS", *b"SRD", *b"SSP", *b"STN", *b"SVC", *b"SYP",
			*b"SZL", *b"THB", *b"TJS", *b"TMT", *b"TOP", *b"TRY", *b"TTD", *b"TWD",
			*b"TZS", *b"UAH", *b"USD", *b"USN", *b"UYU", *b"UZS", *b"VED", *b"VES",
			*b"WST", *b"XAD", *b"XCD", *b"XCG", *b"YER", *b"ZAR", *b"ZMW", *b"ZWG",
			*b"ZWL",
		]),
		(3, &[
			*b"BHD", *b"IQD", *b"JOD", *b"KWD", *b"LYD", *b"OMR", *b"TND",
		]),
		(4, &[
			*b"CLF", *b"UYW",
		]),
	];

	/// Parse a code in either case, ie Stripe's `aud`.
	///
	/// # Errors
	/// Errors on a code outside the table.
	pub fn parse(code: &str) -> Result<Self> {
		<[u8; 3]>::try_from(code.as_bytes())
			.ok()
			.map(|bytes| Self(bytes.map(|byte| byte.to_ascii_uppercase())))
			.filter(|currency| currency.table_digits().is_some())
			.ok_or_else(|| {
				bevyhow!("`{code}` is not an ISO 4217 currency, ie `AUD`")
			})
	}

	/// The code, ie `AUD`.
	pub fn as_str(&self) -> &str {
		// ascii, as every code of the table
		core::str::from_utf8(&self.0).unwrap_or_default()
	}

	/// Digits after the point: 2 for `AUD`, 0 for `JPY`.
	pub fn decimal_digits(&self) -> u8 { self.table_digits().unwrap_or(2) }

	/// The digits the table gives this code, `None` outside it.
	fn table_digits(&self) -> Option<u8> {
		Self::TABLE
			.iter()
			.find(|(_, codes)| codes.contains(&self.0))
			.map(|(digits, _)| *digits)
	}
}

impl fmt::Display for Currency {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		formatter.pad(self.as_str())
	}
}

string_serde!(Currency);

#[cfg(test)]
mod test {
	use crate::prelude::*;

	fn currency(code: &str) -> Currency { Currency::parse(code).unwrap() }

	#[crate::test]
	fn parses_either_case() {
		currency("aud").xpect_eq(currency("AUD"));
		currency("aud").as_str().xpect_eq("AUD");
		currency("Usd").to_string().xpect_eq("USD");
		for code in ["", "AU", "AUDD", "ABC", "XXX", "XAU", "$$$", "€"] {
			Currency::parse(code)
				.unwrap_err()
				.to_string()
				.xpect_contains("not an ISO 4217 currency");
		}
	}

	#[crate::test]
	fn knows_each_currencys_digits() {
		for (code, digits) in [
			("AUD", 2),
			("JPY", 0),
			("KWD", 3),
			("CLF", 4),
			("ISK", 0),
			("HUF", 2),
			("XCG", 2),
			("BGN", 2),
		] {
			currency(code).decimal_digits().xpect_eq(digits);
		}
	}

	/// Each code is listed once, so its digits are one fact.
	#[crate::test]
	fn table_is_uppercase_and_unique() {
		let codes = Currency::TABLE
			.iter()
			.flat_map(|(_, codes)| codes.iter())
			.collect::<Vec<_>>();
		codes
			.iter()
			.all(|code| code.iter().all(u8::is_ascii_uppercase))
			.xpect_true();
		codes
			.iter()
			.collect::<HashSet<_>>()
			.len()
			.xpect_eq(codes.len());
		codes.len().xpect_eq(171);
	}

	#[cfg(feature = "serde")]
	#[crate::test]
	async fn serde_is_the_code() {
		let mut value = Value::from_serde(currency("AUD")).unwrap();
		value.clone().xpect_eq(Value::Str("AUD".into()));
		ValueSchema::of::<Currency>()
			.assert_valid("currency", &mut value)
			.await
			.unwrap();
		value
			.into_serde::<Currency>()
			.unwrap()
			.xpect_eq(currency("AUD"));
		json_ext::from_str::<Currency>("\"zzz\"").xpect_err();
	}
}
