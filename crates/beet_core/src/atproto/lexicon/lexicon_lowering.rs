//! [`Lowering`], a [`ValueSchema`] written as a lexicon's defs.
use crate::prelude::*;
use heck::ToLowerCamelCase;
use heck::ToUpperCamelCase;

/// One def being lowered: the set it declares each struct it reaches into.
pub(super) struct Lowering<'a> {
	set: &'a mut LexiconSet,
	/// Where the def itself stands.
	root: Place,
	/// The defs being lowered, so a recursive one refers to itself.
	visiting: Vec<SmolStr>,
	/// The field of this def each was declared for, to name the two that
	/// share one.
	declared: BTreeMap<SmolStr, String>,
}

/// Where a schema stands: the lexicon its groups join and the name one of
/// them takes there, the path to it from the def holding it.
#[derive(Clone)]
struct Place {
	lexicon: Nsid,
	/// In camel case, ie `beetsReachOwn`, empty at a record's root.
	name: String,
	/// The fields to it as they are written, ie `beets.reach.Own`.
	path: String,
}

impl Place {
	/// The part `key` names of what stands here.
	fn part(&self, key: &str) -> Self {
		Self {
			lexicon: self.lexicon.clone(),
			name: match self.name.is_empty() {
				true => key.to_lower_camel_case(),
				false => format!("{}{}", self.name, key.to_upper_camel_case()),
			},
			path: match self.path.is_empty() {
				true => key.into(),
				false => format!("{}.{key}", self.path),
			},
		}
	}
}

/// A schema lowered.
struct Lowered {
	schema: LexiconSchema,
	/// Whether it may hold null, which its holder says of it.
	nullable: bool,
	/// Whether a lexicon type describes every value it holds. One that is
	/// not is only ever written within a [`LexiconShape`].
	sayable: bool,
}

impl Lowered {
	fn sayable(schema: impl Into<LexiconSchema>) -> Self {
		Self {
			schema: schema.into(),
			nullable: false,
			sayable: true,
		}
	}

	fn unsayable(schema: impl Into<LexiconSchema>) -> Self {
		Self {
			sayable: false,
			..Self::sayable(schema)
		}
	}

	/// What it adds to the lexicon language.
	fn shaped(mut self, shape: LexiconShape) -> Self {
		if shape != default() {
			self.schema.shape = Some(Box::new(shape));
		}
		self
	}

	/// The schema where no object says whether it may be null, so it does.
	fn nested(mut self) -> LexiconSchema {
		if self.nullable {
			self.schema.shape_mut().nullable = true;
		}
		self.schema
	}
}

/// The least, greatest and step constraints of a number, each with whether it
/// adjusts a value rather than refusing it, the last of a kind winning as
/// [`NumberBounds::of`] reads them.
macro_rules! bounds {
	($schema:expr, $constraint:ident, $shape:expr) => {{
		let mut bounds = (None, None, None);
		for constraint in &$schema.constraints {
			let (bound, behavior) = match constraint {
				$constraint::Min(min) => {
					bounds.0 = Some(min.value);
					(LexiconBound::Minimum, min.behavior)
				}
				$constraint::Max(max) => {
					bounds.1 = Some(max.value);
					(LexiconBound::Maximum, max.behavior)
				}
				$constraint::Step(step) => {
					bounds.2 = Some(step.value);
					(LexiconBound::Step, step.behavior)
				}
			};
			$shape.set_adjusts(bound, behavior);
		}
		bounds
	}};
}

impl<'a> Lowering<'a> {
	pub(super) fn new(set: &'a mut LexiconSet, def: &DefId) -> Self {
		Self {
			set,
			root: Self::place(def),
			visiting: Vec::new(),
			declared: default(),
		}
	}

	/// Where the parts of `def` stand.
	fn place(def: &DefId) -> Place {
		Place {
			lexicon: def.lexicon(),
			name: match def.name() {
				LexiconDoc::MAIN => String::new(),
				name => name.into(),
			},
			path: String::new(),
		}
	}

	/// The object a record holding `schema` is, its description the record's.
	pub(super) fn record(
		&mut self,
		schema: &StructSchema,
	) -> Result<LexiconSchema> {
		let root = self.root.clone();
		LexiconSchema {
			description: None,
			..self.object(schema, &root)?
		}
		.xok()
	}

