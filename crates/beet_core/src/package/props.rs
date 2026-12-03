//! [`Props`], a document's input as one root [`ValueSchema`], hoisted from its
//! [`Field`] entities, and the completion every use of it runs.
use crate::prelude::*;
use bevy::ecs::reflect::AppTypeRegistry;
use bevy::reflect::TypeRegistry;

/// `org.beet.core#props`, on scene meta: the document's input, one root
/// [`ValueSchema`] hoisted at compile from its [`Field`] entities, the struct
/// its named top-level fields fold into in declaration order or its one
/// unnamed field's schema. Absent for a document declaring no field, which
/// takes no input.
///
/// A use's props are completed against it ([`complete_in`](Self::complete_in))
/// at compile and at activation: an omitted root takes [`default`](Self::default),
/// every absent field its own default, then the whole validates.
#[derive(
	Debug,
	Default,
	Clone,
	PartialEq,
	Eq,
	Component,
	Reflect,
	LexiconDef,
	Serialize,
	Deserialize,
)]
#[reflect(Component, Default, LexiconDef, Serialize, Deserialize)]
pub struct Props {
	/// The root schema.
	pub schema: ValueSchema,
	/// The value an omitted root takes, an unnamed root field's `default`.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub default: Option<Value>,
	/// What the root is for, an unnamed root field's `description`.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub description: Option<SmolStr>,
}

impl Props {
	/// A document's input of `schema`, with no root default.
	pub fn new(schema: ValueSchema) -> Self {
		Self {
			schema,
			default: None,
			description: None,
		}
	}

	/// The value a use passing `props` reads: an omitted root takes the root's
	/// default, else for a struct root the empty object, every absent field at
	/// every depth takes its default, and the whole validates against the
	/// schema, required fields included. Answers the completed value and every
	/// path a default filled.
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

	/// [`complete_in`](Self::complete_in) before it validates: the root and
	/// every absent field defaulted.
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

	/// Check one use of the document at `target` passing `props`, each part at
	/// a `bound` path present whatever it holds, since a binding is validated
	/// when it resolves: [`complete_in`](Self::complete_in), its first failure
	/// in the author's words.
	///
	/// ## Errors
	/// Errors naming `target` and what the use passed that it does not take.
	pub async fn check_use(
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
		let at = || match path.is_empty() {
			true => "its props".to_string(),
			false => format!("`{path}`"),
		};
		let article =
			|word: &str| match word.starts_with(['a', 'e', 'i', 'o', 'u']) {
				true => "an",
				false => "a",
			};
		let mismatch = |expected: &ValueSchema| {
			let found = value.kind_word();
			Some(format!(
				"takes {} as a `{}`, not {} {found}",
				at(),
				expected.kind_word(),
				article(found)
			))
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
						at()
					)),
					SchemaLookup::Cyclic => Some(format!(
						"takes {} as {schema_ref}, which names itself",
						at()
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
								"requires `{path}`, a `{}`",
								field.schema.kind_word()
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
			(schema, _) => mismatch(schema),
		}
	}

	/// What an omitted root reads before its fields fill: the root's default,
	/// else the empty object for a struct root, else nothing, null.
	fn root_default(&self, resolver: SchemaResolver<'_>) -> Value {
		match (&self.default, self.schema.resolve(resolver)) {
			(Some(default), _) => default.clone(),
			(None, Ok(ValueSchema::Struct(_))) => Value::map(),
			_ => Value::Null,
		}
	}

	/// The value a document with no use reads, nothing passed and no author
	/// to refuse: [`complete_in`](Self::complete_in) from no value, each
	/// required field still absent taking its kind's zero, named in the
	/// answered diagnostics.
	pub async fn complete_unused(
		&self,
		resolver: SchemaResolver<'_>,
	) -> (Value, Vec<SmolStr>) {
		let mut value = self.root_default(resolver);
		let mut filled = Vec::new();
		self.schema
			.fill_defaults_in(resolver, &mut value, &mut filled);
		let mut zeroed = Vec::new();
		self.schema.fill_zeros_in(
			resolver,
			&mut value,
			&mut FieldPath::default(),
			&mut zeroed,
		);
		let diagnostics = zeroed
			.into_iter()
			.map(|path| {
				SmolStr::from(format!(
					"nothing passes the required `{path}` and it has no \
					 default, so it reads its kind's zero"
				))
			})
			.collect();
		(value, diagnostics)
	}
}

/// A use's props completed against its target's [`Props`].
#[derive(Debug, Clone, PartialEq)]
pub struct Completion {
	/// The whole value the body reads.
	pub value: Value,
	/// Every path a default filled, the root's empty path for an omitted
	/// root, so a reload refills them under the new defaults.
	pub filled: Vec<FieldPath>,
}

