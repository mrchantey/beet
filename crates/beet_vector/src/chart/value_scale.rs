//! [`ValueScale`], the numbers beside a chart, and how one is written.
use crate::prelude::*;

/// The scale a chart's figures are measured on, from round numbers and shared
/// by every panel.
///
/// Totals are measured from zero, and levels too unless the least of them is
/// past half the most. A few figures far past all the rest, each twenty times
/// the next or more, are left off the scale so the rest stay apart, and are
/// placed at its edge ([`Self::place`]):
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_vector::prelude::*;
/// let scale = ValueScale::new(&[3., 5., 8., 9000.], false, None, None);
/// scale.ticks().xpect_eq([0., 2., 4., 6., 8.]);
/// scale.place(4.).xpect_eq(ScalePlace::On(0.5));
/// scale.place(9000.).xpect_eq(ScalePlace::Above);
/// ```
#[derive(Debug, Clone, PartialEq)]
pub struct ValueScale {
	ticks: Vec<f64>,
}

/// Where a figure sits on a [`ValueScale`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ScalePlace {
	/// On it, this far from its least to its most.
	On(f32),
	/// Past its most.
	Above,
	/// Past its least.
	Below,
}

impl ScalePlace {
	/// How far along the scale it is drawn, one past it at the edge.
	pub fn fraction(self) -> f32 {
		match self {
			Self::On(fraction) => fraction,
			Self::Above => 1.,
			Self::Below => 0.,
		}
	}

	/// The arrow marking a figure past the scale, drawn upright or lying on
	/// its side, `None` for one on it.
	pub fn arrow(self, upright: bool) -> Option<&'static str> {
		match (self, upright) {
			(Self::On(_), _) => None,
			(Self::Above, true) => Some("↑"),
			(Self::Below, true) => Some("↓"),
			(Self::Above, false) => Some("→"),
			(Self::Below, false) => Some("←"),
		}
	}
}

impl ValueScale {
	/// How many steps a scale is divided in, about.
	const STEPS: f64 = 5.;
	/// How many times the next figure one left off the scale is, at least.
	const APART: f64 = 20.;

	/// The scale for `values`, `is_total` where any are totals, its ends
	/// `min` and `max` where given.
	pub fn new(
		values: &[f64],
		is_total: bool,
		min: Option<f64>,
		max: Option<f64>,
	) -> Self {
		let values = Self::together(values);
		let least = values.iter().copied().fold(f64::INFINITY, f64::min);
		let most = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
		let (least, most) = match values.is_empty() {
			true => (0., 0.),
			false => (least, most),
		};
		// levels bunched far from zero are measured from near themselves
		let from_zero = is_total
			|| least == most
			|| !(least > most / 2. || most < least / 2.);
		let (least, most) = match from_zero {
			true => (least.min(0.), most.max(0.)),
			false => (least, most),
		};
		let start = min.unwrap_or(least);
		let end = max.unwrap_or(most);
		let end = match end > start {
			true => end,
			false => start + 1.,
		};
		let (mantissa, exponent) = Self::step((end - start) / Self::STEPS);
		let step = mantissa * math_ext::powi(10., exponent);
		// an end the author gave is kept, one chosen is rounded outward
		let first = match min {
			Some(_) => -math_ext::floor(-start / step),
			None => math_ext::floor(start / step),
		} as i64;
		let last = match max {
			Some(_) => math_ext::floor(end / step),
			None => -math_ext::floor(-end / step),
		} as i64;
		// each tick is one division or product, so never `0.30000000000000004`
		let mut ticks = (first..=last)
			.map(|index| match exponent < 0 {
				true => {
					index as f64 * mantissa / math_ext::powi(10., -exponent)
				}
				false => index as f64 * step,
			})
			.collect::<Vec<_>>();
		if min.is_some() && ticks.first().is_none_or(|tick| *tick > start) {
			ticks.insert(0, start);
		}
		if max.is_some() && ticks.last().is_none_or(|tick| *tick < end) {
			ticks.push(end);
		}
		Self { ticks }
	}

	/// The round numbers written beside it, least first, its ends the first
	/// and the last.
	pub fn ticks(&self) -> &[f64] { &self.ticks }

	/// Where `value` sits.
	pub fn place(&self, value: f64) -> ScalePlace {
		let (start, end) = (self.ticks[0], self.ticks[self.ticks.len() - 1]);
		match value {
			value if value > end => ScalePlace::Above,
			value if value < start => ScalePlace::Below,
			value => ScalePlace::On(((value - start) / (end - start)) as f32),
		}
	}

	/// Where the bars of a chart stand: at zero, or the end nearest it.
	pub fn base(&self) -> f32 { self.place(0.).fraction() }

	/// `values` without the few far past the rest: at most a tenth of them,
	/// one at least.
	fn together(values: &[f64]) -> Vec<f64> {
		let mut values = values
			.iter()
			.copied()
			.filter(|value| value.is_finite())
			.collect::<Vec<_>>();
		values.sort_by(|first, second| second.abs().total_cmp(&first.abs()));
		let most_apart = (values.len() / 10).max(1);
		let apart = (1..=most_apart)
			.rev()
			.filter(|count| values.len() >= count + 2)
			.find(|count| {
				let next = values[*count].abs();
				next > 0. && values[count - 1].abs() >= next * Self::APART
			})
			.unwrap_or_default();
		values.split_off(apart)
	}