	/// The def `schema` is declared as, never a `ref`, `union` or
	/// `unknown`, which a named def may not be: a struct is an object, a map
	/// an object declaring no property, a protocol reference the def it
	/// names written in place.
	pub(super) fn def(
		&mut self,
		schema: &ValueSchema,
	) -> Result<LexiconSchema> {
		let root = self.root.clone();
		match schema {
			ValueSchema::Struct(schema) => return self.object(schema, &root),
			ValueSchema::Ref(SchemaRef::Def(def)) if *def == StrongRef::DEF => {
				return self.def(&StrongRef::wire_schema());
			}
			_ => {}
		}
		let lowered = self.value(schema, &root)?;
		let sayable = lowered.sayable;
		let mut def = lowered.nested();
		match &def.kind {
			LexiconKind::Ref { r#ref } => bevybail!(
				"it refers to `{ref}`, and a def may not be a reference"
			),
			// any object, what the language has for a def of no one shape
			LexiconKind::Unknown if sayable || *schema == ValueSchema::Any => {
				def.kind = LexiconKind::Object(default());
			}
			_ if sayable => {}
			_ => bevybail!(
				"no lexicon type describes every value of {schema}, which a \
				 def must: a field may hold one, ie a struct with one field"
			),
		}
		if def.description.is_none() {
			def.description = schema.description().cloned();
		}
		def.xok()
	}

	/// The schema of a value described by `schema`, standing at `place`.
	fn value(
		&mut self,
		schema: &ValueSchema,
		place: &Place,
	) -> Result<Lowered> {
		match schema {
			ValueSchema::Optional(inner) => Lowered {
				nullable: true,
				..self.value(inner, place)?
			},
			// `unknown` is any object, and this may be no object
			ValueSchema::Any => Lowered::unsayable(LexiconKind::Unknown),
			ValueSchema::Null => Lowered::unsayable(LexiconKind::Null),
			ValueSchema::Bool(_) => Lowered::sayable(LexiconKind::Boolean {
				default: None,
				r#const: None,
			}),
			ValueSchema::I64(schema) => {
				let mut shape = LexiconShape::default();
				let (minimum, maximum, step) =
					bounds!(schema, I64Constraint, shape);
				shape.step = step.map(Value::Int);
				Lowered::sayable(LexiconKind::Integer(LexiconInteger {
					minimum,
					maximum,
					..default()
				}))
				.shaped(shape)
			}
			ValueSchema::U64(schema) => {
				let mut shape = LexiconShape {
					unsigned: true,
					..default()
				};
				let (minimum, maximum, step) =
					bounds!(schema, U64Constraint, shape);
				// a bound past `i64` bounds nothing the data model holds
				let signed = |value: u64| i64::try_from(value).ok();
				shape.step = step.and_then(signed).map(Value::Int);
				Lowered::sayable(LexiconKind::Integer(LexiconInteger {
					minimum: minimum.and_then(signed).or(Some(0)),
					maximum: maximum.and_then(signed),
					..default()
				}))
				.shaped(shape)
			}
			// the data model has no float, so one crosses as its own def
			ValueSchema::F64(schema) => {
				let mut shape = LexiconShape::default();
				let (minimum, maximum, step) =
					bounds!(schema, F64Constraint, shape);
				shape.minimum = minimum.map(Value::Float);
				shape.maximum = maximum.map(Value::Float);
				shape.step = step.map(Value::Float);
				Lowered::sayable(LexiconSchema::reference(
					AtprotoValue::FLOAT.as_str(),
				))
				.shaped(shape)
			}
			ValueSchema::String(schema) => Self::string(schema),
			ValueSchema::Bytes(schema) => {
				Lowered::sayable(LexiconKind::Bytes {
					min_length: None,
					max_length: schema.max_len,
				})
			}
			// an entity reference crosses as its target's key
			ValueSchema::Entity(_) => Lowered::sayable(
				LexiconSchema::string_format(None),
			)
			.shaped(LexiconShape {
				entity: true,
				..default()
			}),
			ValueSchema::Struct(schema) => self.group(schema, place)?,
			ValueSchema::List(list) => self.list(list, place)?,
			ValueSchema::Map(MapSchema::Uniform { value }) => {
				let values = self.value(value, &place.part("value"))?.nested();
				Lowered::sayable(LexiconKind::Unknown).shaped(LexiconShape {
					values: Some(Box::new(values)),
					..default()
				})
			}
			ValueSchema::Map(MapSchema::Keyed) => {
				Lowered::sayable(LexiconKind::Unknown).shaped(LexiconShape {
					keyed: true,
					..default()
				})
			}
			ValueSchema::Enum(schema) => self.choice(schema, place)?,
			ValueSchema::Tuple(schema) => {
				let items = schema
					.fields
					.iter()
					.enumerate()
					.map(|(i, field)| {
						let mut item = self
							.value(
								&field.schema,
								&place.part(&format!("item {i}")),
							)?
							.nested();
						item.description = field.description.clone();
						item.xok()
					})
					.collect::<Result<Vec<_>>>()?;
				Lowered::unsayable(LexiconKind::Unknown).shaped(LexiconShape {
					items: Some(items),
					..default()
				})
			}
			ValueSchema::Ref(reference) => match reference {
				SchemaRef::Def(def) if *def == BlobRef::DEF => {
					Lowered::sayable(LexiconKind::Blob)
				}
				SchemaRef::Def(def) => {
					Lowered::sayable(LexiconSchema::reference(def.as_str()))
				}
				SchemaRef::AtField(field) => Lowered::unsayable(
					LexiconKind::Unknown,
				)
				.shaped(LexiconShape {
					described_by: Some(field.clone()),
					..default()
				}),
				SchemaRef::Document(path) => bevybail!(
					"it takes the fields of `{path}`, which were not read \
					 into it"
				),
			},
		}
		.xok()
	}

