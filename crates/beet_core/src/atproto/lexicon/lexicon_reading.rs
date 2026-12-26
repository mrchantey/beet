//! [`LexiconDoc::record_schema`], a published lexicon read back as fields.
use crate::prelude::*;

impl LexiconDoc {
	/// The schema of the record this lexicon's `main` declares: what a
	/// collection another package or app defined holds. A lexicon beet
	/// published answers the fields it was generated from, each group named
	/// by its def, its [`LexiconShape`]s read beside the language. Another's
	/// answers what the language says, a union, an `unknown` and a boolean's
	/// `const` read as any value of their kind, and a least length as the
	/// fewest characters reaching it.
	/// A reference beyond this lexicon stays one, any value to a reader who
	/// holds no such def.
	///
	/// ## Errors
	/// Errors when `main` declares no record.
	pub fn record_schema(&self) -> Result<ValueSchema> {
		let Some(LexiconSchema {
			kind: LexiconKind::Record { record, .. },
			description,
			..
		}) = self.defs.get(Self::MAIN)
		else {
			bevybail!("the lexicon `{}` declares no record", self.id);
		};
		let mut schema = LexiconReading {
			doc: self,
			visiting: Vec::new(),
		}
		.schema(record, None);
		// the collection's own description, where its body has none
		if let ValueSchema::Struct(object) = &mut schema
			&& object.description.is_none()
		{
			object.description = description.clone();
		}
		schema.xok()
	}

	/// The schema of the value the def `name` describes, a record's the
	/// object it is, read as [`record_schema`](Self::record_schema) reads
	/// one and an object named by its def id.
	///
	/// ## Errors
	/// Errors when the lexicon declares no such def, or one describing no
	/// value, ie a space or a method.
	pub fn def_schema(&self, name: &str) -> Result<ValueSchema> {
		let def = DefId::new(&self.id, name)?;
		match self.defs.get(name).map(|def| &def.kind) {
			None => bevybail!("the lexicon `{}` declares no `{name}`", self.id),
			Some(LexiconKind::Record { .. }) => {
				self.record_schema()?.with_name(def.as_str()).xok()
			}
			Some(
				LexiconKind::Space { .. }
				| LexiconKind::Token
				| LexiconKind::Query(_)
				| LexiconKind::Procedure(_)
				| LexiconKind::Subscription(_)
				| LexiconKind::PermissionSet(_),
			) => {
				bevybail!("`{def}` describes no value")
			}
			Some(_) => LexiconReading {
				doc: self,
				visiting: Vec::new(),
			}
			.reference(&format!("#{name}"))
			.xok(),
		}
	}

	/// Each change making the def `name` of this lexicon the shape `fields`
	/// that strands a value stored under it, a record under its `main`, or
	/// writes one its readers refuse ([`ValueSchema::record_breaks_from`]).
	/// One holding no [`LexiconShape`] never said how long a string is, what
	/// an `unknown` holds or that a choice is closed, so saying it now breaks
	/// nothing. `fields` are best read from a lexicon too, each reference to
	/// another's shape then standing as this one's does.
	///
	/// ## Errors
	/// Errors as [`def_schema`](Self::def_schema) does.
	pub fn broken_by(
		&self,
		name: &str,
		fields: &ValueSchema,
	) -> Result<Vec<SchemaChange>> {
		let rule = match self.is_shaped() {
			true => ChangeRule::Stored,
			false => ChangeRule::Unshaped,
		};
		fields.breaks_by(rule, &self.def_schema(name)?).xok()
	}
}

/// One lexicon being read.
struct LexiconReading<'a> {
	doc: &'a LexiconDoc,
	/// The defs being read, so a recursive one is a reference to itself.
	visiting: Vec<&'a str>,
}

/// A number's constraints from what a lexicon and its shape say of it.
macro_rules! constraints {
	($shape:expr, $schema:ident, $constraint:ident, $min:expr, $max:expr, $step:expr) => {{
		let mut schema = $schema::bounded($min, $max, $step);
		for constraint in &mut schema.constraints {
			let (bound, behavior) = match constraint {
				$constraint::Min(min) => {
					(LexiconBound::Minimum, &mut min.behavior)
				}
				$constraint::Max(max) => {
					(LexiconBound::Maximum, &mut max.behavior)
				}
				$constraint::Step(step) => {
					(LexiconBound::Step, &mut step.behavior)
				}
			};
			*behavior = $shape.behavior(bound);
		}
		schema
	}};
}