	/// The round step at or past `rough`: 1, 2, 2.5 or 5 and the power of
	/// ten it is times.
	fn step(rough: f64) -> (f64, i32) {
		let mut exponent = 0;
		while math_ext::powi(10., exponent + 1) <= rough && exponent < 300 {
			exponent += 1;
		}
		while math_ext::powi(10., exponent) > rough && exponent > -300 {
			exponent -= 1;
		}
		let rough = rough / math_ext::powi(10., exponent);
		[1., 2., 2.5, 5.]
			.into_iter()
			// a hair of rounding is no reason to take the next step up
			.find(|step| *step >= rough - 1e-9)
			.map(|step| (step, exponent))
			.unwrap_or((1., exponent + 1))
	}
}

/// What a chart's figures count, and how one is written with it.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ChartUnit<'a>(pub &'a str);

impl ChartUnit<'_> {
	/// `value` in full with its unit, ie `1,200 kilograms`, `$40` or `12%`.
	///
	/// ```
	/// # use beet_core::prelude::*;
	/// # use beet_vector::prelude::*;
	/// ChartUnit("kilograms").write(1200.5).xpect_eq("1,200.5 kilograms");
	/// ChartUnit("$").write(-40.).xpect_eq("-$40");
	/// ChartUnit("%").write(12.).xpect_eq("12%");
	/// ```
	pub fn write(&self, value: f64) -> String {
		self.attach(Self::number(value), true)
	}

	/// `value` as an axis or a mark names it, millions and past in short and
	/// a unit in words left to the chart's heading, ie `1.2M` or `$40`.
	pub fn write_short(&self, value: f64) -> String {
		let short = [(1e12, "T"), (1e9, "B"), (1e6, "M")]
			.into_iter()
			.find(|(size, _)| value.abs() >= *size)
			.map(|(size, name)| {
				let rounded = math_ext::round(value / size * 100.) / 100.;
				format!("{}{name}", Self::number(rounded))
			})
			.unwrap_or_else(|| Self::number(value));
		self.attach(short, false)
	}

	/// Whether it is a sign written against each number rather than words.
	pub fn is_sign(&self) -> bool {
		self.is_prefix() || matches!(self.0, "%" | "°" | "°C" | "°F" | "‰")
	}

	fn is_prefix(&self) -> bool {
		matches!(self.0, "$" | "€" | "£" | "¥" | "₹" | "₩" | "A$" | "US$")
	}

	fn attach(&self, number: String, in_full: bool) -> String {
		match number.strip_prefix('-') {
			Some(number) if self.is_prefix() => format!("-{}{number}", self.0),
			_ if self.is_prefix() => format!("{}{number}", self.0),
			_ if self.is_sign() => format!("{number}{}", self.0),
			_ if in_full && !self.0.is_empty() => {
				format!("{number} {}", self.0)
			}
			_ => number,
		}
	}

	/// `value` with a comma every three digits.
	fn number(value: f64) -> String {
		// what a sum leaves past the tenth decimal is no part of a figure
		let rounded = match value.abs() < 1e5 {
			true => math_ext::round(value * 1e10) / 1e10,
			false => value,
		};
		let text = format!("{}", rounded.abs());
		let (whole, part) = match text.split_once('.') {
			Some((whole, part)) => (whole, Some(part)),
			None => (text.as_str(), None),
		};
		let mut out = String::new();
		if rounded < 0. {
			out.push('-');
		}
		for (index, digit) in whole.chars().enumerate() {
			if index > 0 && (whole.len() - index).is_multiple_of(3) {
				out.push(',');
			}
			out.push(digit);
		}
		if let Some(part) = part {
			out.push('.');
			out.push_str(part);
		}
		out
	}
}

#[cfg(test)]
mod test {
	use super::*;

	fn ticks(values: &[f64], is_total: bool) -> Vec<f64> {
		ValueScale::new(values, is_total, None, None)
			.ticks()
			.to_vec()
	}

	/// Totals start from zero whatever they are, levels only where the least
	/// is not past half the most, and nothing or one figure still has a
	/// scale.
	#[beet_core::test]
	fn starts_where_the_figures_mean_it_to() {
		ticks(&[95., 100.], true)[0].xpect_eq(0.);
		ticks(&[95., 100.], false)[0].xpect_eq(95.);
		ticks(&[-0.2, 0.1], false).xpect_eq(vec![-0.2, -0.1, 0., 0.1]);
		ticks(&[], false).xpect_eq(vec![0., 0.2, 0.4, 0.6, 0.8, 1.]);
		ticks(&[7.], false)[0].xpect_eq(0.);
		ticks(&[0., 0.], true).len().xpect_eq(6);
	}

	/// An author's ends hold though they are not round, and what is past
	/// them is off the scale.
	#[beet_core::test]
	fn keeps_the_ends_it_is_given() {
		let scale = ValueScale::new(&[5., 90.], false, Some(3.), Some(41.));
		scale.ticks().xpect_eq([3., 10., 20., 30., 40., 41.]);
		scale.place(90.).xpect_eq(ScalePlace::Above);
		scale.place(2.).xpect_eq(ScalePlace::Below);
	}

	#[beet_core::test]
	fn writes_numbers() {
		ChartUnit("").write(1234567.25).xpect_eq("1,234,567.25");
		ChartUnit("").write(0.1 + 0.2).xpect_eq("0.3");
		ChartUnit("$").write_short(1_250_000.).xpect_eq("$1.25M");
		ChartUnit("jars").write_short(-1200.).xpect_eq("-1,200");
	}
}
