//! [`Binding`], the value of an [`Intent`](crate::prelude::Intent): the
//! controls that mean it, each shaped.
use crate::prelude::*;
use beet_core::prelude::*;

/// The controls that mean an intent, each shaped, ie a keyboard's `Enter`
/// and a gamepad's `ButtonA` both meaning
/// [`Activate`](crate::prelude::Activate).
///
/// Controls are named, never an [`Entity`], since a rule is reflected and
/// serialized and an entity means nothing in another world. A name resolves
/// to its surface's [`Control`](crate::prelude::Control) when the claims
/// resolve, never per event.
///
/// Authored as a control's name, a list of them, or held controls joined to
/// the control by `+`, ie `Enter`, `["ButtonA","Space"]` or `"Shift+Tab"`.
/// The winning declaration replaces the whole binding, as the cascade does
/// every value.
#[derive(
	Debug,
	Default,
	Clone,
	PartialEq,
	Deref,
	Reflect,
	serde::Serialize,
	serde::Deserialize,
)]
#[reflect(Default)]
pub struct Binding(Vec<ControlBinding>);

impl Binding {
	/// A binding of each of `controls`.
	pub fn new(controls: impl IntoIterator<Item = ControlBinding>) -> Self {
		Self(controls.into_iter().collect())
	}

	/// Parses a binding's text, `,` separating its controls, ie
	/// `Shift+Tab` or `ButtonA, Space`.
	///
	/// # Errors
	/// Errors on an empty control name.
	pub fn parse(text: &str) -> Result<Self> {
		text.split(',')
			.map(ControlBinding::parse)
			.collect::<Result<Vec<_>>>()?
			.xmap(Self)
			.xok()
	}

	/// A binding's authored value, `Ok(None)` declining a shape that is none:
	/// a name, or a list of names and `{control, held, shape}` structs.
	fn from_value(value: &Value) -> Result<Option<Self>> {
		match value {
			Value::Str(text) => Self::parse(text)?.xsome().xok(),
			Value::List(items) => items
				.iter()
				.map(|item| match item {
					Value::Str(text) => ControlBinding::parse(text),
					other => other.clone().into_serde::<ControlBinding>(),
				})
				.collect::<Result<Vec<_>>>()?
				.xmap(Self)
				.xsome()
				.xok(),
			_ => Ok(None),
		}
	}

	/// The binding `value`, declared for `entity`, holds, an alias followed to
	/// the one it names. `None` where that is no binding, which like an invalid
	/// css declaration claims nothing.
	pub(crate) fn declared(
		rules: &RuleSetQuery,
		entity: Entity,
		value: &TokenValue,
		memo: &mut CascadeMemo,
	) -> Option<Self> {
		match value {
			TokenValue::Value(value) => value.value().clone(),
			TokenValue::Token(alias) => {
				rules.resolve_untyped(entity, alias, memo)?
			}
		}
		.into_serde()
		.ok()
	}

	/// Teaches every authoring seam a binding's spelling, once per process.
	pub(crate) fn register_literal() {
		LiteralParser::register::<Self>(
			LiteralParser::new(Self::from_value).with_hint(
				"a binding, ie `Enter`, `[\"ButtonA\",\"Space\"]` or `Shift+Tab`",
			),
		);
	}
}

impl From<ControlBinding> for Binding {
	fn from(control: ControlBinding) -> Self { Self(vec![control]) }
}

/// One control meaning an intent, the controls held for it to count, and
/// how its live value is read.
#[derive(
	Debug,
	Default,
	Clone,
	PartialEq,
	Get,
	SetWith,
	Reflect,
	serde::Serialize,
	serde::Deserialize,
)]
#[reflect(Default)]
#[serde(default)]
pub struct ControlBinding {
	/// The control by its name on the board, ie `ButtonA`, `KeyZ`.
	control: ControlName,
	/// Controls held for it to count, ie `[Control]` for ctrl+z.
	held: Vec<ControlName>,
	/// How the control's raw value is read.
	shape: AxisShape,
}

impl ControlBinding {
	/// The control named `control`, nothing held, its value unshaped.
	pub fn new(control: impl Into<ControlName>) -> Self {
		Self {
			control: control.into(),
			..default()
		}
	}