impl ValueSchema {
	/// This schema's kind in an author's words, the `schema` word that
	/// declares it where one does: what a diagnostic says a field takes.
	pub fn kind_word(&self) -> SmolStr {
		match self {
			Self::Any => "any".into(),
			Self::Null => "null".into(),
			Self::Bool(_) => "bool".into(),
			Self::I64(schema) => {
				let (min, max) = schema.constraints.iter().fold(
					(None, None),
					|(min, max), constraint| match constraint {
						I64Constraint::Min(bound) => (Some(bound.value), max),
						I64Constraint::Max(bound) => (min, Some(bound.value)),
						_ => (min, max),
					},
				);
				// a width word's range reads as the word
				match (min, max) {
					(Some(-128), Some(127)) => "i8",
					(Some(-32768), Some(32767)) => "i16",
					(Some(-2147483648), Some(2147483647)) => "i32",
					_ => "i64",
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
					Some(255) => "u8",
					Some(65535) => "u16",
					Some(4294967295) => "u32",
					_ => "u64",
				}
				.into()
			}
			Self::F64(_) => "f64".into(),
			Self::String(_) => "string".into(),
			Self::Bytes(_) => "bytes".into(),
			Self::Entity(_) => "entity".into(),
			Self::Struct(_) => "group".into(),
			Self::Tuple(_) => "tuple".into(),
			Self::List(_) => "list".into(),
			Self::Map(_) => "map".into(),
			Self::Enum(_) => "enum".into(),
			Self::Optional(inner) => inner.kind_word(),
			Self::Ref(SchemaRef::Document(path)) => {
				format!("the schema of `{path}`").into()
			}
			Self::Ref(schema_ref) => schema_ref.as_str(),
		}
	}

	/// Every document this schema names by [`SchemaRef::Document`], at any
	/// depth, in the order the schema writes them.
	pub fn documents(&self) -> Vec<&DocPath> {
		let mut found = Vec::new();
		self.collect_documents(&mut found);
		found
	}

	fn collect_documents<'a>(&'a self, found: &mut Vec<&'a DocPath>) {
		match self {
			Self::Ref(SchemaRef::Document(path)) => found.push(path),
			Self::Optional(inner) => inner.collect_documents(found),
			Self::List(list) => list.item.collect_documents(found),
			Self::Map(MapSchema::Uniform { value }) => {
				value.collect_documents(found)
			}
			Self::Struct(schema) => {
				for field in &schema.fields {
					field.schema.collect_documents(found);
				}
			}
			Self::Tuple(schema) => {
				for field in &schema.fields {
					field.schema.collect_documents(found);
				}
			}
			Self::Enum(schema) => {
				for payload in schema
					.variants
					.iter()
					.filter_map(|variant| variant.payload.as_ref())
				{
					payload.collect_documents(found);
				}
			}
			_ => {}
		}
	}

	/// Fill every absent field of `value` at every depth it reaches with its
	/// declared default ([`OnMissing::Default`]), recording each path filled
	/// in `filled`. The completion step a use's props and a request's params
	/// share.
	pub fn fill_defaults_in(
		&self,
		resolver: SchemaResolver<'_>,
		value: &mut Value,
		filled: &mut Vec<FieldPath>,
	) {
		self.fill_at(resolver, value, &mut FieldPath::default(), filled, 0);
	}

	fn fill_at(
		&self,
		resolver: SchemaResolver<'_>,
		value: &mut Value,
		path: &mut FieldPath,
		filled: &mut Vec<FieldPath>,
		hops: usize,
	) {
		// a reference costs a hop, so a recursive schema stops with its data
		const MAX_HOPS: usize = 32;
		match (self, value) {
			(Self::Optional(inner), value) => {
				inner.fill_at(resolver, value, path, filled, hops)
			}
			(Self::Ref(schema_ref), value) if hops < MAX_HOPS => {
				if let SchemaLookup::Found(schema) = resolver.lookup(schema_ref)
				{
					schema.fill_at(resolver, value, path, filled, hops + 1);
				}
			}
			(Self::Struct(schema), Value::Map(map)) => {
				for field in &schema.fields {
					path.push(FieldSegment::key(field.key.clone()));
					if !map.contains(&field.key) {
						match &field.on_missing {
							Some(OnMissing::Default(default)) => {
								map.insert(field.key.clone(), default.clone());
								filled.push(path.clone());
							}
							// a required group carries no default, its fields
							// carry theirs
							_ if field.required
								&& matches!(
									field.schema.resolve(resolver),
									Ok(Self::Struct(_))
								) =>
							{
								map.insert(field.key.clone(), Value::map());
								filled.push(path.clone());
							}
							_ => {}
						}
					}
					if let Some(child) = map.0.get_mut(field.key.as_str()) {
						field
							.schema
							.fill_at(resolver, child, path, filled, hops);
					}
					path.pop();
				}
			}
			(Self::List(list), Value::List(items)) => {
				for (index, item) in items.iter_mut().enumerate() {
					path.push(FieldSegment::index(index));
					list.item.fill_at(resolver, item, path, filled, hops);
					path.pop();
				}
			}
			(
				Self::Map(MapSchema::Uniform { value: schema }),
				Value::Map(map),
			) => {
				for (key, item) in map.0.iter_mut() {
					path.push(FieldSegment::key(key.clone()));
					schema.fill_at(resolver, item, path, filled, hops);
					path.pop();
				}
			}
			(Self::Enum(schema), Value::Map(map)) if map.len() == 1 => {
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
					schema.fill_at(resolver, payload, path, filled, hops);
					path.pop();
				}
			}
			_ => {}
		}
	}

	/// Fill each required field still absent with its kind's zero, recording
	/// each path, for a value nothing passed.
	fn fill_zeros_in(
		&self,
		resolver: SchemaResolver<'_>,
		value: &mut Value,
		path: &mut FieldPath,
		zeroed: &mut Vec<FieldPath>,
	) {
		let schema = match self.resolve(resolver) {
			Ok(Self::Optional(_)) | Err(_) => return,
			Ok(schema) => schema,
		};
		let (Self::Struct(schema), Value::Map(map)) = (&schema, value) else {
			return;
		};
		for field in &schema.fields {
			path.push(FieldSegment::key(field.key.clone()));
			if field.required && !map.contains(&field.key) {
				map.insert(
					field.key.clone(),
					field.schema.default_value_in(resolver),
				);
				zeroed.push(path.clone());
			}
			if let Some(child) = map.0.get_mut(field.key.as_str()) {
				field.schema.fill_zeros_in(resolver, child, path, zeroed);
			}
			path.pop();
		}
	}
}

