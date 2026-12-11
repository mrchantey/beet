//! Motion: transforms, transitions and animation timing.
use crate::prelude::*;
use crate::style::*;
use beet_core::prelude::*;

canonical_property!(
	TransformProp,
	Transform,
	TokenInheritance::NotInherited,
	"transform"
);

css_property!(
	TransitionDurationProp,
	Duration,
	TokenInheritance::NotInherited,
	"transition-duration"
);

// Easing for style transitions; pairs with `TransitionDurationProp` to drive
// the charcell `VisualTransition` (see `style::animate`).
css_property!(
	TransitionEaseProp,
	EaseFunction,
	TokenInheritance::NotInherited,
	"transition-timing-function"
);

css_property!(
	AnimationDurationProp,
	Duration,
	TokenInheritance::NotInherited,
	"animation-duration"
);

/// A CSS `transform`. Only the rotation beet needs today is modelled; the
/// terminal has no transform, so the charcell cascade ignores the property.
#[derive(Debug, Default, Clone, Copy, PartialEq, Reflect)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
pub enum Transform {
	/// No transform applied.
	#[default]
	None,
	/// Clockwise rotation in degrees about the box center.
	Rotate(f32),
}

impl AsCssValue for Transform {
	fn as_css_value(&self) -> Result<CssValue> {
		match self {
			Self::None => "none".to_string(),
			Self::Rotate(degrees) => format!("rotate({degrees}deg)"),
		}
		.xmap(CssValue::expression)
		.xok()
	}
}

css_property!(MotionProps, Motion, "duration", "timing-function");

/// A motion token combining an easing function with a duration token.
#[derive(Debug, Clone, PartialEq, Reflect)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Motion {
	/// [`FieldRef`] pointing to the [`Duration`] token.
	pub duration: Token,
	pub ease: EaseFunction,
}

impl AsCssValues for Motion {
	fn suffixes() -> Vec<CssKey> {
		vec![
			CssKey::static_property("duration"),
			CssKey::static_property("ease"),
		]
	}

	fn as_css_values(&self) -> Result<Vec<CssValue>> {
		vec![
			CssVariable::from_token_key(&self.duration.key())
				.xinto::<CssValue>(),
			self.ease.as_css_value()?,
		]
		.xok()
	}
}

impl AsCssValue for Duration {
	fn as_css_value(&self) -> Result<CssValue> {
		format!("{}ms", self.as_millis())
			.xmap(CssValue::expression)
			.xok()
	}
}

/// An ease css can say, held to [`EaseFit::DEFAULT_TOLERANCE`] of the ease
/// itself: one bezier as `cubic-bezier()`, steps as `steps()`, and anything
/// else as the fewest straight lines, `linear()`.
impl AsCssValue for EaseFunction {
	fn as_css_value(&self) -> Result<CssValue> {
		if let EaseFunction::Steps(count, jump) = self {
			return css_steps(*count, *jump)?.xmap(CssValue::expression).xok();
		}
		match EasePiece::of_ease(*self, &EaseFit::free()) {
			Some(piece) if piece.is_linear() => "linear".to_string(),
			Some(piece) => {
				let [first, second] = piece.controls;
				format!(
					"cubic-bezier({}, {}, {}, {})",
					css_number(first.x, 4),
					css_number(first.y, 4),
					css_number(second.x, 4),
					css_number(second.y, 4),
				)
			}
			None => EaseSpline::of_ease(*self, &EaseFit::straight())?
				.knots()
				.map(|knot| {
					let value = css_number(knot.value, 4);
					// the first and last stop are at the ends unsaid
					match knot.time > 0. && knot.time < 1. {
						true => {
							format!(
								"{value} {}%",
								css_number(knot.time * 100., 3)
							)
						}
						false => value,
					}
				})
				.collect::<Vec<_>>()
				.join(", ")
				.xmap(|stops| format!("linear({stops})")),
		}
		.xmap(CssValue::expression)
		.xok()
	}
}

/// The css of `count` steps jumping at `jump`.
fn css_steps(count: usize, jump: JumpAt) -> Result<String> {
	let jump = match (count, jump) {
		(0, _) => bevybail!("an ease of no steps has no css form"),
		// css refuses one step with no jump, which holds its start to the end
		(_, JumpAt::End) | (1, JumpAt::None) => "end",
		(_, JumpAt::Start) => "start",
		(_, JumpAt::None) => "jump-none",
		(_, JumpAt::Both) => "jump-both",
	};
	format!("steps({count}, {jump})").xok()
}

/// `number` to at most `digits` decimal places, with no trailing zeros.
fn css_number(number: f32, digits: usize) -> String {
	let text = format!("{number:.digits$}");
	match text.trim_end_matches('0').trim_end_matches('.') {
		"-0" => "0".to_string(),
		text => text.to_string(),
	}
}

/// The css of each property this module declares.
pub(crate) fn token_map() -> CssTokenMap {
	CssTokenMap::default()
		.insert(TransitionDurationProp)
		.insert(TransitionEaseProp)
		.insert(AnimationDurationProp)
		.insert(TransformProp)
}

