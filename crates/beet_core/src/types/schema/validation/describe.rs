//! [`ValueSchema::describe`] and [`ValueSchema::mismatch`]: a schema in an
//! author's words, the one wording every diagnostic about a value's kind uses.
use crate::prelude::*;

impl ValueSchema {
	/// This schema in an author's words with its article, ie a `u8` for the
	/// range a `u8` holds or one of `plain`, `loud` for an enum of units: what
	/// a diagnostic says a value should be. A nullable schema reads as what it
	/// holds, its null named where a diagnostic needs it.
	pub fn describe(&self) -> SmolStr {
		match self {
			Self::Any => "any value".into(),
			Self::Null => "null".into(),
			Self::Bool(_) => "a `bool`".into(),
			Self::I64(schema) => {
				let (min, max) = schema.constraints.iter().fold(
					(None, None),
					|(min, max), constraint| match constraint {
						I64Constraint::Min(bound) => (Some(bound.value), max),
						I64Constraint::Max(bound) => (min, Some(bound.value)),
						_ => (min, max),
					},
				);
				// a width's range reads as its word
				match (min, max) {
					(Some(-128), Some(127)) => "an `i8`",
					(Some(-32768), Some(32767)) => "an `i16`",
					(Some(-2147483648), Some(2147483647)) => "an `i32`",
					_ => "an `i64`",
				}
				.into()
			}
			Self::U64(schema) => {
				let max = schema.constraints.iter().find_map(|constraint| {
					match constraint {
						U64Constraint::Max(bound) => Some(bound.value),
						_ => None,
					}
				});
				match max {
					Some(255) => "a `u8`",
					Some(65535) => "a `u16`",
					Some(4294967295) => "a `u32`",
					_ => "a `u64`",
				}
				.into()
			}
			Self::F64(_) => "an `f64`".into(),
			Self::String(_) => "a `string`".into(),
			Self::Bytes(_) => "`bytes`".into(),
			Self::Entity(_) => "an `entity`".into(),
			Self::Struct(_) => "a group".into(),
			Self::Tuple(_) => "a tuple".into(),
			Self::List(_) => "a list".into(),
			Self::Map(_) => "a map".into(),
			Self::Enum(schema) => format!(
				"one of {}",
				schema
					.variants
					.iter()
					.map(|variant| format!("`{}`", variant.name))
					.collect::<Vec<_>>()
					.join(", ")
			)
			.into(),
			Self::Optional(inner) => inner.describe(),
			Self::Ref(SchemaRef::Document(path)) => {
				format!("the schema of `{path}`").into()
			}
			Self::Ref(schema_ref) => {
				format!("`{}`", schema_ref.as_str()).into()
			}
		}
	}

	/// What this schema expects against the `value` found in its place, ie
	/// a `u32`, not a string, or a `u8`, not 300 for a number outside it.
	pub fn mismatch(&self, value: &Value) -> String {
		let numeric = |schema: &Self| {
			matches!(schema, Self::I64(_) | Self::U64(_) | Self::F64(_))
		};
		let schema = match self {
			Self::Optional(inner) => inner.as_ref(),
			schema => schema,
		};
		let found = match value {
			Value::Int(_) | Value::Uint(_) | Value::Float(_)
				if numeric(schema) =>
			{
				value.to_string()
			}
			value => value.describe().to_string(),
		};
		format!("{}, not {found}", self.describe())
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	#[crate::test]
	fn a_width_reads_as_its_word() {
		ValueSchema::of::<u8>().describe().xpect_eq("a `u8`");
		ValueSchema::of::<i32>().describe().xpect_eq("an `i32`");
		ValueSchema::of::<Option<String>>()
			.describe()
			.xpect_eq("a `string`");
	}

	#[crate::test]
	fn a_mismatch_names_both_sides() {
		ValueSchema::of::<u32>()
			.mismatch(&Value::str("three"))
			.xpect_eq("a `u32`, not a string");
		ValueSchema::of::<u8>()
			.mismatch(&Value::Uint(300))
			.xpect_eq("a `u8`, not 300");
	}
}