	/// Parses held controls joined to the control by `+`, ie `Shift+Tab`.
	///
	/// # Errors
	/// Errors on an empty control name.
	pub fn parse(text: &str) -> Result<Self> {
		let mut names = text
			.split('+')
			.map(str::trim)
			.map(|name| match name.is_empty() {
				true => bevybail!("`{text}` names an empty control"),
				false => ControlName::new(name).xok(),
			})
			.collect::<Result<Vec<_>>>()?;
		// `split` yields at least one item
		let control = names.pop().unwrap_or_default();
		Self {
			control,
			held: names,
			shape: default(),
		}
		.xok()
	}
}

/// A control's name on its board, ie `Enter`, `Shift` or `ButtonA`.
#[derive(
	Debug,
	Default,
	Clone,
	PartialEq,
	Eq,
	Hash,
	PartialOrd,
	Ord,
	Deref,
	Reflect,
	serde::Serialize,
	serde::Deserialize,
)]
#[reflect(Default)]
#[serde(transparent)]
pub struct ControlName(SmolStr);

impl ControlName {
	/// The control named `name`.
	pub fn new(name: impl Into<SmolStr>) -> Self { Self(name.into()) }
}

impl From<&str> for ControlName {
	fn from(name: &str) -> Self { Self::new(name) }
}

impl core::fmt::Display for ControlName {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		self.0.fmt(f)
	}
}

/// How a control's raw value is shaped: deadzone, scale, invert, and the
/// threshold past which it is pressed, its digital edge.
#[derive(
	Debug, Clone, Copy, PartialEq, Reflect, serde::Serialize, serde::Deserialize,
)]
#[reflect(Default)]
#[serde(default)]
pub struct AxisShape {
	/// A magnitude below which the value reads as zero.
	pub deadzone: f32,
	/// The factor the value is scaled by past the deadzone.
	pub scale: f32,
	/// Whether the value reads negated, ie a stick's y axis.
	pub invert: bool,
	/// The shaped value at or past which the control is pressed.
	pub threshold: f32,
}

impl Default for AxisShape {
	fn default() -> Self {
		Self {
			deadzone: 0.,
			scale: 1.,
			invert: false,
			threshold: 0.5,
		}
	}
}

impl AxisShape {
	/// `raw` as this shape reads it.
	pub fn shape(&self, raw: f32) -> f32 {
		let value = match raw.abs() < self.deadzone {
			true => 0.,
			false => raw * self.scale,
		};
		match self.invert {
			true => -value,
			false => value,
		}
	}

	/// Whether `raw` reads as pressed.
	pub fn is_pressed(&self, raw: f32) -> bool {
		self.shape(raw) >= self.threshold
	}
}

#[cfg(test)]
mod test {
	use super::*;

	#[beet_core::test]
	fn parses_held_controls() {
		Binding::parse("Shift+Tab, ButtonA")
			.unwrap()
			.xpect_eq(Binding::new([
				ControlBinding::new("Tab").with_held(vec!["Shift".into()]),
				ControlBinding::new("ButtonA"),
			]));
		Binding::parse("Shift+").unwrap_err();
	}

	#[beet_core::test]
	fn reads_every_authored_shape() {
		let list = Value::List(vec![
			Value::Str("Enter".into()),
			Value::from_serde(&ControlBinding::new("StickLeft.x").with_shape(
				AxisShape {
					deadzone: 0.15,
					..default()
				},
			))
			.unwrap(),
		]);
		Binding::from_value(&list)
			.unwrap()
			.unwrap()
			.len()
			.xpect_eq(2);
		Binding::from_value(&Value::Int(1)).unwrap().xpect_none();
	}

	#[beet_core::test]
	fn shapes_a_raw_value() {
		let shape = AxisShape {
			deadzone: 0.2,
			invert: true,
			..default()
		};
		shape.shape(0.1).xpect_eq(0.);
		shape.is_pressed(-0.8).xpect_true();
		AxisShape::default().is_pressed(1.).xpect_true();
		AxisShape::default().is_pressed(0.).xpect_false();
	}
}
