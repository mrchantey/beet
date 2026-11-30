//! The scalar arms of a [`DynamicForm`](super::DynamicForm): the leaves that
//! bind one value and need no walk of their own.
//!
//! Each is one control from [`controls`](crate::widgets::controls) carrying the
//! leaf's path as its `name` and its resolved [`WritePolicy`] as its `write`,
//! so a schema's hints and constraints arrive as the widget's own bounds
//! rather than as a second validation pass.
use super::field_layout::labeled;
use super::field_layout::widget;
use crate::prelude::*;
use beet_core::prelude::*;

/// The boolean arm: the [`Checkbox`], the one control that produces a `Bool`.
pub(super) fn bool_field(
	field: FieldRef,
	label: Option<String>,
	write: WritePolicy,
) -> Snippet {
	labeled(
		label,
		widget(Checkbox {
			name: Some(field.field_path.to_string()),
			field: Some(field),
			write: Some(write),
			checked: false,
		}),
	)
}

/// The string arm: a [`TextArea`] for multiline prose, else a [`TextField`],
/// masked when the schema marks the value sensitive.
pub(super) fn string_field(
	schema: &StringSchema,
	field: FieldRef,
	label: Option<String>,
	write: WritePolicy,
) -> Snippet {
	let name = Some(field.field_path.to_string());
	let widget = if schema.multiline {
		widget(TextArea {
			name,
			field: Some(field),
			write: Some(write),
			..default()
		})
	} else {
		widget(TextField {
			name,
			field: Some(field),
			write: Some(write),
			sensitive: schema.sensitive,
			..default()
		})
	};
	labeled(label, widget)
}

/// The color arm, a field described by [`ValueSchema::COLOR`]: a
/// [`ColorField`] over the `Color` it holds, writing on its own default
/// unless a field above declared otherwise.
pub(super) fn color_field(
	field: FieldRef,
	label: Option<String>,
	write: Option<WritePolicy>,
) -> Snippet {
	labeled(
		label,
		widget(ColorField {
			name: Some(field.field_path.to_string()),
			field: Some(field),
			write,
			..default()
		}),
	)
}

/// The numeric arms: a [`NumberField`] carrying whichever `Min`/`Max`/`Step`
/// bounds the schema declares, the last of each kind winning, or a
/// [`SliderField`] when both ends are bounded. `write` is the policy a field
/// above declared, if any, else each control's own default.
///
/// A macro because the three numeric schemas share the shape but not the
/// constraint type.
macro_rules! number_arm {
	($arm:ident, $schema:ident, $constraint:ident) => {
		#[doc = concat!("The `", stringify!($schema), "` arm.")]
		pub(super) fn $arm(
			schema: &$schema,
			field: FieldRef,
			label: Option<String>,
			write: Option<WritePolicy>,
		) -> Snippet {
			let mut bounds = NumberBounds::default();
			for constraint in &schema.constraints {
				match constraint {
					$constraint::Min(min) => {
						bounds.min = Some(min.value as f64)
					}
					$constraint::Max(max) => {
						bounds.max = Some(max.value as f64)
					}
					$constraint::Step(step) => {
						bounds.step = Some(step.value as f64)
					}
				}
			}
			number_field(bounds, field, label, write)
		}
	};
}

number_arm!(i64_field, I64Schema, I64Constraint);
number_arm!(u64_field, U64Schema, U64Constraint);
number_arm!(f64_field, F64Schema, F64Constraint);

/// The bounds a numeric schema declares, each absent when unbounded.
#[derive(Default)]
struct NumberBounds {
	min: Option<f64>,
	max: Option<f64>,
	step: Option<f64>,
}

/// The control the three numeric arms share, carrying their extracted
/// bounds: a [`SliderField`] when both ends are bounded, else a
/// [`NumberField`], which writes on [`Blur`](WritePolicy::Blur) unless a
/// field above declared otherwise.
fn number_field(
	NumberBounds { min, max, step }: NumberBounds,
	field: FieldRef,
	label: Option<String>,
	write: Option<WritePolicy>,
) -> Snippet {
	let name = Some(field.field_path.to_string());
	let control = match (min, max) {
		(Some(_), Some(_)) => widget(SliderField {
			name,
			field: Some(field),
			value: None,
			write,
			min,
			max,
			step,
		}),
		_ => widget(NumberField {
			name,
			field: Some(field),
			write: Some(write.unwrap_or(WritePolicy::Blur)),
			min,
			max,
			step,
			..default()
		}),
	};
	labeled(label, control)
}

#[cfg(test)]
mod test {
	use crate::widgets::schema_ui::test_ext;
	use beet_core::prelude::*;

	#[beet_core::test]
	fn bool_dispatches_to_a_checkbox() {
		test_ext::form_html(ValueSchema::Bool(default()))
			.xpect_contains("type=\"checkbox\"");
	}

	/// A number carries its constraint bounds onto the control, so the widget
	/// enforces what the schema declares without restating it.
	#[beet_core::test]
	fn numbers_dispatch_to_a_number_field_with_bounds() {
		test_ext::form_html(ValueSchema::I64(I64Schema {
			constraints: vec![
				I64Constraint::Min(I64Min {
					value: 1,
					behavior: default(),
				}),
				I64Constraint::Max(I64Max {
					value: 9,
					behavior: default(),
				}),
				I64Constraint::Step(I64Step {
					value: 2,
					behavior: default(),
				}),
			],
		}))
		.xpect_contains("type=\"number\"")
		.xpect_contains("min=\"1\"")
		.xpect_contains("max=\"9\"")
		.xpect_contains("step=\"2\"");
	}

	/// A number bounded at both ends is a slider beside its typed field,
	/// both over the one leaf; bounded at one end, the field alone.
	#[beet_core::test]
	fn bounded_numbers_dispatch_to_a_slider() {
		let bounded = |constraints| {
			test_ext::form_html(ValueSchema::F64(F64Schema { constraints }))
		};
		let min = F64Constraint::Min(F64Min {
			value: 0.,
			behavior: default(),
		});
		let max = F64Constraint::Max(F64Max {
			value: 0.5,
			behavior: default(),
		});
		bounded(vec![min.clone(), max])
			.xpect_contains("type=\"range\"")
			.xpect_contains("max=\"0.5\"")
			.xpect_contains("type=\"number\"");
		bounded(vec![min]).xnot().xpect_contains("type=\"range\"");
	}

	/// A color, described by name, is a color field.
	#[beet_core::test]
	fn colors_dispatch_to_a_color_field() {
		test_ext::form_html(ValueSchema::reference(ValueSchema::COLOR))
			.xpect_contains("type=\"color\"");
	}

	#[beet_core::test]
	fn strings_dispatch_by_hint() {
		test_ext::form_html(ValueSchema::String(default()))
			.xpect_contains("type=\"text\"");
		test_ext::form_html(ValueSchema::String(
			StringSchema::default().multiline(),
		))
		.xpect_contains("<textarea");
		test_ext::form_html(ValueSchema::String(
			StringSchema::default().sensitive(),
		))
		.xpect_contains("type=\"password\"");
	}
}