impl SceneMeta for Field {
	/// The first top-level field folds the document's whole tree of fields
	/// into [`Props`], placing every refusal at the entity it names; a nested
	/// field is checked by that fold, and one anywhere else refuses.
	fn apply(cx: &mut SceneMetaContext) -> Result {
		let entity = cx.entity;
		let Some(parent) = cx.parent() else {
			// a document whose one root is a field
			return FieldFold::new(cx)?.fold(cx, vec![entity]);
		};
		let parent_ref = cx.world.entity(parent);
		if parent_ref.contains::<Field>() || parent_ref.contains::<Variant>() {
			return Ok(());
		}
		if !parent_ref.contains::<ChildOf>() {
			// a child of the root: the first of them folds them all
			let fields = FieldFold::children(cx, parent);
			return match fields.first() == Some(&entity) {
				true => FieldFold::new(cx)?.fold(cx, fields),
				false => Ok(()),
			};
		}
		Err(cx.error(format!(
			"a `<Field>` is a child of the root, a field or a variant, not of \
			 `<{}>`",
			FieldFold::tag(cx, parent)
		)))
	}
}

impl SceneMeta for Variant {
	/// A variant is a case of the field it is a child of, which folds it.
	fn apply(cx: &mut SceneMetaContext) -> Result {
		match cx
			.parent()
			.is_some_and(|parent| cx.world.entity(parent).contains::<Field>())
		{
			true => Ok(()),
			false => Err(cx.error("a `<Variant>` is a child of a `<Field>`")),
		}
	}
}

/// Where a field sits, which decides the attributes it takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FieldRole {
	/// The one unnamed top-level field, the root itself.
	Root,
	/// A named field of a struct, top-level or nested.
	Named,
	/// A collection's item or a newtype payload, named by its holder.
	Item,
}

/// A field lowered: its schema, and the named field it is where it has a
/// name.
struct Lowered {
	schema: ValueSchema,
	named: Option<NamedFieldSchema>,
	default: Option<Value>,
	description: Option<SmolStr>,
}

/// What a field's kind is, said by exactly one of four.
enum Kind {
	Word(SmolStr),
	Document(DocPath),
	Options(Vec<SmolStr>),
	Group(Vec<Entity>),
	Variants(Vec<Entity>),
}

/// The fold of a document's fields into [`Props`].
struct FieldFold {
	types: AppTypeRegistry,
	schemas: SchemaRegistry,
}

impl FieldFold {
	/// The words a `schema` attribute takes besides a registered name.
	const WORDS: &[&str] = &[
		"string", "bool", "u64", "i64", "f64", "bytes", "entity", "any", "u8",
		"u16", "u32", "i8", "i16", "i32", "list", "map",
	];

	fn new(cx: &SceneMetaContext) -> Result<Self> {
		Self {
			types: cx
				.world
				.get_resource::<AppTypeRegistry>()
				.cloned()
				.unwrap_or_default(),
			schemas: cx
				.world
				.get_resource::<SchemaRegistry>()
				.cloned()
				.unwrap_or_default(),
		}
		.xok()
	}

	/// The fields among `parent`'s children, in declaration order.
	fn children(cx: &SceneMetaContext, parent: Entity) -> Vec<Entity> {
		cx.world
			.entity(parent)
			.get::<Children>()
			.into_iter()
			.flat_map(|children| children.iter())
			.filter(|child| cx.world.entity(*child).contains::<Field>())
			.collect()
	}

	/// The fields and the variants among `parent`'s children.
	fn parts(
		cx: &SceneMetaContext,
		parent: Entity,
	) -> (Vec<Entity>, Vec<Entity>) {
		let children = cx
			.world
			.entity(parent)
			.get::<Children>()
			.into_iter()
			.flat_map(|children| children.iter())
			.collect::<Vec<_>>();
		let fields = children
			.iter()
			.copied()
			.filter(|child| cx.world.entity(*child).contains::<Field>())
			.collect();
		let variants = children
			.iter()
			.copied()
			.filter(|child| cx.world.entity(*child).contains::<Variant>())
			.collect();
		(fields, variants)
	}

	/// The tag `entity` was written as, for a refusal naming it.
	fn tag(cx: &SceneMetaContext, entity: Entity) -> SmolStr {
		let key = cx.key_of(entity).cloned().unwrap_or(EntityKey::ROOT);
		cx.body
			.entities
			.get(&key)
			.and_then(|body| {
				body.iter().find_map(|(name, value)| {
					match (TypeName::new(name.clone()).short().as_str(), value)
					{
						("Element", Value::Str(tag)) => Some(tag.clone()),
						("Prefab", _) => Some("template".into()),
						_ => None,
					}
				})
			})
			.unwrap_or_else(|| {
				let last = key.as_str().rsplit('/').next().unwrap_or_default();
				last.split('.').next().unwrap_or_default().into()
			})
	}