	/// A string, its bounds counted in characters where the language counts
	/// bytes or graphemes, neither ever refusing what a count of characters
	/// takes.
	fn string(schema: &StringSchema) -> Lowered {
		let mut shape = LexiconShape {
			sensitive: schema.sensitive,
			multiline: schema.multiline,
			..default()
		};
		let mut string = LexiconString {
			format: schema.format().map(|format| format.as_str().into()),
			..default()
		};
		for constraint in &schema.constraints {
			match constraint {
				StringConstraint::MinLength { value, behavior } => {
					string.min_length = Some(*value);
					shape.min_chars = Some(*value);
					shape.set_adjusts(LexiconBound::MinChars, *behavior);
				}
				StringConstraint::MaxLength { value, behavior } => {
					string.max_graphemes = Some(*value);
					shape.max_chars = Some(*value);
					shape.set_adjusts(LexiconBound::MaxChars, *behavior);
				}
				StringConstraint::MaxGraphemes(most) => {
					string.max_graphemes = Some(*most);
				}
				StringConstraint::MaxBytes(most) => {
					string.max_length = Some(*most);
				}
				StringConstraint::Email => shape.email = true,
				StringConstraint::Format(_) => {}
			}
		}
		Lowered::sayable(LexiconKind::String(string)).shaped(shape)
	}

	/// A list, which no lexicon type is where an item may be null, is a list
	/// itself or has no type of its own.
	fn list(&mut self, list: &ListSchema, place: &Place) -> Result<Lowered> {
		let item = self.value(&list.item, &place.part("item"))?;
		let sayable = item.sayable
			&& !item.nullable
			&& !matches!(item.schema.kind, LexiconKind::Array(_));
		Lowered {
			sayable,
			..Lowered::sayable(LexiconKind::Array(LexiconArray {
				items: Box::new(item.nested()),
				min_length: list.min_items,
				max_length: list.max_items,
			}))
		}
		.shaped(LexiconShape {
			unique: list.unique,
			..default()
		})
		.xok()
	}

	/// A choice: a string where every case is a bare name, any object where
	/// each carries a payload under its name, and no lexicon type where it
	/// has both.
	fn choice(
		&mut self,
		schema: &EnumSchema,
		place: &Place,
	) -> Result<Lowered> {
		let units = schema
			.variants
			.iter()
			.filter(|variant| variant.payload.is_none())
			.count();
		if units == schema.variants.len() {
			return Lowered::sayable(LexiconKind::String(LexiconString {
				known_values: schema
					.variants
					.iter()
					.map(|variant| variant.name.clone())
					.collect(),
				..default()
			}))
			.shaped(LexiconShape {
				closed: true,
				..default()
			})
			.xok();
		}
		let variants = schema
			.variants
			.iter()
			.map(|variant| {
				LexiconVariant {
					name: variant.name.clone(),
					payload: variant
						.payload
						.as_ref()
						.map(|payload| {
							self.value(payload, &place.part(&variant.name))
						})
						.transpose()?
						.map(Lowered::nested),
				}
				.xok()
			})
			.collect::<Result<Vec<_>>>()?;
		Lowered {
			sayable: units == 0,
			..Lowered::sayable(LexiconKind::Unknown)
		}
		.shaped(LexiconShape {
			variants: Some(variants),
			..default()
		})
		.xok()
	}

