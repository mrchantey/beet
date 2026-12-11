//! [`ValueSchema::fill_defaults_in`] and its siblings: completing a value
//! from its schema's defaults, the step an instance's props and a request's params
//! share.
use crate::prelude::*;

/// Bound on [`ValueSchema::Ref`] hops while filling, so a recursive schema
/// stops with its data.
const MAX_HOPS: usize = 32;

impl ValueSchema {
	/// Fill every absent field of `value` at every depth it reaches with its
	/// default, recording each path filled in `filled`: an
	/// [`OnMissing::Default`] its value, an [`OnMissing::Zero`] its kind's
	/// zero, a group the empty object its own fields then fill. A required
	/// field is left absent, for its instance to pass.
	pub fn fill_defaults_in(
		&self,
		resolver: SchemaResolver<'_>,
		value: &mut Value,
		filled: &mut Vec<FieldPath>,
	) {
		Fill {
			resolver,
			filled,
			policy: FillPolicy::Unrequired,
		}
		.fill(self, value, &mut FieldPath::default(), 0);
	}

	/// [`fill_defaults_in`](Self::fill_defaults_in), each required field
	/// filled too, from its default or else its zero: the value a document
	/// reads when no instance passes one.
	pub fn fill_all_in(
		&self,
		resolver: SchemaResolver<'_>,
		value: &mut Value,
		filled: &mut Vec<FieldPath>,
	) {
		Fill {
			resolver,
			filled,
			policy: FillPolicy::All,
		}
		.fill(self, value, &mut FieldPath::default(), 0);
	}

	/// Fill every absent field declaring a default, an
	/// [`OnMissing::Default`] or [`OnMissing::Zero`], required or not, and
	/// leave one declaring none absent: a request's defaults step, whose
	/// required field with no default is the caller's to pass.
	pub fn fill_declared_in(
		&self,
		resolver: SchemaResolver<'_>,
		value: &mut Value,
		filled: &mut Vec<FieldPath>,
	) {
		Fill {
			resolver,
			filled,
			policy: FillPolicy::Declared,
		}
		.fill(self, value, &mut FieldPath::default(), 0);
	}
}

/// Which absent fields a [`Fill`] fills.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FillPolicy {
	/// Every field declaring a default but a required one.
	Unrequired,
	/// Every field declaring a default, and every required one from its zero.
	All,
	/// Every field declaring a default.
	Declared,
}

/// One fill of a value against its schema.
struct Fill<'a, 'r> {
	resolver: SchemaResolver<'r>,
	filled: &'a mut Vec<FieldPath>,
	policy: FillPolicy,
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
		let zero = || field.schema.fill_zero_in(self.resolver);
		match (self.policy, &field.on_missing, field.required) {
			(FillPolicy::Unrequired, _, true) => None,
			(_, Some(OnMissing::Default(default)), _) => Some(default.clone()),
			(_, Some(OnMissing::Zero), _) | (FillPolicy::All, _, true) => {
				Some(zero())
			}
			_ => None,
		}
	}
}

impl ValueSchema {
	/// The value an absent field of this schema fills with from its zero: a
	/// group's the empty object its own fields then fill, else
	/// [`default_value_in`](Self::default_value_in).
	pub fn fill_zero_in(&self, resolver: SchemaResolver<'_>) -> Value {
		match self.resolve(resolver) {
			Ok(ValueSchema::Struct(_)) => Value::map(),
			_ => self.default_value_in(resolver),
		}
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	/// `{ title: string, stem: { height: f64 = 0.5 }, tags: [string] }`, `title`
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
		})
	}

	/// A group fills from its own fields' defaults, a list from its zero,
	/// and a required field is left for its instance.
	#[crate::test]
	fn fills_all_but_the_required() {
		let mut value = Value::map();
		let mut filled = Vec::new();
		card().fill_defaults_in(
			SchemaResolver::default(),
			&mut value,
			&mut filled,
		);
		value.xpect_eq(value!({ "stem": { "height": 0.5 }, "tags": [] }));
		filled.len().xpect_eq(3);
	}

	/// A value no instance passes fills its required fields with their zeros.
	#[crate::test]
	fn fills_the_required_where_nothing_passes() {
		let mut value = Value::map();
		card().fill_all_in(SchemaResolver::default(), &mut value, &mut vec![]);
		value.xpect_eq(
			value!({ "title": "", "stem": { "height": 0.5 }, "tags": [] }),
		);
	}
}