	/// Fold the top-level `fields` into the meta's [`Props`].
	fn fold(&self, cx: &mut SceneMetaContext, fields: Vec<Entity>) -> Result {
		let named = fields
			.iter()
			.filter(|entity| Self::field(cx, **entity).name.is_some())
			.count();
		let props = match (named, fields.as_slice()) {
			(0, [root]) => {
				let lowered = self.lower(cx, *root, FieldRole::Root, None)?;
				Props {
					schema: lowered.schema,
					default: lowered.default,
					description: lowered.description,
				}
			}
			(named, _) if named == fields.len() => {
				Props::new(self.group(cx, &fields, None)?)
			}
			_ => {
				let odd = fields
					.iter()
					.skip(1)
					.copied()
					.find(|entity| {
						named == 0 || Self::field(cx, *entity).name.is_none()
					})
					.unwrap_or(fields[0]);
				return Err(cx.error_at(odd, match named {
					0 => "the document declares two root fields, it takes one",
					_ => {
						"the document declares a root field and named \
							 fields, it takes one or the other"
					}
				}));
			}
		};
		cx.insert_meta(props);
		Ok(())
	}

	fn field(cx: &SceneMetaContext, entity: Entity) -> Field {
		cx.world
			.entity(entity)
			.get::<Field>()
			.cloned()
			.unwrap_or_default()
	}

	/// The struct the named `fields` fold into, in declaration order.
	fn group(
		&self,
		cx: &SceneMetaContext,
		fields: &[Entity],
		description: Option<SmolStr>,
	) -> Result<ValueSchema> {
		let mut lowered = Vec::<NamedFieldSchema>::new();
		for entity in fields {
			let field = self.lower(cx, *entity, FieldRole::Named, None)?;
			let named = field.named.expect("a named field lowers named");
			if lowered.iter().any(|other| other.key == named.key) {
				return Err(cx.error_at(
					*entity,
					format!("the field `{}` is declared twice", named.key),
				));
			}
			lowered.push(named);
		}
		ValueSchema::Struct(StructSchema {
			name: None,
			description,
			allow_additional: false,
			fields: lowered,
		})
		.xok()
	}

	/// Lower the field at `entity` in `role`, `holder` naming the collection
	/// an item belongs to.
	fn lower(
		&self,
		cx: &SceneMetaContext,
		entity: Entity,
		role: FieldRole,
		holder: Option<&str>,
	) -> Result<Lowered> {
		let field = Self::field(cx, entity);
		let error = |message: String| cx.error_at(entity, message);
		let name: SmolStr = match (role, &field.name) {
			(FieldRole::Named, Some(name)) => {
				if !field_name_ext::is_valid(name) {
					return Err(error(format!(
						"the field name `{name}` is not snake case, ie `{}`",
						field_name_ext::nearest(name)
					)));
				}
				name.clone()
			}
			(FieldRole::Item, _) => {
				self.refuse_item_attributes(&field, holder.unwrap_or_default())
					.map_err(error)?;
				SmolStr::new_static("item")
			}
			(FieldRole::Root, _) => {
				Self::refuse_root_attributes(&field).map_err(error)?;
				SmolStr::new_static("root")
			}
			(FieldRole::Named, None) => {
				return Err(error(
					"a nested field takes a `name`, only a collection's item \
					 or a newtype payload is unnamed"
						.into(),
				));
			}
		};
		let kind = self.kind(cx, entity, &field, &name)?;
		let (word, mut schema) = match kind {
			Kind::Word(word) => {
				let schema = self.word(cx, entity, &word, &name)?;
				(word, schema)
			}
			Kind::Document(path) => (
				SmolStr::from(format!("the schema of `{path}`")),
				ValueSchema::Ref(SchemaRef::Document(path)),
			),
			Kind::Options(options) => (
				SmolStr::new_static("enum"),
				self.options(&options, &name).map_err(error)?,
			),
			Kind::Group(fields) => {
				if field.default.is_some() {
					return Err(error(format!(
						"the group `{name}` takes no `default`, its fields carry theirs"
					)));
				}
				(SmolStr::new_static("group"), self.group(cx, &fields, None)?)
			}
			Kind::Variants(variants) => (
				SmolStr::new_static("enum"),
				self.variants(cx, entity, &variants, &name)?,
			),
		};
		self.bounds(&field, &word, &name, &mut schema)
			.map_err(error)?;
		if let Some(description) = &field.description
			&& role == FieldRole::Item
		{
			Self::describe(&mut schema, description.clone());
		}
		if field.nullable {
			schema = ValueSchema::Optional(Box::new(schema));
		}
		let default = match &field.default {
			Some(default) => Some(
				self.default(&schema, default, &word, &name)
					.map_err(error)?,
			),
			None => None,
		};
		let named = (role == FieldRole::Named).then(|| NamedFieldSchema {
			key: name.clone(),
			required: !field.optional,
			label: field.label.clone(),
			description: field.description.clone(),
			on_missing: default.clone().map(OnMissing::Default),
			write: field.write,
			schema: schema.clone(),
		});
		Lowered {
			schema,
			named,
			default,
			description: field.description,
		}
		.xok()
	}

	/// An item's attributes belong to its collection.
	fn refuse_item_attributes(
		&self,
		field: &Field,
		holder: &str,
	) -> Result<(), String> {
		let refused = [
			("name", field.name.is_some()),
			("optional", field.optional),
			("default", field.default.is_some()),
			("label", field.label.is_some()),
			("write", field.write.is_some()),
		];
		match refused.iter().find(|(_, set)| *set) {
			Some((attribute, _)) => Err(format!(
				"the item of `{holder}` takes no `{attribute}`, set it on `{holder}`"
			)),
			None => Ok(()),
		}
	}