	/// A reference to the def a struct is declared as, declaring it: by its
	/// name, else by its place. One whose name or place spells no def, ie a
	/// field in another script, is described in place, which no property is.
	fn group(
		&mut self,
		schema: &StructSchema,
		place: &Place,
	) -> Result<Lowered> {
		let def = match &schema.name {
			Some(name) => self.named(name),
			None => Self::local(&place.lexicon, &place.name),
		};
		let Ok(def) = def else {
			return Lowered::unsayable(self.object(schema, place)?).xok();
		};
		let id = SmolStr::from(def.as_str());
		if !self.visiting.contains(&id) {
			self.visiting.push(id.clone());
			let object = self.object(schema, &Place {
				path: place.path.clone(),
				..Self::place(&def)
			})?;
			self.visiting.pop();
			if let Some(existing) = self.set.def(&id)
				&& *existing != object
				&& let Some(other) = self.declared.get(&id)
			{
				bevybail!(
					"`{other}` and `{}` are two shapes that would both be \
					 published as `{id}`: rename one, or offer the document \
					 of one under a name of its own with `<SchemaDef>`",
					place.path
				);
			}
			self.set
				.insert(&def, object)
				.map_err(|err| bevyhow!("`{}`: {err}", place.path))?;
			self.declared.insert(id.clone(), place.path.clone());
		}
		Lowered::sayable(LexiconSchema::reference(id)).xok()
	}

	/// The def a type named `name` lowers to: its own where `name` is a def
	/// id, a reflected type's name, else an authored name's def in this
	/// lexicon, ie `org.beet.site.logo#logoPart`.
	fn named(&self, name: &str) -> Result<DefId> {
		match DefId::parse(name) {
			Ok(def) => def.xok(),
			_ => Self::local(&self.root.lexicon, &name.to_lower_camel_case()),
		}
	}

	/// The def `name` of `lexicon`, never its `main`, which is the record.
	fn local(lexicon: &Nsid, name: &str) -> Result<DefId> {
		DefId::new(lexicon, match name {
			LexiconDoc::MAIN => "mainGroup",
			name => name,
		})
	}

	/// A struct's fields as an object: required unless it may be null or is
	/// read with a default when absent, each no lexicon type describes left
	/// to the shape.
	fn object(
		&mut self,
		schema: &StructSchema,
		place: &Place,
	) -> Result<LexiconSchema> {
		let mut object = LexiconObject::default();
		let mut shape = LexiconShape {
			closed: !schema.allow_additional,
			..default()
		};
		for field in &schema.fields {
			let Lowered {
				schema: mut property,
				nullable,
				sayable,
			} = self
				.value(&field.schema, &place.part(&field.key))
				.map_err(|err| bevyhow!("field `{}`: {err}", field.key))?;
			property.description = field
				.description
				.clone()
				// a group's own is its def's
				.or_else(|| match field.schema.through_optional() {
					ValueSchema::Struct(_) => None,
					schema => schema.description().cloned(),
				});
			if let Some(missing) = &field.on_missing {
				Self::missing(
					&mut property,
					&field.schema,
					missing,
					sayable && !nullable,
				);
			}
			if let Some(label) = &field.label {
				property.shape_mut().label = Some(label.clone());
			}
			if let Some(write) = &field.write {
				property.shape_mut().write = Some(*write);
			}
			let key = field.key.clone();
			shape.order.push(key.clone());
			// one that may be null is never the language's `required`, a
			// writer leaving it out
			if field.required && (nullable || !sayable) {
				property.shape_mut().required = true;
			}
			if !sayable {
				if nullable {
					property.shape_mut().nullable = true;
				}
				shape.untyped.insert(key, property);
				continue;
			}
			if field.required && !nullable {
				object.required.push(key.clone());
			}
			if nullable {
				object.nullable.push(key.clone());
			}
			object.properties.insert(key, property);
		}
		if shape.order.is_sorted() {
			shape.order.clear();
		}
		LexiconSchema {
			description: schema.description.clone(),
			..Lowered::sayable(LexiconKind::Object(object))
				.shaped(shape)
				.schema
		}
		.xok()
	}

	/// Write what `property` reads where it is absent: the language's own
	/// `default` where `plain` and it has one of that type, else the shape's.
	fn missing(
		property: &mut LexiconSchema,
		schema: &ValueSchema,
		missing: &OnMissing,
		plain: bool,
	) {
		let zero;
		let value = match missing {
			OnMissing::Default(value) => Some(value),
			OnMissing::Zero => {
				zero = schema.default_value();
				Some(&zero)
			}
			_ => None,
		};
		match (&mut property.kind, value) {
			(
				LexiconKind::Boolean { default, .. },
				Some(Value::Bool(value)),
			) if plain => {
				*default = Some(*value);
				return;
			}
			(LexiconKind::Integer(integer), Some(value))
				if plain && let Ok(value) = value.as_i64() =>
			{
				integer.default = Some(value);
				return;
			}
			(LexiconKind::String(string), Some(Value::Str(value))) if plain => {
				string.default = Some(value.clone());
				return;
			}
			_ => {}
		}
		property.shape_mut().missing = Some(match missing {
			OnMissing::Zero => LexiconMissing::Zero,
			// a zero its author wrote is the kind's, said in the same words
			OnMissing::Default(value) if *value == schema.default_value() => {
				LexiconMissing::Zero
			}
			OnMissing::Default(value) => LexiconMissing::Default(value.clone()),
			_ => LexiconMissing::Error,
		});
	}
}

