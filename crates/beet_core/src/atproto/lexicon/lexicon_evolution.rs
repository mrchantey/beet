//! How a lexicon may change between releases, by atproto's rule: a record
//! valid under the published lexicon stays valid under the next, and one
//! written under the next stays valid under the published.
use crate::prelude::*;

/// One change from a published lexicon that would strand the records stored
/// under it, naming the field and what changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LexiconBreak {
	/// The field, dotted through nested objects, ie `due.day`.
	pub field: SmolStr,
	/// What changed, ie `made required`.
	pub change: SmolStr,
}

impl core::fmt::Display for LexiconBreak {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		write!(f, "`{}` {}", self.field, self.change)
	}
}

impl LexiconDoc {
	/// Each change from `published` that strands a record stored under it,
	/// field by field through nested objects: a field's kind changed, a bound
	/// tightened, a field added or made required, a required field removed,
	/// or a reference moved. Allowed and so not listed: a field added that is
	/// not required, a field removed that was not, a description, a bound
	/// loosened.
	pub fn breaks_from(&self, published: &Self) -> Vec<LexiconBreak> {
		let mut breaks = Vec::new();
		match (published.defs.get(Self::MAIN), self.defs.get(Self::MAIN)) {
			(Some(old), Some(new)) => compare("", old, new, &mut breaks),
			(Some(_), None) => breaks.push(LexiconBreak {
				field: "main".into(),
				change: "removed".into(),
			}),
			_ => {}
		}
		breaks
	}
}

