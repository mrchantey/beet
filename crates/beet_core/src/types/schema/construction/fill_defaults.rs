//! [`ValueSchema::fill_defaults_in`]: completing a value from its schema's
//! defaults, the step a use's props and a request's params share.
use crate::prelude::*;

/// Bound on [`ValueSchema::Ref`] hops while filling, so a recursive schema
/// stops with its data.
const MAX_HOPS: usize = 32;

impl ValueSchema {
	/// Fill every absent field of `value` at every depth it reaches with its
	/// default, recording each path filled in `filled`: an
	/// [`OnMissing::Default`] its value, an [`OnMissing::Zero`] its kind's
	/// zero, a group the empty object its own fields then fill. A required
	/// field is left absent, for its use to pass.
	pub fn fill_defaults_in(
		&self,
		resolver: SchemaResolver<'_>,
		value: &mut Value,
		filled: &mut Vec<FieldPath>,
	) {
		Fill {
			resolver,
			filled,
			required: false,
		}
		.fill(self, value, &mut FieldPath::default(), 0);
	}

	/// [`fill_defaults_in`](Self::fill_defaults_in), each required field
	/// filled too, from its default or else its zero: the value a document
	/// reads when no use passes one.
	pub fn fill_all_in(
		&self,
		resolver: SchemaResolver<'_>,
		value: &mut Value,
		filled: &mut Vec<FieldPath>,
	) {
		Fill {
			resolver,
			filled,
			required: true,
		}
		.fill(self, value, &mut FieldPath::default(), 0);
	}
}

/// One fill of a value against its schema.
struct Fill<'a, 'r> {
	resolver: SchemaResolver<'r>,
	filled: &'a mut Vec<FieldPath>,
	/// Whether a required field fills too.
	required: bool,
}

impl Fill<'_, '_> {
	fn fill(
		&mut self,
		schema: &ValueSchema,
		value: &mut Value,
		path: &mut FieldPath,
		hops: usize,
	) {
		match (schema, value) {
			(ValueSchema::Optional(inner), value) => {
				self.fill(inner, value, path, hops)
			}
			(ValueSchema::Ref(schema_ref), value) if hops < MAX_HOPS => {
				if let SchemaLookup::Found(schema) =
					self.resolver.lookup(schema_ref)
				{
					self.fill(schema, value, path, hops + 1);
				}
			}
			(ValueSchema::Struct(schema), Value::Map(map)) => {
				for field in &schema.fields {
					path.push(FieldSegment::key(field.key.clone()));
					if !map.contains(&field.key)
						&& let Some(default) = self.default_of(field)
					{
						map.insert(field.key.clone(), default);
						self.filled.push(path.clone());
					}
					if let Some(child) = map.0.get_mut(field.key.as_str()) {
						self.fill(&field.schema, child, path, hops);
					}
					path.pop();
				}
			}
			(ValueSchema::List(list), Value::List(items)) => {
				for (index, item) in items.iter_mut().enumerate() {
					path.push(FieldSegment::index(index));
					self.fill(&list.item, item, path, hops);
					path.pop();
				}
			}
			(
				ValueSchema::Map(MapSchema::Uniform { value: schema }),
				Value::Map(map),
			) => {
				for (key, item) in map.0.iter_mut() {
					path.push(FieldSegment::key(key.clone()));
					self.fill(schema, item, path, hops);
					path.pop();
				}
			}
			(ValueSchema::Enum(schema), Value::Map(map)) if map.len() == 1 => {
				let Some((name, payload)) = map.0.iter_mut().next() else {
					return;
				};
				if let Some(schema) = schema
					.variants
					.iter()
					.find(|variant| &variant.name == name)
					.and_then(|variant| variant.payload.as_ref())
				{
					path.push(FieldSegment::key(name.clone()));
					self.fill(schema, payload, path, hops);
					path.pop();
				}
			}
			_ => {}
		}
	}

	/// The value an absent `field` fills with, a group's the empty object
	/// its fields then fill, `None` for a field left absent.
	fn default_of(&self, field: &NamedFieldSchema) -> Option<Value> {
		let zero = || match field.schema.resolve(self.resolver) {
			Ok(ValueSchema::Struct(_)) => Value::map(),
			_ => field.schema.default_value_in(self.resolver),
		};
		match (&field.on_missing, field.required) {
			(_, true) if !self.required => None,
			(Some(OnMissing::Default(default)), _) => Some(default.clone()),
			(Some(OnMissing::Zero), _) | (_, true) => Some(zero()),
			_ => None,
		}
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	/// `{ title: string, stem: { at: f64 = 0.5 }, tags: [string] }`, `title`
	/// required.
	fn card() -> ValueSchema {
		ValueSchema::Struct(StructSchema {
			name: None,
			description: None,
			allow_additional: false,
			fields: vec![
				NamedFieldSchema::new("title", ValueSchema::String(default())),
				NamedFieldSchema::new(
					"stem",
					ValueSchema::Struct(StructSchema {
						name: None,
						description: None,
						allow_additional: false,
						fields: vec![
							NamedFieldSchema::new(
								"at",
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
		})
	}

	/// A group fills from its own fields' defaults, a list from its zero,
	/// and a required field is left for its use.
	#[crate::test]
	fn fills_all_but_the_required() {
		let mut value = Value::map();
		let mut filled = Vec::new();
		card().fill_defaults_in(
			SchemaResolver::default(),
			&mut value,
			&mut filled,
		);
		value.xpect_eq(value!({ "stem": { "at": 0.5 }, "tags": [] }));
		filled.len().xpect_eq(3);
	}

	/// A value no use passes fills its required fields with their zeros.
	#[crate::test]
	fn fills_the_required_where_nothing_passes() {
		let mut value = Value::map();
		card().fill_all_in(SchemaResolver::default(), &mut value, &mut vec![]);
		value.xpect_eq(
			value!({ "title": "", "stem": { "at": 0.5 }, "tags": [] }),
		);
	}
}