	/// A root has no key, so nothing describing one.
	fn refuse_root_attributes(field: &Field) -> Result<(), String> {
		if field.optional {
			return Err("the root field takes no `optional`: give it a \
			            `default` or `nullable`"
				.into());
		}
		for (attribute, set) in [
			("label", field.label.is_some()),
			("write", field.write.is_some()),
		] {
			if set {
				return Err(format!(
					"the root field takes no `{attribute}`, which describes a \
					 key it does not have"
				));
			}
		}
		Ok(())
	}

	/// The one source of a field's kind.
	fn kind(
		&self,
		cx: &SceneMetaContext,
		entity: Entity,
		field: &Field,
		name: &str,
	) -> Result<Kind> {
		let (fields, variants) = Self::parts(cx, entity);
		let collection =
			matches!(field.schema.as_deref(), Some("list" | "map"));
		if !fields.is_empty() && !variants.is_empty() {
			return Err(cx.error_at(
				entity,
				format!("the field `{name}` mixes fields and variants"),
			));
		}
		let children =
			!collection && (!fields.is_empty() || !variants.is_empty());
		let sources = [
			("schema", field.schema.is_some()),
			("document", field.document.is_some()),
			("options", field.options.is_some()),
			("child fields", children),
		]
		.into_iter()
		.filter(|(_, set)| *set)
		.map(|(source, _)| source)
		.collect::<Vec<_>>();
		match sources.as_slice() {
			[] => Err(cx.error_at(
				entity,
				format!(
					"the field `{name}` declares no kind: give it `schema`, \
					 `document`, `options` or child fields"
				),
			)),
			[_] => match (field, children) {
				(_, true) if !variants.is_empty() => Kind::Variants(variants),
				(_, true) => Kind::Group(fields),
				(
					Field {
						schema: Some(word), ..
					},
					_,
				) => Kind::Word(word.clone()),
				(
					Field {
						document: Some(path),
						..
					},
					_,
				) => Kind::Document(path.clone()),
				(
					Field {
						options: Some(options),
						..
					},
					_,
				) => Kind::Options(options.clone()),
				_ => unreachable!("one source is set"),
			}
			.xok(),
			[first, second, ..] => Err(cx.error_at(
				entity,
				format!(
					"the field `{name}` declares its kind twice, by `{first}` \
					 and by `{second}`"
				),
			)),
		}
	}

	/// The schema a `schema` word names.
	fn word(
		&self,
		cx: &SceneMetaContext,
		entity: Entity,
		word: &str,
		name: &str,
	) -> Result<ValueSchema> {
		let error = |message: String| cx.error_at(entity, message);
		let width = |min: i64, max: u64, signed: bool| match signed {
			true => ValueSchema::I64(I64Schema {
				constraints: vec![
					I64Constraint::Min(I64Min::new(min)),
					I64Constraint::Max(I64Max::new(max as i64)),
				],
			}),
			false => ValueSchema::U64(U64Schema {
				constraints: vec![U64Constraint::Max(U64Max::new(max))],
			}),
		};
		match word {
			"u8" => width(0, u8::MAX as u64, false),
			"u16" => width(0, u16::MAX as u64, false),
			"u32" => width(0, u32::MAX as u64, false),
			"i8" => width(i8::MIN as i64, i8::MAX as u64, true),
			"i16" => width(i16::MIN as i64, i16::MAX as u64, true),
			"i32" => width(i32::MIN as i64, i32::MAX as u64, true),
			"list" | "map" => {
				let (fields, variants) = Self::parts(cx, entity);
				let collection = match word {
					"list" => "list",
					_ => "map",
				};
				if !variants.is_empty() {
					return Err(error(format!(
						"the {collection} `{name}` holds a `<Variant>`, its \
						 item is one unnamed `<Field>`"
					)));
				}
				let item = match fields.as_slice() {
					[] => {
						return Err(error(format!(
							"the {collection} `{name}` declares no item: add \
							 one unnamed `<Field>` child"
						)));
					}
					[item] => {
						self.lower(cx, *item, FieldRole::Item, Some(name))?
					}
					many => {
						return Err(error(format!(
							"the {collection} `{name}` declares {} items, it \
							 takes one",
							many.len()
						)));
					}
				};
				match word {
					"list" => ValueSchema::List(ListSchema {
						item: Box::new(item.schema),
						..default()
					}),
					_ => ValueSchema::Map(MapSchema::uniform(item.schema)),
				}
			}
			word => match ValueSchema::primitive_by_name(word) {
				Some(schema) => schema,
				None => self.registered(word).ok_or_else(|| {
					let names = self.candidates();
					match str_ext::closest(
						word,
						names.iter().map(SmolStr::as_str),
					) {
						Some(closest) => error(format!(
							"unknown schema `{word}` for the field `{name}`, ie `{closest}`"
						)),
						None => error(format!(
							"unknown schema `{word}` for the field `{name}`"
						)),
					}
				})?,
			},
		}
		.xok()
	}

	/// A registered schema `word` names: a `::` path a Rust type, any other
	/// word a name in the schema registry.
	fn registered(&self, word: &str) -> Option<ValueSchema> {
		match word.contains("::") {
			true => self
				.types
				.read()
				.get_with_type_path(word)
				.map(|_| ValueSchema::Ref(SchemaRef::TypePath(word.into()))),
			false => self
				.schemas
				.contains(word)
				.then(|| ValueSchema::reference(word)),
		}
	}

