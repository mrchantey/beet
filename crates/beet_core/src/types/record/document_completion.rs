//! [`DocumentSchema::complete_in`]: the value an instance of a document reads, its
//! props completed against the document's schema.
use crate::prelude::*;

/// An instance's props completed against its target's [`DocumentSchema`].
#[derive(Debug, Clone, PartialEq)]
pub struct Completion {
	/// The whole value the body reads.
	pub value: Value,
	/// Every path a default filled, the root's empty path for an omitted
	/// root, so a reload refills them under the new defaults.
	pub filled: Vec<FieldPath>,
}

impl DocumentSchema {
	/// The value an instance passing `props` reads: an omitted root takes the root's
	/// default, every absent field at every depth takes its default, and the
	/// whole validates against the schema, so a required field the instance did not
	/// pass is refused. Answers the completed value and every path a default
	/// filled.
	///
	/// ## Errors
	/// Errors with every validation failure, each naming its path.
	pub async fn complete_in(
		&self,
		resolver: SchemaResolver<'_>,
		props: Option<Value>,
	) -> Result<Completion, Vec<ValidationError>> {
		let mut completion = self.fill_in(resolver, props);
		match self
			.schema
			.validate_in(resolver, &mut completion.value)
			.await
		{
			errors if errors.is_empty() => completion.xok(),
			errors => Err(errors),
		}
	}

	/// A design of `document`, whose schema this is, `value` or its
	/// defaults where `None`, completed as [`complete_in`](Self::complete_in)
	/// completes props: the value a seed of it lands as and a derivation
	/// draws. `design` names it in a refusal, ie `` `design/red.json` ``. A
	/// key the schema does not declare, ie of a field since removed, is kept
	/// and warned of.
	///
	/// ## Errors
	/// Errors naming `design`, `document` and every field the schema refuses.
	pub async fn complete_design(
		&self,
		resolver: SchemaResolver<'_>,
		design: &impl core::fmt::Display,
		document: &impl core::fmt::Display,
		value: Option<Value>,
	) -> Result<Value> {
		let mut value = self.fill_in(resolver, value).value;
		let found = self.schema.validate_stored_in(resolver, &mut value).await;
		if !found.refused.is_empty() {
			bevybail!(
				"the design {design} is not one of `{document}`: {}",
				found
					.refused
					.iter()
					.map(|error| error.to_string())
					.collect::<Vec<_>>()
					.join(", ")
			);
		}
		for key in &found.undeclared {
			warn!(
				"the design {design} holds `{key}`, which `{document}` does \
				 not declare: remove it, or declare the field again"
			);
		}
		value.xok()
	}

	/// [`complete_in`](Self::complete_in) before it validates: the root and
	/// every absent field defaulted, a required one left for its instance.
	pub fn fill_in(
		&self,
		resolver: SchemaResolver<'_>,
		props: Option<Value>,
	) -> Completion {
		let mut filled = Vec::new();
		let mut value = match props {
			Some(value) => value,
			None => {
				filled.push(FieldPath::default());
				self.root_default(resolver)
			}
		};
		self.schema
			.fill_defaults_in(resolver, &mut value, &mut filled);
		Completion { value, filled }
	}

	/// The value a document no instance passes props to reads: every field its
	/// default, a required one included, else its kind's zero.
	pub fn complete_unused(&self, resolver: SchemaResolver<'_>) -> Value {
		let mut value = self.root_default(resolver);
		self.schema
			.fill_all_in(resolver, &mut value, &mut Vec::new());
		value
	}