/// Push each break from `old` to `new` at `field`.
fn compare(
	field: &str,
	old: &LexiconSchema,
	new: &LexiconSchema,
	breaks: &mut Vec<LexiconBreak>,
) {
	let mut push = |change: String| {
		breaks.push(LexiconBreak {
			field: match field.is_empty() {
				true => "record".into(),
				false => field.into(),
			},
			change: change.into(),
		})
	};
	match (old, new) {
		(
			LexiconSchema::Record { record: old, .. },
			LexiconSchema::Record { record: new, .. },
		) => compare(field, old, new, breaks),
		(LexiconSchema::Object(old), LexiconSchema::Object(new)) => {
			compare_objects(field, old, new, breaks)
		}
		(
			LexiconSchema::Integer {
				minimum: old_min,
				maximum: old_max,
			},
			LexiconSchema::Integer {
				minimum: new_min,
				maximum: new_max,
			},
		) => {
			if tightened(*old_min, *new_min, |old, new| new > old) {
				push(format!("raised its minimum to {}", new_min.unwrap()));
			}
			if tightened(*old_max, *new_max, |old, new| new < old) {
				push(format!("lowered its maximum to {}", new_max.unwrap()));
			}
		}
		(
			LexiconSchema::String { format: old, .. },
			LexiconSchema::String { format: new, .. },
		) => {
			if new.is_some() && new != old {
				push(format!(
					"took the format `{}`",
					new.as_deref().unwrap_or_default()
				));
			}
		}
		(
			LexiconSchema::Array { items: old },
			LexiconSchema::Array { items: new },
		) => compare(&format!("{field}[]"), old, new, breaks),
		(
			LexiconSchema::Ref { r#ref: old },
			LexiconSchema::Ref { r#ref: new },
		) => {
			if old != new {
				push(format!("moved its reference from `{old}` to `{new}`"));
			}
		}
		(
			LexiconSchema::Union {
				refs: old,
				closed: old_closed,
			},
			LexiconSchema::Union {
				refs: new,
				closed: new_closed,
			},
		) => {
			if let Some(dropped) = old.iter().find(|r#ref| !new.contains(r#ref))
			{
				push(format!("dropped `{dropped}` from its union"));
			}
			if *new_closed && !old_closed {
				push("closed its union".into());
			}
		}
		(old, new)
			if core::mem::discriminant(old) != core::mem::discriminant(new) =>
		{
			push(format!("changed from {} to {}", kind(old), kind(new)));
		}
		_ => {}
	}
}

/// Push each break from the object `old` to `new` at `field`.
fn compare_objects(
	field: &str,
	old: &LexiconObject,
	new: &LexiconObject,
	breaks: &mut Vec<LexiconBreak>,
) {
	let path = |key: &str| match field.is_empty() {
		true => SmolStr::from(key),
		false => format!("{field}.{key}").into(),
	};
	for (key, old_schema) in &old.properties {
		let required = old.required.contains(key);
		match new.properties.get(key) {
			None if required => breaks.push(LexiconBreak {
				field: path(key),
				change: "was required and is removed".into(),
			}),
			None => {}
			Some(new_schema) => {
				if !required && new.required.contains(key) {
					breaks.push(LexiconBreak {
						field: path(key),
						change: "made required".into(),
					});
				}
				if old.nullable.contains(key) && !new.nullable.contains(key) {
					breaks.push(LexiconBreak {
						field: path(key),
						change: "no longer nullable".into(),
					});
				}
				compare(&path(key), old_schema, new_schema, breaks);
			}
		}
	}
	for key in new.properties.keys().filter(|key| {
		!old.properties.contains_key(*key) && new.required.contains(*key)
	}) {
		breaks.push(LexiconBreak {
			field: path(key),
			change: "added as required".into(),
		});
	}
}

/// Whether a bound went from `old` to a tighter `new`, `tighter` comparing
/// two set bounds: a bound set where none was is tighter.
fn tightened(
	old: Option<i64>,
	new: Option<i64>,
	tighter: impl Fn(i64, i64) -> bool,
) -> bool {
	match (old, new) {
		(None, Some(_)) => true,
		(Some(old), Some(new)) => tighter(old, new),
		_ => false,
	}
}

/// The lexicon type `schema` is, as a lexicon spells it.
fn kind(schema: &LexiconSchema) -> &'static str {
	match schema {
		LexiconSchema::Record { .. } => "record",
		LexiconSchema::Object(_) => "object",
		LexiconSchema::Null => "null",
		LexiconSchema::Boolean => "boolean",
		LexiconSchema::Integer { .. } => "integer",
		LexiconSchema::String { .. } => "string",
		LexiconSchema::Bytes => "bytes",
		LexiconSchema::CidLink => "cid-link",
		LexiconSchema::Blob => "blob",
		LexiconSchema::Array { .. } => "array",
		LexiconSchema::Ref { .. } => "ref",
		LexiconSchema::Union { .. } => "union",
		LexiconSchema::Unknown { .. } => "unknown",
		LexiconSchema::Space { .. } => "space",
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	/// The todo lexicon with `fields`, each a name and whether it is
	/// required.
	fn todo(fields: &[(&str, ValueSchema, bool)]) -> LexiconDoc {
		let nsid = Nsid::parse("org.beet.beetmania.todo").unwrap();
		let mut set = LexiconSet::default();
		set.insert_collection(
			&nsid,
			"tid",
			&ValueSchema::Struct(StructSchema {
				fields: fields
					.iter()
					.map(|(key, schema, required)| {
						let field = NamedFieldSchema::new(*key, schema.clone());
						match required {
							true => field,
							false => field.optional(),
						}
					})
					.collect(),
				..default()
			}),
		)
		.unwrap();
		set.get(nsid.as_str()).unwrap().clone()
	}

	fn string() -> ValueSchema { ValueSchema::String(default()) }
	fn int(min: Option<i64>) -> ValueSchema {
		ValueSchema::I64(I64Schema::bounded(min, None, None))
	}

	#[crate::test]
	fn allows_what_strands_nothing() {
		let published =
			todo(&[("title", string(), true), ("note", string(), false)]);
		todo(&[
			("title", string(), true),
			("done", ValueSchema::Bool(default()), false),
		])
		.breaks_from(&published)
		.xpect_empty();
	}

	#[crate::test]
	fn refuses_what_strands_a_record() {
		let published = todo(&[
			("title", string(), true),
			("count", int(None), false),
			("note", string(), false),
		]);
		todo(&[
			("count", int(Some(0)), false),
			("note", ValueSchema::Bool(default()), true),
			("due", string(), true),
		])
		.breaks_from(&published)
		.into_iter()
		.map(|found| found.to_string())
		.collect::<Vec<_>>()
		.xpect_eq(vec![
			"`count` raised its minimum to 0".to_string(),
			"`note` made required".to_string(),
			"`note` changed from string to boolean".to_string(),
			"`title` was required and is removed".to_string(),
			"`due` added as required".to_string(),
		]);
	}
}