#[cfg(test)]
mod test {
	use super::*;

	fn css(ease: EaseFunction) -> String {
		ease.as_css_value().unwrap().to_string()
	}

	/// The numbers of a css function, `name(1, 2 50%)`.
	fn arguments(css: &str) -> Vec<Vec<f32>> {
		css.split_once('(')
			.unwrap()
			.1
			.trim_end_matches(')')
			.split(',')
			.map(|argument| {
				argument
					.split_whitespace()
					.map(|number| number.trim_end_matches('%').parse().unwrap())
					.collect()
			})
			.collect()
	}

	/// The eased fraction a browser answers for `css` at `time`.
	fn sample_css(css: &str, time: f32) -> f32 {
		if css == "linear" {
			return time;
		}
		let arguments = arguments(css);
		if css.starts_with("cubic-bezier") {
			let [x1, y1, x2, y2] =
				arguments.concat().try_into().expect("four numbers");
			return EasePiece {
				controls: [Vec2::new(x1, y1), Vec2::new(x2, y2)],
				..EasePiece::linear(EaseKnot::default(), EaseKnot {
					time: 1.,
					value: 1.,
				})
			}
			.sample(time);
		}
		css.starts_with("linear(").xpect_true();
		let last = arguments.len() - 1;
		let stops = arguments
			.iter()
			.enumerate()
			.map(|(i, stop)| EaseKnot {
				value: stop[0],
				time: stop
					.get(1)
					.map(|percent| percent / 100.)
					.unwrap_or(if i == last { 1. } else { 0. }),
			})
			.collect::<Vec<_>>();
		stops
			.windows(2)
			.find(|pair| time <= pair[1].time)
			.map(|pair| EasePiece::linear(pair[0], pair[1]).sample(time))
			.unwrap()
	}

	#[beet_core::test]
	fn every_ease_is_the_css_it_claims() {
		let mut strays = Vec::new();
		for ease in [
			EaseFunction::Linear,
			EaseFunction::QuadraticIn,
			EaseFunction::QuadraticOut,
			EaseFunction::QuadraticInOut,
			EaseFunction::CubicIn,
			EaseFunction::CubicOut,
			EaseFunction::CubicInOut,
			EaseFunction::QuarticIn,
			EaseFunction::QuarticOut,
			EaseFunction::QuarticInOut,
			EaseFunction::QuinticIn,
			EaseFunction::QuinticOut,
			EaseFunction::QuinticInOut,
			EaseFunction::SmoothStepIn,
			EaseFunction::SmoothStepOut,
			EaseFunction::SmoothStep,
			EaseFunction::SmootherStepIn,
			EaseFunction::SmootherStepOut,
			EaseFunction::SmootherStep,
			EaseFunction::SineIn,
			EaseFunction::SineOut,
			EaseFunction::SineInOut,
			EaseFunction::CircularIn,
			EaseFunction::CircularOut,
			EaseFunction::CircularInOut,
			EaseFunction::ExponentialIn,
			EaseFunction::ExponentialOut,
			EaseFunction::ExponentialInOut,
			EaseFunction::ElasticIn,
			EaseFunction::ElasticOut,
			EaseFunction::ElasticInOut,
			EaseFunction::BackIn,
			EaseFunction::BackOut,
			EaseFunction::BackInOut,
			EaseFunction::BounceIn,
			EaseFunction::BounceOut,
			EaseFunction::BounceInOut,
			EaseFunction::Elastic(12.),
		] {
			let css = css(ease);
			let error = (0..=1000)
				.map(|sample| sample as f32 / 1000.)
				.map(|time| {
					(sample_css(&css, time) - ease.sample_clamped(time)).abs()
				})
				.fold(0., f32::max);
			// the tolerance, and what rounding its numbers adds
			if error > EaseFit::DEFAULT_TOLERANCE * 1.5 {
				strays.push(format!("{ease:?} {error:.5}: {css}"));
			}
		}
		strays.xpect_empty();
	}

	#[beet_core::test]
	fn writes_the_shortest_form() {
		css(EaseFunction::Linear).xpect_eq("linear");
		css(EaseFunction::CubicIn)
			.xpect_eq("cubic-bezier(0.3333, 0, 0.6667, 0)");
		css(EaseFunction::BackOut)
			.xpect_eq("cubic-bezier(0.3333, 1.5672, 0.6667, 1)");
		css(EaseFunction::BounceOut).xpect_starts_with("linear(0, ");
	}

	#[beet_core::test]
	fn steps_say_where_they_jump() {
		for (count, jump, expected) in [
			(4, JumpAt::End, "steps(4, end)"),
			(4, JumpAt::Start, "steps(4, start)"),
			(4, JumpAt::None, "steps(4, jump-none)"),
			(4, JumpAt::Both, "steps(4, jump-both)"),
			(1, JumpAt::None, "steps(1, end)"),
		] {
			css(EaseFunction::Steps(count, jump)).xpect_eq(expected);
		}
		EaseFunction::Steps(0, JumpAt::End)
			.as_css_value()
			.unwrap_err()
			.to_string()
			.xpect_contains("no steps");
	}
}
