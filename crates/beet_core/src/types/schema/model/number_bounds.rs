//! [`NumberBounds`]: the range and step a numeric schema declares, the one
//! shape every spelling of them lowers through.
use crate::prelude::*;

/// The bounds a number may take: a minimum, a maximum and a step, each absent
/// when unbounded.
///
/// One shape for every spelling, so each lands as the same constraints: JSON
/// Schema's `minimum`, `maximum` and `multipleOf` ([`ValueSchema::from_value`]),
/// a reflected field's attribute, and what a generated form reads back off a
/// schema ([`of`](Self::of)) to bound its control.
///
/// ```
/// # use beet_core::prelude::*;
/// #[derive(Reflect)]
/// struct Stem {
/// 	#[reflect(@NumberBounds::range(0., 1.).with_step(0.05))]
/// 	height: f64,
/// }
/// let schema = ValueSchema::of::<Stem>();
/// let height = schema.get_field_schema(&[FieldSegment::key("height")]).unwrap();
/// NumberBounds::of(&height)
/// 	.unwrap()
/// 	.xpect_eq(NumberBounds::range(0., 1.).with_step(0.05));
/// ```
///
/// Bounds are held as `f64`, so an integer bound beyond 2^53 is not exact.
#[derive(Debug, Default, Clone, Copy, PartialEq, Reflect, SetWith)]
pub struct NumberBounds {
	/// The least value allowed.
	#[set_with(unwrap_option)]
	pub min: Option<f64>,
	/// The greatest value allowed.
	#[set_with(unwrap_option)]
	pub max: Option<f64>,
	/// The value must be a multiple of this from zero.
	#[set_with(unwrap_option)]
	pub step: Option<f64>,
}

impl NumberBounds {
	/// Bounds at both ends, with no step.
	pub fn range(min: f64, max: f64) -> Self {
		Self {
			min: Some(min),
			max: Some(max),
			step: None,
		}
	}

	/// Whether no bound is declared.
	pub fn is_empty(&self) -> bool {
		self.min.is_none() && self.max.is_none() && self.step.is_none()
	}

	/// The bounds a numeric schema declares, the last of each kind winning, or
	/// `None` for a schema that is not a number. An [`Optional`] number's are
	/// its inner number's.
	///
	/// [`Optional`]: ValueSchema::Optional
	pub fn of(schema: &ValueSchema) -> Option<Self> {
		Self::fold(schema, |_| true)
	}

	/// The bounds a numeric schema refuses a value by, [`of`](Self::of) with
	/// each that only adjusts one left out.
	pub fn refusing(schema: &ValueSchema) -> Option<Self> {
		Self::fold(schema, |behavior| *behavior == ConstraintBehavior::Error)
	}

	/// The bounds of `schema` whose behavior `keeps`.
	fn fold(
		schema: &ValueSchema,
		keeps: fn(&ConstraintBehavior) -> bool,
	) -> Option<Self> {
		/// Folds one numeric constraint list into bounds.
		macro_rules! fold {
			($constraints:expr, $constraint:ident) => {
				$constraints.iter().fold(
					Self::default(),
					|bounds, constraint| match constraint {
						$constraint::Min(min) if keeps(&min.behavior) => {
							bounds.with_min(min.value as f64)
						}
						$constraint::Max(max) if keeps(&max.behavior) => {
							bounds.with_max(max.value as f64)
						}
						$constraint::Step(step) if keeps(&step.behavior) => {
							bounds.with_step(step.value as f64)
						}
						_ => bounds,
					},
				)
			};
		}
		match schema {
			ValueSchema::I64(schema) => {
				fold!(schema.constraints, I64Constraint)
			}
			ValueSchema::U64(schema) => {
				fold!(schema.constraints, U64Constraint)
			}
			ValueSchema::F64(schema) => {
				fold!(schema.constraints, F64Constraint)
			}
			ValueSchema::Optional(inner) => return Self::fold(inner, keeps),
			_ => return None,
		}
		.xsome()
	}