impl<'a> LexiconReading<'a> {
	/// `schema`, the shape's part read first: what only it says, an object's
	/// own `name` its def's id.
	fn schema(
		&mut self,
		schema: &'a LexiconSchema,
		name: Option<&DefId>,
	) -> ValueSchema {
		let empty = LexiconShape::default();
		let shape = schema.shape.as_deref();
		let value = match shape {
			Some(LexiconShape {
				variants: Some(variants),
				..
			}) => ValueSchema::Enum(EnumSchema {
				variants: variants
					.iter()
					.map(|variant| VariantSchema {
						name: variant.name.clone(),
						payload: variant
							.payload
							.as_ref()
							.map(|payload| self.schema(payload, None)),
					})
					.collect(),
				..default()
			}),
			Some(LexiconShape {
				values: Some(values),
				..
			}) => ValueSchema::Map(MapSchema::uniform(self.schema(values, None))),
			Some(LexiconShape { keyed: true, .. }) => {
				ValueSchema::Map(MapSchema::Keyed)
			}
			Some(LexiconShape {
				items: Some(items), ..
			}) => ValueSchema::Tuple(TupleSchema {
				fields: items
					.iter()
					.map(|item| {
						let schema = self.schema(item, None);
						UnnamedFieldSchema {
							required: !matches!(
								schema,
								ValueSchema::Optional(_)
							),
							description: item.description.clone(),
							schema,
						}
					})
					.collect(),
				..default()
			}),
			Some(LexiconShape {
				described_by: Some(field),
				..
			}) => ValueSchema::at_field(field.clone()),
			Some(LexiconShape { entity: true, .. }) => {
				ValueSchema::Entity(default())
			}
			_ => {
				let shape = shape.unwrap_or(&empty);
				self.kind(schema, shape, name)
			}
		};
		match shape.is_some_and(|shape| shape.nullable) {
			true => ValueSchema::Optional(Box::new(value)),
			false => value,
		}
	}