	/// Check one instance of the document at `target` passing `props`, each part at
	/// a `bound` path present whatever it holds, since a binding is validated
	/// when it resolves: [`complete_in`](Self::complete_in), its first failure
	/// in the author's words.
	///
	/// ## Errors
	/// Errors naming `target` and what the instance passed that it does not take.
	pub async fn check_instance(
		&self,
		resolver: SchemaResolver<'_>,
		target: &impl core::fmt::Display,
		props: Option<Value>,
		bound: &[FieldPath],
	) -> Result<Completion, String> {
		let mut completion = self.fill_in(resolver, props);
		// a whole binding is the value itself
		if bound.iter().any(|path| path.is_empty()) {
			return completion.xok();
		}
		let mut checked = completion.value.clone();
		let errors = self
			.schema
			.validate_in(resolver, &mut checked)
			.await
			.into_iter()
			.filter(|error| {
				!bound.iter().any(|path| error.path.starts_with(path))
			})
			.collect::<Vec<_>>();
		let Some(first) = errors.first() else {
			if bound.is_empty() {
				completion.value = checked;
			}
			return completion.xok();
		};
		let explained = Self::explain(
			resolver,
			&self.schema,
			&completion.value,
			&mut FieldPath::default(),
			bound,
		);
		Err(match explained {
			Some(explained) => format!("{target} {explained}"),
			None => format!("{target} takes no such value: {first}"),
		})
	}

	/// The first thing `value` holds that `schema` does not take, in the
	/// author's words, `path` where it sits.
	fn explain(
		resolver: SchemaResolver<'_>,
		schema: &ValueSchema,
		value: &Value,
		path: &mut FieldPath,
		bound: &[FieldPath],
	) -> Option<String> {
		if bound.iter().any(|bound| path.starts_with(bound)) {
			return None;
		}
		let subject = || match path.is_empty() {
			true => "its props".to_string(),
			false => format!("`{path}`"),
		};
		match (schema, value) {
			(ValueSchema::Optional(_), Value::Null) => None,
			(ValueSchema::Optional(inner), value) => {
				Self::explain(resolver, inner, value, path, bound)
			}
			(_, Value::Null)
				if !matches!(schema, ValueSchema::Any | ValueSchema::Null) =>
			{
				match path.is_empty() {
					true => Some("takes no null for its props".into()),
					false => Some(format!("takes no null for `{path}`")),
				}
			}
			(ValueSchema::Ref(schema_ref), value) => {
				match resolver.lookup(schema_ref) {
					SchemaLookup::Found(target) => {
						Self::explain(resolver, target, value, path, bound)
					}
					SchemaLookup::Loading => None,
					SchemaLookup::Missing => Some(format!(
						"takes {} as {schema_ref}, which is missing",
						subject()
					)),
					SchemaLookup::Cyclic => Some(format!(
						"takes {} as {schema_ref}, which names itself",
						subject()
					)),
				}
			}
			(ValueSchema::Struct(schema), Value::Map(map)) => {
				let declared = schema
					.fields
					.iter()
					.map(|field| format!("`{}`", field.key))
					.collect::<Vec<_>>();
				if !schema.allow_additional
					&& let Some(key) = map.keys().find(|key| {
						!schema.fields.iter().any(|field| &field.key == *key)
					}) {
					let field = match path.is_empty() {
						true => format!("`{key}`"),
						false => format!("`{path}.{key}`"),
					};
					return Some(format!(
						"takes no field {field}: it declares {}",
						match declared.is_empty() {
							true => "none".to_string(),
							false => declared.join(", "),
						}
					));
				}
				for field in &schema.fields {
					path.push(FieldSegment::key(field.key.clone()));
					let explained = match map.0.get(field.key.as_str()) {
						None if field.required
							&& !bound
								.iter()
								.any(|bound| path.starts_with(bound)) =>
						{
							Some(format!(
								"requires `{path}`, {}",
								field.schema.describe()
							))
						}
						None => None,
						Some(child) => Self::explain(
							resolver,
							&field.schema,
							child,
							path,
							bound,
						),
					};
					path.pop();
					if explained.is_some() {
						return explained;
					}
				}
				None
			}
			(ValueSchema::List(list), Value::List(items)) => {
				for (index, item) in items.iter().enumerate() {
					path.push(FieldSegment::index(index));
					let explained =
						Self::explain(resolver, &list.item, item, path, bound);
					path.pop();
					if explained.is_some() {
						return explained;
					}
				}
				None
			}
			(ValueSchema::Any, _)
			| (ValueSchema::Null, Value::Null)
			| (ValueSchema::Bool(_), Value::Bool(_))
			| (
				ValueSchema::I64(_) | ValueSchema::U64(_),
				Value::Int(_) | Value::Uint(_),
			)
			| (
				ValueSchema::F64(_),
				Value::Int(_) | Value::Uint(_) | Value::Float(_),
			)
			| (
				ValueSchema::String(_) | ValueSchema::Entity(_),
				Value::Str(_),
			)
			| (ValueSchema::Bytes(_), Value::Bytes(_) | Value::List(_))
			| (ValueSchema::Map(_), Value::Map(_))
			| (ValueSchema::Enum(_), Value::Str(_) | Value::Map(_))
			| (ValueSchema::Tuple(_), Value::List(_)) => None,
			(schema, value) => Some(format!(
				"takes {} as {}",
				subject(),
				schema.mismatch(value)
			)),
		}
	}