	/// Every word a `schema` attribute may take, for a "did you mean".
	fn candidates(&self) -> Vec<SmolStr> {
		Self::WORDS
			.iter()
			.map(|word| SmolStr::new_static(word))
			.chain(self.schemas.iter().map(|(name, _)| name.clone()))
			.collect()
	}

	/// An enum of the unit `options`.
	fn options(
		&self,
		options: &[SmolStr],
		name: &str,
	) -> Result<ValueSchema, String> {
		if options.is_empty() {
			return Err(format!("the field `{name}` has no options"));
		}
		for (index, option) in options.iter().enumerate() {
			if option.is_empty() {
				return Err(format!("an option of `{name}` is empty"));
			}
			if options[..index].contains(option) {
				return Err(format!(
					"the option `{option}` of `{name}` is listed twice"
				));
			}
		}
		ValueSchema::Enum(EnumSchema {
			name: None,
			description: None,
			variants: options
				.iter()
				.map(|option| VariantSchema {
					name: option.clone(),
					payload: None,
				})
				.collect(),
		})
		.xok()
	}

	/// An enum of the `<Variant>`s at `variants`, at least one with a payload.
	fn variants(
		&self,
		cx: &SceneMetaContext,
		entity: Entity,
		variants: &[Entity],
		name: &str,
	) -> Result<ValueSchema> {
		let mut lowered = Vec::<VariantSchema>::new();
		for variant in variants {
			let case = cx
				.world
				.entity(*variant)
				.get::<Variant>()
				.cloned()
				.unwrap_or_default();
			let error = |message: String| cx.error_at(*variant, message);
			if case.name.is_empty() {
				return Err(error(format!(
					"a variant of `{name}` has no `name`"
				)));
			}
			if lowered.iter().any(|other| other.name == case.name) {
				return Err(error(format!(
					"the variant `{}` of `{name}` is declared twice",
					case.name
				)));
			}
			let (fields, inner) = Self::parts(cx, *variant);
			if !inner.is_empty() {
				return Err(error(format!(
					"the variant `{}` of `{name}` holds a `<Variant>`, its \
					 payload is fields",
					case.name
				)));
			}
			let unnamed = fields
				.iter()
				.filter(|field| Self::field(cx, **field).name.is_none())
				.count();
			let payload = match (fields.as_slice(), unnamed) {
				([], _) => None,
				([item], 1) => Some(
					self.lower(cx, *item, FieldRole::Item, Some(&case.name))?
						.schema,
				),
				(fields, 0) => Some(self.group(cx, fields, None)?),
				_ => {
					return Err(error(format!(
						"the variant `{}` of `{name}` holds one unnamed field \
						 or named fields, not both",
						case.name
					)));
				}
			};
			lowered.push(VariantSchema {
				name: case.name,
				payload,
			});
		}
		if lowered.iter().all(|variant| variant.payload.is_none()) {
			return Err(cx.error_at(
				entity,
				format!("every variant of `{name}` is a unit, write `options`"),
			));
		}
		ValueSchema::Enum(EnumSchema {
			name: None,
			description: None,
			variants: lowered,
		})
		.xok()
	}

	/// Write `min`, `max` and `step` onto a numeric `schema`.
	fn bounds(
		&self,
		field: &Field,
		word: &str,
		name: &str,
		schema: &mut ValueSchema,
	) -> Result<(), String> {
		let bounds = [
			("min", &field.min),
			("max", &field.max),
			("step", &field.step),
		];
		let Some((first, _)) = bounds.iter().find(|(_, value)| value.is_some())
		else {
			return Ok(());
		};
		let number = |attribute: &str, value: &Value| -> Result<f64, String> {
			match value {
				Value::Int(int) => Ok(*int as f64),
				Value::Uint(uint) => Ok(*uint as f64),
				Value::Float(float) => Ok(*float),
				other => Err(format!(
					"the `{attribute}` of `{name}` is a {}, not a number",
					other.kind()
				)),
			}
		};
		let bound = |attribute: &str| {
			bounds
				.iter()
				.find(|(key, _)| *key == attribute)
				.and_then(|(_, value)| value.as_ref())
				.map(|value| number(attribute, value))
				.transpose()
		};
		let (min, max, step) = (bound("min")?, bound("max")?, bound("step")?);
		if let (Some(min), Some(max)) = (min, max)
			&& min > max
		{
			return Err(format!(
				"the field `{name}` has `min` {} above `max` {}",
				Self::show(min),
				Self::show(max)
			));
		}
		if step.is_some_and(|step| step <= 0.) {
			return Err(format!("the `step` of `{name}` must be above zero"));
		}
		match schema {
			ValueSchema::F64(schema) => {
				schema.constraints.extend(
					[
						min.map(|value| F64Constraint::Min(F64Min::new(value))),
						max.map(|value| F64Constraint::Max(F64Max::new(value))),
						step.map(|value| {
							F64Constraint::Step(F64Step::new(value))
						}),
					]
					.into_iter()
					.flatten(),
				);
			}
			ValueSchema::I64(_) | ValueSchema::U64(_) => {
				let (low, high) = Self::range(schema);
				for (attribute, value) in
					[("min", min), ("max", max), ("step", step)]
				{
					let Some(value) = value else { continue };
					if value.fract() != 0. {
						return Err(format!(
							"the `{attribute}` of `{name}` must be an integer"
						));
					}
					if attribute != "step" && (value < low || value > high) {
						return Err(format!(
							"the `{attribute}` of `{name}`, {}, is outside a `{word}`",
							Self::show(value)
						));
					}
				}
				Self::set_integer_bounds(schema, min, max, step);
			}
			_ => {
				return Err(format!(
					"the field `{name}` is a `{word}`, and `{first}` bounds a number"
				));
			}
		}
		Ok(())
	}