	/// `schema` by its kind, `shape` adding to what the language says.
	fn kind(
		&mut self,
		schema: &'a LexiconSchema,
		shape: &LexiconShape,
		name: Option<&DefId>,
	) -> ValueSchema {
		match &schema.kind {
			LexiconKind::Object(object) => ValueSchema::Struct(StructSchema {
				name: name.map(|def| def.as_str().into()),
				description: schema.description.clone(),
				allow_additional: !shape.closed,
				fields: self.fields(object, schema.shape.as_deref()),
			}),
			LexiconKind::Null => ValueSchema::Null,
			LexiconKind::Boolean { .. } => ValueSchema::Bool(default()),
			LexiconKind::Integer(integer) if shape.unsigned => {
				// zero bounds nothing an unsigned integer holds
				let unsigned = |value: i64| (value > 0).then_some(value as u64);
				ValueSchema::U64(constraints!(
					shape,
					U64Schema,
					U64Constraint,
					integer.minimum.and_then(unsigned),
					integer.maximum.and_then(|max| u64::try_from(max).ok()),
					shape.step.as_ref().and_then(|step| step.as_u64().ok())
				))
			}
			LexiconKind::Integer(integer) => {
				// the values allowed bound it, which is all a number says
				let allowed =
					|| integer.r#const.iter().chain(&integer.r#enum).copied();
				ValueSchema::I64(constraints!(
					shape,
					I64Schema,
					I64Constraint,
					allowed().min().max(integer.minimum),
					match (allowed().max(), integer.maximum) {
						(Some(allowed), Some(most)) => Some(allowed.min(most)),
						(allowed, most) => allowed.or(most),
					},
					shape.step.as_ref().and_then(|step| step.as_i64().ok())
				))
			}
			LexiconKind::String(string) => Self::string(string, shape),
			LexiconKind::Bytes { max_length, .. } => {
				ValueSchema::Bytes(BytesSchema {
					max_len: *max_length,
				})
			}
			LexiconKind::Blob => ValueSchema::reference(BlobRef::DEF),
			LexiconKind::Array(array) => ValueSchema::List(ListSchema {
				item: Box::new(self.schema(&array.items, None)),
				min_items: array.min_length,
				max_items: array.max_length,
				unique: shape.unique,
			}),
			LexiconKind::Ref { r#ref }
				if r#ref.as_str() == AtprotoValue::FLOAT.as_str() =>
			{
				let float = |bound: &Option<Value>| {
					bound.as_ref().and_then(|bound| bound.as_f64().ok())
				};
				ValueSchema::F64(constraints!(
					shape,
					F64Schema,
					F64Constraint,
					float(&shape.minimum),
					float(&shape.maximum),
					float(&shape.step)
				))
			}
			LexiconKind::Ref { r#ref } => self.reference(r#ref),
			LexiconKind::Record { .. }
			| LexiconKind::CidLink
			| LexiconKind::Union { .. }
			| LexiconKind::Unknown
			| LexiconKind::Token
			| LexiconKind::Space { .. }
			| LexiconKind::Query(_)
			| LexiconKind::Procedure(_)
			| LexiconKind::Subscription(_)
			| LexiconKind::PermissionSet(_) => ValueSchema::Any,
		}
	}

	/// The def `reference` names, read in place where it is this lexicon's,
	/// else the reference itself.
	fn reference(&mut self, reference: &str) -> ValueSchema {
		let (lexicon, name) = reference
			.split_once('#')
			.unwrap_or((reference, LexiconDoc::MAIN));
		let doc = self.doc;
		let own = lexicon.is_empty() || lexicon == doc.id.as_str();
		let def = match own {
			true => DefId::new(&doc.id, name),
			false => DefId::parse(reference),
		};
		let Ok(def) = def else {
			return ValueSchema::Any;
		};
		let Some((name, schema)) = doc.defs.get_key_value(name).filter(|_| own)
		else {
			return ValueSchema::reference(def);
		};
		if self.visiting.contains(&name.as_str()) {
			return ValueSchema::reference(def);
		}
		self.visiting.push(name);
		let schema = self.schema(schema, Some(&def));
		self.visiting.pop();
		schema
	}

	/// An object's fields in the order they were declared.
	fn fields(
		&mut self,
		object: &'a LexiconObject,
		shape: Option<&'a LexiconShape>,
	) -> Vec<NamedFieldSchema> {
		let untyped = shape
			.into_iter()
			.flat_map(|shape| &shape.untyped)
			.map(|(key, schema)| (key, schema, false));
		let mut fields = object
			.properties
			.iter()
			.map(|(key, schema)| (key, schema, object.required.contains(key)))
			.chain(untyped)
			.map(|(key, schema, required)| {
				let mut value = self.schema(schema, None);
				if object.nullable.contains(key) {
					value = ValueSchema::Optional(Box::new(value));
				}
				let shape = schema.shape.as_deref();
				NamedFieldSchema {
					required: required
						|| shape.is_some_and(|shape| shape.required),
					label: shape.and_then(|shape| shape.label.clone()),
					description: schema.description.clone(),
					on_missing: Self::on_missing(schema, &value),
					write: shape.and_then(|shape| shape.write),
					key: key.clone(),
					schema: value,
				}
			})
			.collect::<Vec<_>>();
		let order = shape.map(|shape| shape.order.as_slice());
		fields.sort_by_cached_key(|field| {
			(
				order.and_then(|order| {
					order.iter().position(|key| *key == field.key)
				}),
				field.key.clone(),
			)
		});
		fields
	}

	/// What the field `schema` describes reads where it is absent, a default
	/// equal to its zero read as the zero.
	fn on_missing(
		schema: &LexiconSchema,
		value: &ValueSchema,
	) -> Option<OnMissing> {
		let default = match &schema.kind {
			LexiconKind::Boolean { default, .. } => default.map(Value::Bool),
			LexiconKind::Integer(integer) => integer.default.map(Value::Int),
			LexiconKind::String(string) => {
				string.default.clone().map(Value::Str)
			}
			_ => None,
		};
		let missing = schema
			.shape
			.as_ref()
			.and_then(|shape| shape.missing.as_ref());
		match (default, missing) {
			(Some(default), _) if default == value.default_value() => {
				Some(OnMissing::Zero)
			}
			(Some(default), _) => Some(OnMissing::Default(default)),
			(_, Some(LexiconMissing::Default(default))) => {
				Some(OnMissing::Default(default.clone()))
			}
			(_, Some(LexiconMissing::Zero)) => Some(OnMissing::Zero),
			(_, Some(LexiconMissing::Error)) => Some(OnMissing::Error),
			(None, None) => None,
		}
	}

	/// A string, or the choice its values close.
	fn string(string: &LexiconString, shape: &LexiconShape) -> ValueSchema {
		let choices = match shape.closed {
			true => &string.known_values[..],
			false => match &string.r#const {
				Some(only) => core::slice::from_ref(only),
				None => &string.r#enum[..],
			},
		};
		if !choices.is_empty() {
			return ValueSchema::Enum(EnumSchema {
				variants: choices
					.iter()
					.map(|name| VariantSchema {
						name: name.clone(),
						payload: None,
					})
					.collect(),
				..default()
			});
		}
		// another's least counts bytes or graphemes, no string of fewer
		// characters reaching either
		let fewest = || {
			let bytes = string.min_length.map(|bytes| bytes.div_ceil(4));
			bytes.max(string.min_graphemes)
		};
		let least = shape.min_chars.or_else(fewest).map(|value| {
			StringConstraint::MinLength {
				value,
				behavior: shape.behavior(LexiconBound::MinChars),
			}
		});
		let limit = TextLimit {
			// beet's own says the same of its characters
			graphemes: string
				.max_graphemes
				.filter(|_| shape.max_chars.is_none())
				.unwrap_or(usize::MAX),
			bytes: string.max_length.unwrap_or(usize::MAX),
			..default()
		};
		let limit = (limit != TextLimit::UNLIMITED)
			.then_some(StringConstraint::Limit(limit));
		let most = shape.max_chars.map(|value| StringConstraint::MaxLength {
			value,
			behavior: shape.behavior(LexiconBound::MaxChars),
		});
		let email = shape.email.then_some(StringConstraint::Email);
		let format = string
			.format
			.as_deref()
			.and_then(StringFormat::from_name)
			.map(StringConstraint::Format);
		ValueSchema::String(StringSchema {
			sensitive: shape.sensitive,
			multiline: shape.multiline,
			constraints: [least, most, limit, email, format]
				.into_iter()
				.flatten()
				.collect(),
		})
	}
}

impl LexiconShape {
	/// What `bound` does with a value beyond it.
	fn behavior(&self, bound: LexiconBound) -> ConstraintBehavior {
		match self.adjusts.contains(&bound) {
			true => ConstraintBehavior::Mutate,
			false => ConstraintBehavior::Error,
		}
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	const LOGO: Nsid = nsid!("com.example.logo");

	fn field(key: &str, schema: ValueSchema) -> NamedFieldSchema {
		NamedFieldSchema::new(key, schema)
	}
	fn object(fields: Vec<NamedFieldSchema>) -> ValueSchema {
		ValueSchema::Struct(StructSchema {
			fields,
			..default()
		})
	}
	fn string() -> ValueSchema { ValueSchema::String(default()) }
	fn list(item: ValueSchema) -> ValueSchema {
		ValueSchema::List(ListSchema {
			item: Box::new(item),
			..default()
		})
	}
	fn choice(variants: Vec<(&str, Option<ValueSchema>)>) -> ValueSchema {
		ValueSchema::Enum(EnumSchema {
			variants: variants
				.into_iter()
				.map(|(name, payload)| VariantSchema {
					name: name.into(),
					payload,
				})
				.collect(),
			..default()
		})
	}
	fn lexicon(fields: &ValueSchema) -> LexiconDoc {
		let mut set = LexiconSet::default();
		set.insert_collection(&LOGO, "tid", fields).unwrap();
		set.get(LOGO.as_str()).unwrap().clone()
	}
	/// `fields` published, through json, and read back, no group named.
	fn read_back(fields: &ValueSchema) -> ValueSchema {
		let json = Value::from_serde(&lexicon(fields))
			.unwrap()
			.to_json_string();
		let mut read = Value::parse_json(&json)
			.unwrap()
			.into_serde::<LexiconDoc>()
			.unwrap()
			.record_schema()
			.unwrap();
		unname(&mut read);
		read
	}
	fn unname(schema: &mut ValueSchema) {
		match schema {
			ValueSchema::Struct(schema) => {
				schema.name = None;
				for field in &mut schema.fields {
					unname(&mut field.schema);
				}
			}
			ValueSchema::Optional(inner) => unname(inner),
			ValueSchema::List(list) => unname(&mut list.item),
			ValueSchema::Map(MapSchema::Uniform { value }) => unname(value),
			ValueSchema::Tuple(tuple) => {
				for field in &mut tuple.fields {
					unname(&mut field.schema);
				}
			}
			ValueSchema::Enum(schema) => {
				for variant in &mut schema.variants {
					if let Some(payload) = &mut variant.payload {
						unname(payload);
					}
				}
			}
			_ => {}
		}
	}

	/// Every kind of field reads back as it was published, in its order,
	/// whether or not a lexicon type describes it.
	#[crate::test]
	fn reads_back_what_was_published() {
		let adjusting = ValueSchema::F64(F64Schema {
			constraints: vec![
				F64Constraint::Min(F64Min::new(0.5)),
				F64Constraint::Max(F64Max {
					value: 2.,
					behavior: ConstraintBehavior::Mutate,
				}),
				F64Constraint::Step(F64Step::new(0.25)),
			],
		});
		let text = StringSchema::default()
			.multiline()
			.with(StringConstraint::MinLength {
				value: 1,
				behavior: ConstraintBehavior::Error,
			})
			.with(StringConstraint::MaxLength {
				value: 80,
				behavior: ConstraintBehavior::Mutate,
			});
		let reach = choice(vec![
			("Fill", None),
			("Set", Some(object(vec![field("width", adjusting.clone())]))),
		]);
		let fields = vec![
			field("title", ValueSchema::String(text))
				.with_label("Title")
				.with_description("What it is called."),
			field(
				"email",
				ValueSchema::String(
					StringSchema::default()
						.sensitive()
						.with(StringConstraint::Email),
				),
			)
			.optional(),
			field(
				"made",
				ValueSchema::String(
					StringSchema::default()
						.with(StringConstraint::Format(StringFormat::Datetime)),
				),
			),
			field(
				"count",
				ValueSchema::I64(I64Schema::bounded(
					Some(-5),
					Some(5),
					Some(5),
				)),
			)
			.with_write(WritePolicy::default())
			.with_on_missing(OnMissing::Default(value!(5))),
			field("byte", ValueSchema::of::<u8>())
				.with_on_missing(OnMissing::Zero),
			field("done", ValueSchema::Bool(default()))
				.with_on_missing(OnMissing::Default(value!(true)))
				.optional(),
			field("scale", adjusting.clone())
				.with_on_missing(OnMissing::Default(Value::Float(1.5))),
			field("tone", choice(vec![("Light", None), ("Dark", None)]))
				.with_on_missing(OnMissing::Default(value!("Dark"))),
			field("reach", reach.clone())
				.with_on_missing(OnMissing::Default(value!("Fill"))),
			field("shape", choice(vec![("Circle", Some(adjusting.clone()))]))
				.with_on_missing(OnMissing::Error),
			field(
				"framing",
				object(vec![
					field("depth", object(vec![field("z", adjusting)])),
					field("align", string()),
				]),
			)
			.with_on_missing(OnMissing::Zero),
			field(
				"tags",
				ValueSchema::List(ListSchema {
					item: Box::new(string()),
					min_items: Some(1),
					max_items: Some(4),
					unique: true,
				}),
			),
			field("stops", list(object(vec![field("at", string())]))),
			field("grid", list(list(ValueSchema::Bool(default())))),
			field("holes", list(ValueSchema::Optional(Box::new(string())))),
			field("note", ValueSchema::Optional(Box::new(string()))),
			field(
				"pair",
				ValueSchema::Optional(Box::new(ValueSchema::Tuple(
					TupleSchema {
						fields: vec![
							UnnamedFieldSchema {
								required: true,
								description: None,
								schema: string(),
							},
							UnnamedFieldSchema {
								required: false,
								description: None,
								schema: ValueSchema::Optional(Box::new(reach)),
							},
						],
						..default()
					},
				))),
			),
			field(
				"sizes",
				ValueSchema::Map(MapSchema::uniform(object(vec![field(
					"width",
					string(),
				)]))),
			),
			field("parts", ValueSchema::Map(MapSchema::Keyed)),
			field("described", ValueSchema::at_field("title")),
			field("anything", ValueSchema::Any),
			field("owner", ValueSchema::Entity(default())),
			field("mark", ValueSchema::reference(BlobRef::DEF)),
			field("post", ValueSchema::reference(StrongRef::DEF)),
			field(
				"theme",
				ValueSchema::Ref(SchemaRef::Def(def_id!("org.beet.ui#theme"))),
			),
			field("raw", ValueSchema::Bytes(BytesSchema { max_len: Some(9) })),
			// a name no def may take
			field("größe", object(vec![field("width", string())])),
			field("main", object(vec![field("width", string())])),
		];
		let fields = object(fields);
		read_back(&fields).xpect_eq(fields);
	}

	/// A schema read back is published as it was, its groups keeping their
	/// defs, a recursive one included.
	#[crate::test]
	fn publishes_what_it_read() {
		#[derive(Reflect)]
		struct Branch {
			name: String,
			leaves: Vec<Leaf>,
			branches: Vec<Branch>,
		}
		#[derive(Reflect)]
		struct Leaf {
			size: Option<f64>,
		}
		let doc = lexicon(&object(vec![
			field("framing", object(vec![field("align", string())])),
			field("tree", ValueSchema::of::<Branch>()),
		]));
		lexicon(&doc.record_schema().unwrap()).xpect_eq(doc);
	}

	/// Another's lexicon reads as what the language says.
	#[crate::test]
	fn reads_a_strangers_lexicon() {
		let doc = value!({
			"lexicon": 1,
			"id": "com.example.logo",
			"defs": {
				"main": { "type": "record", "key": "tid", "record": {
					"type": "object",
					"required": ["title"],
					"nullable": ["kind"],
					"properties": {
						"title": { "type": "string", "maxLength": 300, "maxGraphemes": 30 },
						"kind": { "type": "string", "enum": ["a", "b"] },
						"open": { "type": "string", "knownValues": ["a", "b"] },
						"size": { "type": "ref", "ref": "#size" },
						"any": { "type": "union", "refs": ["#size"] }
					}
				} },
				"size": { "type": "object", "properties": {
					"width": { "type": "integer", "minimum": 1, "default": 2 }
				} }
			}
		})
		.into_serde::<LexiconDoc>()
		.unwrap();
		let open = |name: Option<&str>, fields| {
			ValueSchema::Struct(StructSchema {
				name: name.map(SmolStr::from),
				allow_additional: true,
				fields,
				..default()
			})
		};
		doc.record_schema().unwrap().xpect_eq(open(None, vec![
			field("any", ValueSchema::Any).optional(),
			field(
				"kind",
				ValueSchema::Optional(Box::new(choice(vec![
					("a", None),
					("b", None),
				]))),
			)
			.optional(),
			field("open", string()).optional(),
			field(
				"size",
				open(Some("com.example.logo#size"), vec![
					field(
						"width",
						ValueSchema::I64(I64Schema::bounded(
							Some(1),
							None,
							None,
						)),
					)
					.with_on_missing(OnMissing::Default(value!(2)))
					.optional(),
				]),
			)
			.optional(),
			field(
				"title",
				ValueSchema::String(
					StringSchema::default()
						.with(StringConstraint::Limit(TextLimit::new(30, 300))),
				),
			),
		]));
	}

	/// The changes from the lexicon last published that strand its records,
	/// one with no shape never having said what it left out.
	#[crate::test]
	fn compares_with_a_published_lexicon() {
		let breaks = |before: &str, after: Vec<NamedFieldSchema>| {
			let mut doc = lexicon(&object(Vec::new()));
			let LexiconKind::Record { record, .. } =
				&mut doc.defs.get_mut("main").unwrap().kind
			else {
				unreachable!()
			};
			**record = Value::parse_json(before)
				.unwrap()
				.into_serde::<LexiconSchema>()
				.unwrap();
			doc.broken_by(LexiconDoc::MAIN, &object(after))
				.unwrap()
				.into_iter()
				.map(|change| change.to_string())
				.collect::<Vec<_>>()
		};
		let published = r##"{
			"type": "object",
			"required": ["title", "count"],
			"nullable": ["note"],
			"properties": {
				"title": { "type": "string" },
				"count": { "type": "integer", "minimum": 0 },
				"note": { "type": "string" },
				"framing": { "type": "unknown" }
			}
		}"##;
		let short = ValueSchema::String(StringSchema::default().with(
			StringConstraint::MaxLength {
				value: 9,
				behavior: ConstraintBehavior::Error,
			},
		));
		let note = || field("note", ValueSchema::Optional(Box::new(string())));
		let framing =
			|| field("framing", object(vec![field("align", string())]));
		breaks(published, vec![
			field("title", short),
			field("count", ValueSchema::of::<u64>()),
			note(),
			framing().optional(),
			field("tone", string()).optional(),
		])
		.xpect_empty();
		breaks(published, vec![
			field("count", ValueSchema::of::<bool>()),
			note(),
			framing(),
		])
		.xpect_eq(vec![
			"`count` changed from an integer to a boolean".to_string(),
			"`framing` made required".to_string(),
			"`title` was required and is removed".to_string(),
		]);
	}