impl LexiconShape {
	/// Note that `bound` adjusts a value, where `behavior` does.
	fn set_adjusts(
		&mut self,
		bound: LexiconBound,
		behavior: ConstraintBehavior,
	) {
		if behavior == ConstraintBehavior::Mutate
			&& !self.adjusts.contains(&bound)
		{
			self.adjusts.push(bound);
		}
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	const TODO: Nsid = nsid!("com.example.todo");

	fn object(fields: Vec<(&str, ValueSchema)>) -> ValueSchema {
		ValueSchema::Struct(StructSchema {
			fields: fields
				.into_iter()
				.map(|(key, schema)| NamedFieldSchema::new(key, schema))
				.collect(),
			..default()
		})
	}
	fn string() -> ValueSchema { ValueSchema::String(default()) }
	fn lexicon(fields: &ValueSchema) -> Result<LexiconDoc> {
		let mut set = LexiconSet::default();
		set.insert_collection(&TODO, "tid", fields)?;
		set.get(TODO.as_str()).unwrap().clone().xok()
	}

	/// A group is a def by the path of its field, a step it holds one within
	/// it, and what no lexicon type describes is no property of its object.
	#[crate::test]
	fn names_a_group_by_its_path() {
		let doc = lexicon(&object(vec![
			("title", string()),
			(
				"due_date",
				object(vec![
					("day", object(vec![("name", string())])),
					("anything", ValueSchema::Any),
				]),
			),
		]))
		.unwrap();
		let shape = "org.beet.core#shape";
		Value::from_serde(&doc.defs).unwrap().xpect_eq(value!({
			"main": { "type": "record", "key": "tid", "record": {
				"type": "object",
				"required": ["title", "due_date"],
				"properties": {
					"title": { "type": "string" },
					"due_date": { "type": "ref", "ref": "com.example.todo#dueDate" }
				},
				shape: { "closed": true, "order": ["title", "due_date"] }
			} },
			"dueDate": {
				"type": "object",
				"required": ["day"],
				"properties": {
					"day": { "type": "ref", "ref": "com.example.todo#dueDateDay" }
				},
				shape: {
					"closed": true,
					"order": ["day", "anything"],
					"untyped": { "anything": {
						"type": "unknown", shape: { "required": true }
					} }
				}
			},
			"dueDateDay": {
				"type": "object",
				"required": ["name"],
				"properties": { "name": { "type": "string" } },
				shape: { "closed": true }
			}
		}));
	}

	/// Two shapes that would share a def are refused naming the fields of both,
	/// and one shape reached twice is one def.
	#[crate::test]
	fn refuses_two_shapes_of_one_name() {
		let part = |key: &str| object(vec![(key, string())]);
		lexicon(&object(vec![
			("due_date", part("a")),
			("dueDate", part("b")),
		]))
		.unwrap_err()
		.to_string()
		.xpect_contains("`due_date` and `dueDate` are two shapes")
		.xpect_contains("`com.example.todo#dueDate`");
		let named = |key: &str| {
			let ValueSchema::Struct(schema) = part(key) else {
				unreachable!()
			};
			ValueSchema::Struct(StructSchema {
				name: Some("TodoItem".into()),
				..schema
			})
		};
		lexicon(&object(vec![("one", named("a")), ("two", named("b"))]))
			.unwrap_err()
			.to_string()
			.xpect_contains("`one` and `two` are two shapes")
			.xpect_contains("`com.example.todo#todoItem`");
		lexicon(&object(vec![("one", named("a")), ("two", named("a"))]))
			.unwrap()
			.defs
			.into_keys()
			.collect::<Vec<_>>()
			.xpect_eq(vec!["main", "todoItem"]);
	}

	/// A document not read into the fields has no shape to publish.
	#[crate::test]
	fn refuses_a_document_not_read() {
		lexicon(&object(vec![(
			"item",
			ValueSchema::document(fwd_path!("Item.bsx")),
		)]))
		.unwrap_err()
		.to_string()
		.xpect_contains("field `item`")
		.xpect_contains("Item.bsx");
	}
}
