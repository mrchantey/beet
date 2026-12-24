//! [`Balance`], what a stock should close at and how far that is from what
//! was reported.
use crate::prelude::*;

/// One stock over one period: what it opened with, what came in and went
/// out, and what it was reported to close at, each `None` where nobody knows.
///
/// A number unknown is never read as zero, and a difference is never put
/// down to a flow, so what the numbers leave unexplained stays seen.
///
/// ```
/// # use beet_vector::prelude::*;
/// # use beet_core::prelude::*;
/// let balance = Balance {
/// 	opening: Some(40.),
/// 	inflows: vec![Some(12.)],
/// 	outflows: vec![Some(8.), Some(2.)],
/// 	reported: Some(45.),
/// };
/// balance.close().xpect_eq(Some(42.));
/// balance.difference().xpect_eq(Some(3.));
/// ```
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Balance {
	/// What it held as the period began.
	pub opening: Option<f64>,
	/// Each flow into it.
	pub inflows: Vec<Option<f64>>,
	/// Each flow out of it.
	pub outflows: Vec<Option<f64>>,
	/// What it was reported to hold as the period ended.
	pub reported: Option<f64>,
}

impl Balance {
	/// What the known flows in come to.
	pub fn inflow(&self) -> f64 { Self::sum(self.inflows.iter().flatten()) }

	/// What the known flows out come to.
	pub fn outflow(&self) -> f64 { Self::sum(self.outflows.iter().flatten()) }

	/// How many flows have no number.
	pub fn unknown(&self) -> usize {
		self.inflows
			.iter()
			.chain(&self.outflows)
			.filter(|flow| flow.is_none())
			.count()
	}

	/// What it should close at, `None` while the opening or any flow is
	/// unknown.
	pub fn close(&self) -> Option<f64> {
		(self.unknown() == 0).then(|| self.known())?
	}

	/// What its opening and the flows that are known come to, which is no
	/// close where another is unknown.
	pub fn known(&self) -> Option<f64> {
		let (inflow, outflow) = (self.inflow(), -self.outflow());
		Self::sum([&self.opening?, &inflow, &outflow]).xsome()
	}

	/// How far what was reported is over what is [`known`](Self::known),
	/// zero where they agree. Where every flow is known it is unexplained,
	/// else it is that or the flow nobody knows.
	pub fn difference(&self) -> Option<f64> {
		Self::sum([&self.reported?, &-self.known()?]).xsome()
	}

	/// The sum of `terms` to the most decimals any of them is written with,
	/// so tenths add up to tenths and no difference is arithmetic's own.
	fn sum<'a>(terms: impl IntoIterator<Item = &'a f64>) -> f64 {
		let (mut sum, mut decimals) = (0., 0);
		for term in terms {
			sum += term;
			let text = term.to_string();
			decimals = decimals
				.max(text.split_once('.').map_or(0, |(_, held)| held.len()));
		}
		// adding zero leaves no negative one
		format!("{sum:.decimals$}").parse::<f64>().unwrap_or(sum) + 0.
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// 40 held, 12 in, 8 and 2 out.
	fn balance() -> Balance {
		Balance {
			opening: Some(40.),
			inflows: vec![Some(12.)],
			outflows: vec![Some(8.), Some(2.)],
			reported: None,
		}
	}

	#[beet_core::test]
	fn closes_at_what_is_left() {
		balance().close().xpect_eq(Some(42.));
		balance().difference().xpect_none();
		Balance {
			reported: Some(42.),
			..balance()
		}
		.difference()
		.xpect_eq(Some(0.));
	}

	/// Nothing unknown is read as nothing.
	#[beet_core::test]
	fn an_unknown_closes_nothing() {
		let unknown = Balance {
			outflows: vec![Some(8.), None],
			reported: Some(42.),
			..balance()
		};
		unknown.close().xpect_none();
		unknown.unknown().xpect_eq(1);
		unknown.difference().xpect_eq(Some(-2.));
		let unopened = Balance {
			opening: None,
			reported: Some(42.),
			..balance()
		};
		unopened.close().xpect_none();
		unopened.difference().xpect_none();
	}

	/// Tenths that no float holds leave no difference behind.
	#[beet_core::test]
	fn invents_no_difference() {
		Balance {
			opening: Some(0.1),
			inflows: vec![Some(0.2)],
			outflows: vec![],
			reported: Some(0.3),
		}
		.difference()
		.xpect_eq(Some(0.));
	}
}