	/// Another's lexicon is read for all it says, one of a method for the
	/// shapes beside it, and is written back as it was.
	#[crate::test]
	async fn reads_the_whole_language() {
		let json = r##"{
			"lexicon": 1,
			"id": "com.example.search",
			"defs": {
				"main": {
					"type": "query",
					"description": "Search.",
					"parameters": { "type": "params", "properties": {} }
				},
				"hit": {
					"type": "object",
					"required": ["name"],
					"properties": {
						"name": { "type": "string", "minLength": 2, "maxLength": 640, "maxGraphemes": 4 },
						"site": { "type": "string", "format": "uri" },
						"kind": { "type": "string", "const": "hit" },
						"size": { "type": "integer", "enum": [2, 4], "maximum": 9 },
						"seal": { "type": "bytes", "minLength": 2 },
						"shown": { "type": "boolean", "const": true }
					}
				}
			}
		}"##;
		let json = Value::parse_json(json).unwrap();
		let doc = json.clone().into_serde::<LexiconDoc>().unwrap();
		Value::from_serde(&doc).unwrap().xpect_eq(json);
		doc.def_schema(LexiconDoc::MAIN).unwrap_err();
		let hit = doc.def_schema("hit").unwrap();
		let mut set = LexiconSet::default();
		set.insert_doc(doc).unwrap();
		for (valid, value) in [
			(
				true,
				value!({ "name": "beet" , "site": "https://example.com", "kind": "hit", "size": 4 }),
			),
			// four graphemes of more characters
			(true, value!({ "name": "e\u{301}e\u{301}e\u{301}e\u{301}" })),
			(false, value!({ "name": "beets" })),
			(false, value!({ "name": "beet", "site": "example" })),
			(false, value!({ "name": "beet", "kind": "miss" })),
			(false, value!({ "name": "beet", "size": 1 })),
		] {
			set.validate("com.example.search#hit", &value)
				.is_ok()
				.xpect_eq(valid);
			hit.validate(&mut value.clone())
				.await
				.is_empty()
				.xpect_eq(valid);
		}
		// what no field can say is still what a reader refuses
		for value in [
			value!({ "name": "b" }),
			value!({ "name": "beet", "size": 3 }),
			value!({ "name": "beet", "shown": false }),
			value!({ "name": "beet", "seal": { "$bytes": "AA" } }),
		] {
			set.validate("com.example.search#hit", &value).unwrap_err();
		}
	}
}