	/// `schema` with these bounds appended as rejecting constraints, an
	/// [`Optional`] number's landing on its inner number.
	///
	/// # Errors
	///
	/// Where the bounds cannot apply: `schema` is not a number, a bound is not
	/// finite, the step is not positive, the minimum exceeds the maximum, or an
	/// integer schema's bound is fractional or outside its type's range.
	///
	/// [`Optional`]: ValueSchema::Optional
	pub fn apply(&self, mut schema: ValueSchema) -> Result<ValueSchema> {
		self.check()?;
		/// Appends each declared bound to one numeric constraint list, after
		/// converting it into the schema's number type.
		macro_rules! append {
			($schema:expr, $constraint:ident, $min:ident, $max:ident, $step:ident, $convert:expr) => {{
				let convert = $convert;
				if let Some(min) = self.min {
					$schema.constraints.push($constraint::Min($min {
						value: convert(min, "minimum")?,
						behavior: ConstraintBehavior::Error,
					}));
				}
				if let Some(max) = self.max {
					$schema.constraints.push($constraint::Max($max {
						value: convert(max, "maximum")?,
						behavior: ConstraintBehavior::Error,
					}));
				}
				if let Some(step) = self.step {
					$schema.constraints.push($constraint::Step($step {
						value: convert(step, "step")?,
						behavior: ConstraintBehavior::Error,
					}));
				}
			}};
		}
		match &mut schema {
			ValueSchema::I64(inner) => append!(
				inner,
				I64Constraint,
				I64Min,
				I64Max,
				I64Step,
				|value: f64, name: &str| integral(
					value,
					name,
					i64::MIN as f64,
					i64::MAX as f64
				)
				.map(|value| value as i64)
			),
			ValueSchema::U64(inner) => append!(
				inner,
				U64Constraint,
				U64Min,
				U64Max,
				U64Step,
				|value: f64, name: &str| integral(
					value,
					name,
					0.,
					u64::MAX as f64
				)
				.map(|value| value as u64)
			),
			ValueSchema::F64(inner) => append!(
				inner,
				F64Constraint,
				F64Min,
				F64Max,
				F64Step,
				|value: f64, _name: &str| Result::<f64>::Ok(value)
			),
			ValueSchema::Optional(inner) => {
				**inner = self.apply(core::mem::take(&mut **inner))?;
			}
			other => bevybail!(
				"a numeric bound cannot apply to a `{}` schema",
				other.variant_name()
			),
		}
		schema.xok()
	}

	/// The checks every number type shares.
	fn check(&self) -> Result {
		for (name, bound) in [
			("minimum", self.min),
			("maximum", self.max),
			("step", self.step),
		] {
			if let Some(bound) = bound
				&& !bound.is_finite()
			{
				bevybail!("the {name} `{bound}` is not a finite number");
			}
		}
		if let Some(step) = self.step
			&& step <= 0.
		{
			bevybail!("the step `{step}` is not positive");
		}
		if let (Some(min), Some(max)) = (self.min, self.max)
			&& min > max
		{
			bevybail!("the minimum `{min}` exceeds the maximum `{max}`");
		}
		OK
	}
}

/// `value` as an integer bound, refused when fractional or outside the
/// integer type's range.
fn integral(value: f64, name: &str, least: f64, most: f64) -> Result<f64> {
	if math_ext::fract(value) != 0. {
		bevybail!("the {name} `{value}` is not an integer");
	}
	if value < least || value > most {
		bevybail!("the {name} `{value}` is outside the integer type's range");
	}
	value.xok()
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	/// Bounds applied and read back are the bounds declared.
	#[crate::test]
	fn round_trips_through_constraints() {
		let bounds = NumberBounds::range(-2., 8.).with_step(2.);
		for schema in [ValueSchema::I64(default()), ValueSchema::F64(default())]
		{
			NumberBounds::of(&bounds.apply(schema).unwrap())
				.unwrap()
				.xpect_eq(bounds);
		}
	}

	#[crate::test]
	fn lands_on_an_optional_number() {
		let schema = NumberBounds::range(0., 1.)
			.apply(ValueSchema::Optional(Box::new(ValueSchema::F64(default()))))
			.unwrap();
		NumberBounds::of(&schema)
			.unwrap()
			.xpect_eq(NumberBounds::range(0., 1.));
	}

	#[crate::test]
	fn refuses_where_it_cannot_apply() {
		let refusal = |bounds: NumberBounds, schema: ValueSchema| {
			bounds.apply(schema).unwrap_err().to_string()
		};
		refusal(NumberBounds::range(0., 1.), ValueSchema::String(default()))
			.xpect_contains("cannot apply to a `String`");
		refusal(NumberBounds::range(0., 0.5), ValueSchema::I64(default()))
			.xpect_contains("maximum `0.5` is not an integer");
		refusal(
			NumberBounds::default().with_min(-1.),
			ValueSchema::U64(default()),
		)
		.xpect_contains("outside the integer type's range");
		refusal(NumberBounds::range(2., 1.), ValueSchema::F64(default()))
			.xpect_contains("exceeds the maximum");
		refusal(
			NumberBounds::default().with_step(0.),
			ValueSchema::F64(default()),
		)
		.xpect_contains("not positive");
		refusal(
			NumberBounds::default().with_max(f64::INFINITY),
			ValueSchema::F64(default()),
		)
		.xpect_contains("not a finite number");
	}
}