	/// The range an integer schema's own bounds allow.
	fn range(schema: &ValueSchema) -> (f64, f64) {
		match schema {
			ValueSchema::I64(schema) => schema.constraints.iter().fold(
				(i64::MIN as f64, i64::MAX as f64),
				|(low, high), constraint| match constraint {
					I64Constraint::Min(min) => (min.value as f64, high),
					I64Constraint::Max(max) => (low, max.value as f64),
					_ => (low, high),
				},
			),
			ValueSchema::U64(schema) => schema.constraints.iter().fold(
				(0., u64::MAX as f64),
				|(low, high), constraint| match constraint {
					U64Constraint::Min(min) => (min.value as f64, high),
					U64Constraint::Max(max) => (low, max.value as f64),
					_ => (low, high),
				},
			),
			_ => (f64::MIN, f64::MAX),
		}
	}

	/// Replace an integer schema's width bounds with the field's own.
	fn set_integer_bounds(
		schema: &mut ValueSchema,
		min: Option<f64>,
		max: Option<f64>,
		step: Option<f64>,
	) {
		match schema {
			ValueSchema::I64(schema) => {
				if let Some(min) = min {
					schema.constraints.retain(|constraint| {
						!matches!(constraint, I64Constraint::Min(_))
					});
					schema
						.constraints
						.push(I64Constraint::Min(I64Min::new(min as i64)));
				}
				if let Some(max) = max {
					schema.constraints.retain(|constraint| {
						!matches!(constraint, I64Constraint::Max(_))
					});
					schema
						.constraints
						.push(I64Constraint::Max(I64Max::new(max as i64)));
				}
				if let Some(step) = step {
					schema
						.constraints
						.push(I64Constraint::Step(I64Step::new(step as i64)));
				}
			}
			ValueSchema::U64(schema) => {
				if let Some(min) = min {
					schema.constraints.retain(|constraint| {
						!matches!(constraint, U64Constraint::Min(_))
					});
					schema
						.constraints
						.push(U64Constraint::Min(U64Min::new(min as u64)));
				}
				if let Some(max) = max {
					schema.constraints.retain(|constraint| {
						!matches!(constraint, U64Constraint::Max(_))
					});
					schema
						.constraints
						.push(U64Constraint::Max(U64Max::new(max as u64)));
				}
				if let Some(step) = step {
					schema
						.constraints
						.push(U64Constraint::Step(U64Step::new(step as u64)));
				}
			}
			_ => {}
		}
	}

	/// A number as an author wrote it, `5` rather than `5.0`.
	fn show(value: f64) -> String {
		match value.fract() == 0. && value.abs() < 1e15 {
			true => format!("{}", value as i64),
			false => format!("{value}"),
		}
	}

	/// A collection item's description, where its schema has room for one.
	fn describe(schema: &mut ValueSchema, description: SmolStr) {
		match schema {
			ValueSchema::Struct(schema) => {
				schema.description = Some(description)
			}
			ValueSchema::Enum(schema) => schema.description = Some(description),
			ValueSchema::Tuple(schema) => {
				schema.description = Some(description)
			}
			_ => {}
		}
	}

	/// `default` decoded against `schema`, a hex color as the `Color` it
	/// spells, then checked against it, bounds and step included. A part a
	/// document reference describes is checked by the compile, which holds
	/// every document.
	fn default(
		&self,
		schema: &ValueSchema,
		default: &Value,
		word: &str,
		name: &str,
	) -> Result<Value, String> {
		let mut value = self.decode(schema, default).map_err(|err| {
			format!(
				"the default of `{name}` does not read as a `{word}`: {err}"
			)
		})?;
		let inner = match schema {
			ValueSchema::Optional(inner) if !value.is_null() => inner.as_ref(),
			schema => schema,
		};
		Self::check_number(inner, &value, word, name)?;
		let types = self.types.read();
		// another document's schema is checked by the compile, which holds it
		let resolver =
			SchemaResolver::new(&self.schemas, &types).deferring_documents();
		let errors =
			async_ext::try_block_on(schema.validate_in(resolver, &mut value))
				.map_err(|err| err.to_string())?;
		match errors.as_slice() {
			[] => Ok(value),
			[error]
				if error.path.is_empty()
					&& error.message.starts_with("expected") =>
			{
				Err(format!(
					"the default of `{name}` is a {}, not a `{word}`",
					value.kind_word()
				))
			}
			errors => Err(format!(
				"the default of `{name}` does not match its schema: {}",
				errors
					.iter()
					.map(ToString::to_string)
					.collect::<Vec<_>>()
					.join(", ")
			)),
		}
	}