	/// What an omitted root reads before its fields fill: the root's default,
	/// else the empty object for a struct root its fields then fill, else the
	/// root's zero.
	fn root_default(&self, resolver: SchemaResolver<'_>) -> Value {
		match (&self.default, self.schema.resolve(resolver)) {
			(Some(default), _) => default.clone(),
			(None, Ok(ValueSchema::Struct(_))) => Value::map(),
			_ => self.schema.default_value_in(resolver),
		}
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	/// `{ title: string = "untitled", stem: { height: f64 = 0.5 }, tags: [string] }`
	fn card() -> DocumentSchema {
		DocumentSchema::new(ValueSchema::Struct(StructSchema {
			name: None,
			description: None,
			allow_additional: false,
			fields: vec![
				NamedFieldSchema::new("title", ValueSchema::String(default()))
					.optional()
					.with_on_missing(OnMissing::Default(value!("untitled"))),
				NamedFieldSchema::new(
					"stem",
					ValueSchema::Struct(StructSchema {
						name: None,
						description: None,
						allow_additional: false,
						fields: vec![
							NamedFieldSchema::new(
								"height",
								ValueSchema::F64(default()),
							)
							.optional()
							.with_on_missing(OnMissing::Default(value!(0.5))),
						],
					}),
				)
				.optional()
				.with_on_missing(OnMissing::Zero),
				NamedFieldSchema::new(
					"tags",
					ValueSchema::List(ListSchema {
						item: Box::new(ValueSchema::String(default())),
						..default()
					}),
				)
				.optional()
				.with_on_missing(OnMissing::Zero),
			],
		}))
	}

	/// An omitted root, a partial object and a nested group each complete
	/// from the defaults, every filled path named.
	#[crate::test]
	async fn completes_from_the_defaults() {
		let completion = card()
			.complete_in(SchemaResolver::default(), None)
			.await
			.unwrap();
		completion.value.xpect_eq(value!({
			"title": "untitled",
			"stem": { "height": 0.5 },
			"tags": []
		}));
		completion.filled.len().xpect_eq(5);
		card()
			.complete_in(
				SchemaResolver::default(),
				Some(value!({ "title": "x" })),
			)
			.await
			.unwrap()
			.value
			.xpect_eq(
				value!({ "title": "x", "stem": { "height": 0.5 }, "tags": [] }),
			);
	}

	/// An explicit null is a value, refused where the schema is not nullable,
	/// and a required field an instance does not pass is refused, though a document
	/// with no instance reads its zero.
	#[crate::test]
	async fn refuses_what_the_schema_does_not_take() {
		card()
			.complete_in(SchemaResolver::default(), Some(Value::Null))
			.await
			.unwrap_err()
			.is_empty()
			.xpect_false();
		let strict = DocumentSchema::new(ValueSchema::Struct(StructSchema {
			name: None,
			description: None,
			allow_additional: false,
			fields: vec![NamedFieldSchema::new(
				"title",
				ValueSchema::String(default()),
			)],
		}));
		strict
			.check_instance(SchemaResolver::default(), &"Card.bsx", None, &[])
			.await
			.unwrap_err()
			.xpect_eq("Card.bsx requires `title`, a `string`");
		strict
			.complete_unused(SchemaResolver::default())
			.xpect_eq(value!({ "title": "" }));
	}
}
