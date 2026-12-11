//! [`RangeInput`]: an `<input type="range">`'s bounds, read as a browser
//! reads them, shared by every surface that paints or drives one.
use crate::prelude::*;
use beet_core::prelude::*;

/// The bounds of an `<input type="range">`, its `min`, `max` and `step`
/// attributes with the browser's defaults (`0`, `100`, `1`), and the value
/// arithmetic every surface needs: where the thumb sits, the value a
/// position or a step lands on, and the write that keeps the value's kind.
///
/// A `step` of `any`, or one that is not positive, snaps nothing.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RangeInput {
	/// The lowest value, the track's start.
	pub min: f64,
	/// The highest value, the track's end, never below `min`.
	pub max: f64,
	/// The granularity values snap to from `min`, `None` for `any`.
	pub step: Option<f64>,
}

impl Default for RangeInput {
	fn default() -> Self {
		Self {
			min: 0.,
			max: 100.,
			step: Some(1.),
		}
	}
}

impl RangeInput {
	/// The bounds `view` declares, or `None` when it is no range input.
	pub fn of(view: &ElementView) -> Option<Self> {
		(view.tag() == "input" && view.attribute_string("type") == "range")
			.then(|| {
				let number =
					|key: &str| view.attribute_string(key).parse::<f64>().ok();
				let defaults = Self::default();
				let min = number("min").unwrap_or(defaults.min);
				Self {
					min,
					max: number("max").unwrap_or(defaults.max).max(min),
					step: match view.attribute_string("step").as_str() {
						"" => defaults.step,
						_ => number("step").filter(|step| *step > 0.),
					},
				}
			})
	}

	/// Where `value` sits along the track, `0` at `min` to `1` at `max`,
	/// clamped. A value that is no number sits where a browser puts it, at
	/// the midpoint.
	pub fn fraction(&self, value: Option<&Value>) -> f64 {
		let span = self.max - self.min;
		match self.number(value) {
			Some(_) if span <= 0. => 0.,
			Some(number) => ((number - self.min) / span).clamp(0., 1.),
			None => 0.5,
		}
	}

	/// The value at `fraction` along the track, snapped and clamped.
	pub fn at_fraction(&self, fraction: f64) -> f64 {
		self.snap(self.min + (self.max - self.min) * fraction.clamp(0., 1.))
	}

	/// `value` moved by `steps` steps, snapped and clamped; a step of `any`
	/// moves by a hundredth of the track, as a browser's arrow key does.
	pub fn stepped(&self, value: Option<&Value>, steps: i32) -> f64 {
		let current =
			self.number(value).unwrap_or_else(|| self.at_fraction(0.5));
		let step = self.step.unwrap_or((self.max - self.min) / 100.);
		self.snap(current + step * steps as f64)
	}

	/// `number` on the nearest step from `min`, clamped to the track and
	/// rounded to the step's own decimals, so `0.1` steps land on `0.3`
	/// rather than `0.30000000000000004`.
	pub fn snap(&self, number: f64) -> f64 {
		let snapped = match self.step {
			Some(step) => {
				let steps = ((number - self.min) / step).xmap(math_ext::round);
				let decimals = Self::decimals(step);
				let scale = math_ext::powi(10., decimals as i32);
				((self.min + steps * step) * scale).xmap(math_ext::round)
					/ scale
			}
			None => number,
		};
		snapped.clamp(self.min, self.max)
	}

	/// Write `number` into `value`, keeping its kind: an integer stays an
	/// integer, a float a float and a string a string, as a browser's range
	/// reports text. A value with no kind yet (a null) is an integer when
	/// the bounds and step all are, else a float. Flags a change only when
	/// the value differs.
	pub fn write(&self, mut value: Mut<Value>, number: f64) {
		let next = match &*value {
			Value::Int(_) => Value::Int(number.xmap(math_ext::round) as i64),
			Value::Uint(_) => {
				Value::Uint(number.xmap(math_ext::round).max(0.) as u64)
			}
			Value::Float(_) => Value::Float(number),
			Value::Str(_) => Value::str(number.to_string()),
			_ if self.is_integral() => {
				Value::Int(number.xmap(math_ext::round) as i64)
			}
			_ => Value::Float(number),
		};
		value.set_if_neq(next);
	}

	/// Whether every bound is a whole number, so the values it lands on are.
	fn is_integral(&self) -> bool {
		[self.min, self.max, self.step.unwrap_or(0.5)]
			.iter()
			.all(|number| math_ext::fract(*number) == 0.)
	}

	/// The number `value` holds, reading a string as a browser reads its
	/// range's text.
	fn number(&self, value: Option<&Value>) -> Option<f64> {
		match value? {
			Value::Str(text) => text.parse().ok(),
			value => value.as_f64().ok(),
		}
	}

	/// The decimal places `step` is written with.
	fn decimals(step: f64) -> usize {
		step.to_string()
			.split_once('.')
			.map(|(_, decimals)| decimals.len())
			.unwrap_or(0)
	}
}

#[cfg(test)]
mod test {
	use super::*;

	fn range(min: f64, max: f64, step: Option<f64>) -> RangeInput {
		RangeInput { min, max, step }
	}

	#[beet_core::test]
	fn snaps_to_the_step_decimals() {
		let range = range(0., 1., Some(0.1));
		range.at_fraction(0.3).xpect_eq(0.3);
		range.stepped(Some(&Value::Float(0.2)), 1).xpect_eq(0.3);
		// clamped at both ends
		range.stepped(Some(&Value::Float(1.)), 1).xpect_eq(1.);
		range.at_fraction(-1.).xpect_eq(0.);
	}

	#[beet_core::test]
	fn steps_from_min() {
		range(1., 10., Some(2.)).at_fraction(0.5).xpect_eq(5.);
	}

	#[beet_core::test]
	fn fraction_reads_strings_and_numbers() {
		let range = RangeInput::default();
		range.fraction(Some(&Value::Int(25))).xpect_eq(0.25);
		range.fraction(Some(&Value::str("75"))).xpect_eq(0.75);
		range.fraction(None).xpect_eq(0.5);
	}
}