	/// A numeric default against its kind and bounds, each failure in the
	/// author's words.
	fn check_number(
		schema: &ValueSchema,
		value: &Value,
		word: &str,
		name: &str,
	) -> Result<(), String> {
		let number = match value {
			Value::Int(int) => *int as f64,
			Value::Uint(uint) => *uint as f64,
			Value::Float(float) => *float,
			_ => return Ok(()),
		};
		let (min, max, step) = match schema {
			ValueSchema::F64(schema) => schema.constraints.iter().fold(
				(None, None, None),
				|(min, max, step), constraint| match constraint {
					F64Constraint::Min(bound) => (Some(bound.value), max, step),
					F64Constraint::Max(bound) => (min, Some(bound.value), step),
					F64Constraint::Step(bound) => (min, max, Some(bound.value)),
				},
			),
			ValueSchema::I64(schema) => schema.constraints.iter().fold(
				(None, None, None),
				|(min, max, step), constraint| match constraint {
					I64Constraint::Min(bound) => {
						(Some(bound.value as f64), max, step)
					}
					I64Constraint::Max(bound) => {
						(min, Some(bound.value as f64), step)
					}
					I64Constraint::Step(bound) => {
						(min, max, Some(bound.value as f64))
					}
				},
			),
			ValueSchema::U64(schema) => schema.constraints.iter().fold(
				(None, None, None),
				|(min, max, step), constraint| match constraint {
					U64Constraint::Min(bound) => {
						(Some(bound.value as f64), max, step)
					}
					U64Constraint::Max(bound) => {
						(min, Some(bound.value as f64), step)
					}
					U64Constraint::Step(bound) => {
						(min, max, Some(bound.value as f64))
					}
				},
			),
			_ => return Ok(()),
		};
		if matches!(schema, ValueSchema::I64(_) | ValueSchema::U64(_))
			&& number.fract() != 0.
		{
			return Err(format!(
				"the default of `{name}` is a float, not a `{word}`"
			));
		}
		if let Some(max) = max
			&& number > max
		{
			return Err(format!(
				"the default of `{name}`, {}, is above its `max` {}",
				Self::show(number),
				Self::show(max)
			));
		}
		if let Some(min) = min
			&& number < min
		{
			return Err(format!(
				"the default of `{name}`, {}, is below its `min` {}",
				Self::show(number),
				Self::show(min)
			));
		}
		if let Some(step) = step {
			let steps = number / step;
			if (steps - steps.round()).abs() > 1e-9 {
				return Err(format!(
					"the default of `{name}`, {}, is off its `step` {}",
					Self::show(number),
					Self::show(step)
				));
			}
		}
		Ok(())
	}

	/// `value` as the type a named schema stands for writes it, where that
	/// type has a spelling of its own ([`LiteralParser`]), ie a color's hex.
	fn decode(&self, schema: &ValueSchema, value: &Value) -> Result<Value> {
		let types = self.types.read();
		let Some(type_id) = Self::type_of(schema, &types) else {
			return value.clone().xok();
		};
		match LiteralParser::parse_type(type_id, value)? {
			Some(parsed) => {
				reflect_value_ext::reflect_to_value(parsed.as_ref(), &types)
					.ok_or_else(|| bevyhow!("it does not serialize"))
			}
			None => value.clone().xok(),
		}
	}

	/// The Rust type a named schema stands for, if any.
	fn type_of(
		schema: &ValueSchema,
		types: &TypeRegistry,
	) -> Option<core::any::TypeId> {
		match schema {
			ValueSchema::Optional(inner) => Self::type_of(inner, types),
			#[cfg(feature = "bevy_color")]
			ValueSchema::Ref(SchemaRef::Name(name))
				if name == ValueSchema::COLOR =>
			{
				Some(core::any::TypeId::of::<bevy::color::Color>())
			}
			ValueSchema::Ref(SchemaRef::TypePath(path)) => types
				.get_with_type_path(path)
				.map(|registration| registration.type_id()),
			_ => None,
		}
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	/// `{ title: string = "untitled", stem: { at: f64 = 0.5 }, tags?: [string] }`
	fn card() -> Props {
		Props::new(ValueSchema::Struct(StructSchema {
			name: None,
			description: None,
			allow_additional: false,
			fields: vec![
				NamedFieldSchema::new("title", ValueSchema::String(default()))
					.with_on_missing(OnMissing::Default(value!("untitled"))),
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
							.with_on_missing(OnMissing::Default(value!(0.5))),
						],
					}),
				),
				NamedFieldSchema::new(
					"tags",
					ValueSchema::List(ListSchema {
						item: Box::new(ValueSchema::String(default())),
						..default()
					}),
				)
				.optional(),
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
		completion
			.value
			.xpect_eq(value!({ "title": "untitled", "stem": { "at": 0.5 } }));
		completion.filled.len().xpect_eq(4);
		card()
			.complete_in(
				SchemaResolver::default(),
				Some(value!({ "title": "x" })),
			)
			.await
			.unwrap()
			.value
			.xpect_eq(value!({ "title": "x", "stem": { "at": 0.5 } }));
	}

	/// An explicit null is a value, refused where the schema is not nullable,
	/// and a required field with no default is refused for a use.
	#[crate::test]
	async fn refuses_what_the_schema_does_not_take() {
		card()
			.complete_in(SchemaResolver::default(), Some(Value::Null))
			.await
			.unwrap_err()
			.is_empty()
			.xpect_false();
		let strict = Props::new(ValueSchema::Struct(StructSchema {
			name: None,
			description: None,
			allow_additional: false,
			fields: vec![NamedFieldSchema::new(
				"title",
				ValueSchema::String(default()),
			)],
		}));
		strict
			.check_use(SchemaResolver::default(), &"Card.bsx", None, &[])
			.await
			.unwrap_err()
			.xpect_eq("Card.bsx requires `title`, a `string`");
		// a document with no use takes the zero, with a diagnostic
		let (value, diagnostics) =
			strict.complete_unused(SchemaResolver::default()).await;
		value.xpect_eq(value!({ "title": "" }));
		diagnostics[0].as_str().xpect_contains("`title`");
	}
}
