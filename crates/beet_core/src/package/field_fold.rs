//! The fold of a document's field components into its [`DocumentSchema`],
//! hoisted at compile with every refusal placed at the entity it names.
use crate::prelude::*;
use bevy::ecs::reflect::AppTypeRegistry;

/// A field component's scene meta: the first top-level field folds the
/// document's whole tree of fields, a nested one is folded by its holder, and
/// one anywhere else refuses.
macro_rules! field_scene_meta {
	($($component:ty),*) => {$(
		impl SceneMeta for $component {
			fn apply(cx: &mut SceneMetaContext) -> Result { FieldFold::apply(cx) }
		}
	)*};
}
field_components!(field_scene_meta);

impl SceneMeta for EnumVariant {
	/// A variant is a case of the [`EnumField`] it is a child of, which folds
	/// it.
	fn apply(cx: &mut SceneMetaContext) -> Result {
		match cx.parent().is_some_and(|parent| {
			cx.world.entity(parent).contains::<EnumField>()
		}) {
			true => Ok(()),
			false => {
				Err(cx
					.error("an `<EnumVariant>` is a child of an `<EnumField>`"))
			}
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

/// The fold of a document's fields into its [`DocumentSchema`], or of a
/// [`Collection`]'s into its record's schema.
pub(super) struct FieldFold {
	types: AppTypeRegistry,
	def_ids: DefIds,
	schemas: SchemaRegistry,
	/// Whether the fields are a collection's, which alone take grants.
	in_collection: bool,
}

impl FieldFold {
	/// A field component's [`SceneMeta::apply`].
	fn apply(cx: &mut SceneMetaContext) -> Result {
		let entity = cx.entity;
		let Some(parent) = cx.parent() else {
			// a document whose one root is a field
			return Self::new(cx).fold(cx, vec![entity]);
		};
		let parent_ref = cx.world.entity(parent);
		// a field's, a variant's and a collection's fields are theirs to fold
		if FieldDecl::is_field(parent_ref)
			|| parent_ref.contains::<EnumVariant>()
			|| parent_ref.contains::<Collection>()
		{
			return Ok(());
		}
		if !parent_ref.contains::<ChildOf>() {
			// a child of the root: the first of them folds them all
			let fields = Self::children(cx, parent);
			return match fields.first() == Some(&entity) {
				true => Self::new(cx).fold(cx, fields),
				false => Ok(()),
			};
		}
		Err(cx.error(format!(
			"a `<{}>` is a child of the root, a field or a variant, not of \
			 `<{}>`",
			Self::field_tag(cx, entity),
			Self::tag(cx, parent)
		)))
	}

	fn new(cx: &SceneMetaContext) -> Self {
		Self {
			types: cx
				.world
				.get_resource::<AppTypeRegistry>()
				.cloned()
				.unwrap_or_default(),
			def_ids: cx
				.world
				.get_resource::<DefIds>()
				.cloned()
				.unwrap_or_default(),
			schemas: cx
				.world
				.get_resource::<SchemaRegistry>()
				.cloned()
				.unwrap_or_default(),
			in_collection: false,
		}
	}

	/// The record schema the field children of the [`Collection`] at
	/// `collection` declare, a struct of its named fields, `None` where it
	/// declares none.
	///
	/// ## Errors
	/// Errors when a field is unnamed or refused as a document's would be.
	pub(super) fn collection(
		cx: &SceneMetaContext,
		collection: Entity,
	) -> Result<Option<ValueSchema>> {
		let fields = Self::children(cx, collection);
		if fields.is_empty() {
			return Ok(None);
		}
		if let Some(unnamed) = fields
			.iter()
			.find(|entity| Self::decl(cx, **entity).common.name.is_none())
		{
			return Err(cx.error_at(
				*unnamed,
				"a collection's fields are named, a record being an object",
			));
		}
		Self {
			in_collection: true,
			..Self::new(cx)
		}
		.group(cx, &fields)?
		.xsome()
		.xok()
	}

	/// The named fields among `parent`'s children, each with its path below
	/// `prefix`, a group's own fields after it: what a collection's grants
	/// are keyed by.
	pub(super) fn named_fields(
		cx: &SceneMetaContext,
		parent: Entity,
		prefix: &str,
	) -> Vec<(Entity, SmolStr)> {
		let mut named = Vec::new();
		for field in Self::children(cx, parent) {
			let decl = Self::decl(cx, field);
			let Some(name) = decl.common.name else {
				continue;
			};
			let path: SmolStr = match prefix {
				"" => name,
				prefix => format!("{prefix}.{name}").into(),
			};
			named.push((field, path.clone()));
			if matches!(decl.kind, FieldKind::Group) {
				named.extend(Self::named_fields(cx, field, &path));
			}
		}
		named
	}

	/// The fields among `parent`'s children, in declaration order.
	fn children(cx: &SceneMetaContext, parent: Entity) -> Vec<Entity> {
		Self::parts(cx, parent).0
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
			.filter(|child| FieldDecl::is_field(cx.world.entity(*child)))
			.collect();
		let variants = children
			.iter()
			.copied()
			.filter(|child| cx.world.entity(*child).contains::<EnumVariant>())
			.collect();
		(fields, variants)
	}

	/// The tag a field component at `entity` is written as.
	fn field_tag(cx: &SceneMetaContext, entity: Entity) -> &'static str {
		FieldDecl::tag(cx.world.entity(entity)).unwrap_or("Field")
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

	/// The field component at `entity`.
	fn decl(cx: &SceneMetaContext, entity: Entity) -> FieldDecl {
		FieldDecl::read(cx.world.entity(entity))
			.expect("a fold reads only field components")
	}

	/// Fold the top-level `fields` into the meta's [`DocumentSchema`].
	fn fold(&self, cx: &mut SceneMetaContext, fields: Vec<Entity>) -> Result {
		let named = fields
			.iter()
			.filter(|entity| Self::decl(cx, **entity).common.name.is_some())
			.count();
		let schema = match (named, fields.as_slice()) {
			(0, [root]) => {
				let lowered = self.lower(cx, *root, FieldRole::Root, None)?;
				DocumentSchema {
					schema: lowered.schema,
					default: lowered.default,
					description: lowered.description,
				}
			}
			(named, _) if named == fields.len() => {
				DocumentSchema::new(self.group(cx, &fields)?)
			}
			_ => {
				let odd = fields
					.iter()
					.skip(1)
					.copied()
					.find(|entity| {
						named == 0
							|| Self::decl(cx, *entity).common.name.is_none()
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
		cx.insert_meta(schema);
		Ok(())
	}

	/// The struct the named `fields` fold into, in declaration order.
	fn group(
		&self,
		cx: &SceneMetaContext,
		fields: &[Entity],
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
			description: None,
			allow_additional: false,
			fields: lowered,
		})
		.xok()
	}

	/// Lower the field at `entity` in `role`, `holder` naming the collection
	/// or variant an item belongs to.
	fn lower(
		&self,
		cx: &SceneMetaContext,
		entity: Entity,
		role: FieldRole,
		holder: Option<&str>,
	) -> Result<Lowered> {
		let FieldDecl { common, kind } = Self::decl(cx, entity);
		let error = |message: String| cx.error_at(entity, message);
		self.refuse_grants(&common, role).map_err(error)?;
		let name: SmolStr = match (role, &common.name) {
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
				Self::refuse_item_attributes(
					&common,
					&kind,
					holder.unwrap_or_default(),
				)
				.map_err(error)?;
				SmolStr::new_static("item")
			}
			(FieldRole::Root, _) => {
				Self::refuse_root_attributes(&common).map_err(error)?;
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
		let tag = Self::field_tag(cx, entity);
		let (fields, variants) = Self::parts(cx, entity);
		// only a group, a collection and an enum hold anything
		let holds = |fields_too: bool, variants_too: bool| match (
			fields.first(),
			variants.first(),
		) {
			(Some(_), _) if !fields_too => {
				Err(error(format!("the `<{tag}>` `{name}` holds no fields")))
			}
			(_, Some(_)) if !variants_too => Err(error(format!(
				"the `<{tag}>` `{name}` holds no `<EnumVariant>`"
			))),
			_ => Ok(()),
		};
		let (mut schema, default) = match kind {
			FieldKind::Scalar { schema, default } => {
				holds(false, false)?;
				Self::check_bounds(&schema, &name).map_err(error)?;
				(schema, default)
			}
			FieldKind::Enum {
				variants: units,
				default,
			} => {
				holds(false, true)?;
				let schema =
					self.enumeration(cx, entity, &units, &variants, &name)?;
				let default = default
					.map(|default| {
						self.variant_default(&schema, &default, &name)
					})
					.transpose()
					.map_err(error)?;
				(schema, default)
			}
			FieldKind::Group => {
				holds(true, false)?;
				if fields.is_empty() {
					return Err(error(format!(
						"the group `{name}` declares no fields"
					)));
				}
				(self.group(cx, &fields)?, None)
			}
			FieldKind::List { default } => {
				holds(true, false)?;
				let item = self.item(cx, entity, &fields, "list", &name)?;
				(
					ValueSchema::List(ListSchema {
						item: Box::new(item),
						..Default::default()
					}),
					default,
				)
			}
			FieldKind::Map { default } => {
				holds(true, false)?;
				let item = self.item(cx, entity, &fields, "map", &name)?;
				(ValueSchema::Map(MapSchema::uniform(item)), default)
			}
			FieldKind::Document { document, default } => {
				holds(false, false)?;
				let Some(document) = document else {
					return Err(error(format!(
						"the field `{name}` names no `document`"
					)));
				};
				(ValueSchema::Ref(SchemaRef::Document(document)), default)
			}
			FieldKind::Schema {
				schema: word,
				default,
			} => {
				holds(false, false)?;
				(self.named(&word, &name).map_err(error)?, default)
			}
		};
		if let Some(description) = &common.description
			&& role == FieldRole::Item
		{
			Self::set_description(&mut schema, description.clone());
		}
		if common.nullable {
			schema = ValueSchema::Optional(Box::new(schema));
		}
		let default = default
			.map(|default| self.default(&schema, &default, &name))
			.transpose()
			.map_err(error)?;
		let named = (role == FieldRole::Named).then(|| NamedFieldSchema {
			key: name.clone(),
			required: common.required,
			label: common.label.clone(),
			description: common.description.clone(),
			on_missing: Some(match &default {
				Some(default) => OnMissing::Default(default.clone()),
				None => OnMissing::Zero,
			}),
			write: common.write,
			schema: schema.clone(),
		});
		Lowered {
			schema,
			named,
			default,
			description: common.description,
		}
		.xok()
	}

	/// A grant belongs to a collection's named field, and a counter takes
	/// `increment` and `decrement` alone.
	fn refuse_grants(
		&self,
		common: &FieldCommon,
		role: FieldRole,
	) -> Result<(), String> {
		let field = common.name.as_deref().unwrap_or("the item");
		let counter = common.counter.as_ref().is_some_and(|counter| {
			counter.increment.is_some() || counter.decrement.is_some()
		});
		if common.set.is_some() || counter {
			if !self.in_collection {
				return Err(format!(
					"`{field}` takes a grant only as a field of a \
					 `<Collection>`, whose records it governs"
				));
			}
			if role != FieldRole::Named {
				return Err(format!(
					"`{field}` takes no grant, which a named field holds"
				));
			}
		}
		if common.counter.is_some() && common.set.is_some() {
			return Err(format!(
				"the counter `{field}` takes no `set`, only `increment` and \
				 `decrement`, so two concurrent changes both hold"
			));
		}
		Ok(())
	}

	/// An item's attributes belong to its holder.
	fn refuse_item_attributes(
		common: &FieldCommon,
		kind: &FieldKind,
		holder: &str,
	) -> Result<(), String> {
		let default = match kind {
			FieldKind::Scalar { default, .. }
			| FieldKind::List { default }
			| FieldKind::Map { default }
			| FieldKind::Document { default, .. }
			| FieldKind::Schema { default, .. } => default.is_some(),
			FieldKind::Enum { default, .. } => default.is_some(),
			FieldKind::Group => false,
		};
		let refused = [
			("name", common.name.is_some()),
			("required", common.required),
			("default", default),
			("label", common.label.is_some()),
			("write", common.write.is_some()),
		];
		match refused.iter().find(|(_, set)| *set) {
			Some((attribute, _)) => Err(format!(
				"the item of `{holder}` takes no `{attribute}`, set it on `{holder}`"
			)),
			None => Ok(()),
		}
	}

	/// A root has no key, so nothing describing one, and its instance passes it
	/// or reads its default.
	fn refuse_root_attributes(common: &FieldCommon) -> Result<(), String> {
		if common.required {
			return Err(
				"the root field takes no `required`: an instance passes its \
			            props or the document reads its default"
					.into(),
			);
		}
		for (attribute, set) in [
			("label", common.label.is_some()),
			("write", common.write.is_some()),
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

	/// The one unnamed item a list or a map at `entity` holds.
	fn item(
		&self,
		cx: &SceneMetaContext,
		entity: Entity,
		fields: &[Entity],
		collection: &str,
		name: &str,
	) -> Result<ValueSchema> {
		match fields {
			[] => Err(cx.error_at(
				entity,
				format!(
					"the {collection} `{name}` declares no item: add one \
					 unnamed field child"
				),
			)),
			[item] => self
				.lower(cx, *item, FieldRole::Item, Some(name))
				.map(|item| item.schema),
			many => Err(cx.error_at(
				entity,
				format!(
					"the {collection} `{name}` declares {} items, it takes one",
					many.len()
				),
			)),
		}
	}

	/// The schema a [`SchemaField`]'s `word` names: a `::` path or a def id
	/// a Rust type, referred to by its def id, any other word a name in the
	/// schema registry. A def id neither holds is a shape another package
	/// publishes ([`SchemaDefs`]), which the compile finds or refuses, but
	/// where this runtime's own types write its lexicon, which hold no more.
	fn named(&self, word: &str, name: &str) -> Result<ValueSchema, String> {
		if word.is_empty() {
			return Err(format!("the field `{name}` names no `schema`"));
		}
		let types = self.types.read();
		let is_path = word.contains("::");
		let def = DefId::parse(word).ok().filter(|_| !is_path);
		let registration = match &def {
			Some(def) => self
				.def_ids
				.find(&types, def)
				.map_err(|err| err.to_string())?,
			None if is_path => types.get_with_type_path(word),
			None => None,
		};
		let found = match registration {
			Some(registration) => self
				.def_ids
				.def_of(registration)
				.map_err(|err| err.to_string())?
				.ok_or_else(|| format!("the schema `{word}` names no def id"))?
				.xmap(|def| ValueSchema::Ref(SchemaRef::Def(def)))
				.xsome(),
			None => self
				.schemas
				.contains(word)
				.then(|| ValueSchema::reference(word))
				.or_else(|| {
					def.filter(|def| {
						let lexicon = def.lexicon();
						!types
							.iter_with_data::<ReflectLexiconDef>()
							.any(|(_, ty)| ty.def().lexicon() == lexicon)
					})
					.map(|def| ValueSchema::Ref(SchemaRef::Def(def)))
				}),
		};
		found.ok_or_else(|| {
			let names = self
				.schemas
				.iter()
				.map(|(name, _)| name.clone())
				.collect::<Vec<_>>();
			match str_ext::closest(word, names.iter().map(SmolStr::as_str)) {
				Some(closest) => format!(
					"unknown schema `{word}` for the field `{name}`, ie `{closest}`"
				),
				None => {
					format!("unknown schema `{word}` for the field `{name}`")
				}
			}
		})
	}

	/// The enum of the unit `units`, then of the [`EnumVariant`]s at
	/// `variants`, each carrying its fields.
	fn enumeration(
		&self,
		cx: &SceneMetaContext,
		entity: Entity,
		units: &[SmolStr],
		variants: &[Entity],
		name: &str,
	) -> Result<ValueSchema> {
		let mut lowered = Vec::<VariantSchema>::new();
		let twice = |lowered: &[VariantSchema], case: &str| {
			lowered.iter().any(|other| other.name == case)
		};
		for unit in units {
			let error = |message: String| cx.error_at(entity, message);
			if unit.is_empty() {
				return Err(error(format!("a variant of `{name}` is empty")));
			}
			if twice(&lowered, unit) {
				return Err(error(format!(
					"the variant `{unit}` of `{name}` is listed twice"
				)));
			}
			lowered.push(VariantSchema {
				name: unit.clone(),
				payload: None,
			});
		}
		for variant in variants {
			let case = cx
				.world
				.entity(*variant)
				.get::<EnumVariant>()
				.cloned()
				.unwrap_or_default();
			let error = |message: String| cx.error_at(*variant, message);
			if case.name.is_empty() {
				return Err(error(format!(
					"a variant of `{name}` has no `name`"
				)));
			}
			if twice(&lowered, &case.name) {
				return Err(error(format!(
					"the variant `{}` of `{name}` is listed twice",
					case.name
				)));
			}
			let (fields, inner) = Self::parts(cx, *variant);
			if !inner.is_empty() {
				return Err(error(format!(
					"the variant `{}` of `{name}` holds an `<EnumVariant>`, \
					 its payload is fields",
					case.name
				)));
			}
			let unnamed = fields
				.iter()
				.filter(|field| Self::decl(cx, **field).common.name.is_none())
				.count();
			let payload = match (fields.as_slice(), unnamed) {
				([], _) => None,
				([item], 1) => Some(
					self.lower(cx, *item, FieldRole::Item, Some(&case.name))?
						.schema,
				),
				(fields, 0) => Some(self.group(cx, fields)?),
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
		if lowered.is_empty() {
			return Err(cx.error_at(
				entity,
				format!("the field `{name}` has no variants"),
			));
		}
		ValueSchema::Enum(EnumSchema {
			name: None,
			description: None,
			variants: lowered,
		})
		.xok()
	}

	/// The value an enum's `default` case names: a unit its bare name, a
	/// case carrying a group the empty object its fields fill, any other
	/// payload its zero.
	fn variant_default(
		&self,
		schema: &ValueSchema,
		default: &str,
		name: &str,
	) -> Result<Value, String> {
		let ValueSchema::Enum(schema) = schema else {
			unreachable!("an enum lowers to an enum")
		};
		let Some(variant) = schema
			.variants
			.iter()
			.find(|variant| variant.name == default)
		else {
			return Err(format!(
				"the default of `{name}`, `{default}`, is not one of its \
				 variants: {}",
				schema
					.variants
					.iter()
					.map(|variant| format!("`{}`", variant.name))
					.collect::<Vec<_>>()
					.join(", ")
			));
		};
		let types = self.types.read();
		let resolver =
			SchemaResolver::new(&self.schemas, &types).deferring_documents();
		match &variant.payload {
			None => Value::Str(variant.name.clone()),
			Some(payload) => {
				let payload = match payload {
					ValueSchema::Struct(_) => Value::map(),
					payload => payload.default_value_in(resolver),
				};
				[(variant.name.clone(), payload)]
					.into_iter()
					.collect::<Map>()
					.xmap(Value::Map)
			}
		}
		.xok()
	}

	/// The `min`, `max` and `step` a numeric schema declares.
	fn bounds_of(
		schema: &ValueSchema,
	) -> Option<(Option<f64>, Option<f64>, Option<f64>)> {
		match schema {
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
			_ => return None,
		}
		.xsome()
	}

	/// A number's bounds against each other.
	fn check_bounds(schema: &ValueSchema, name: &str) -> Result<(), String> {
		let Some((min, max, step)) = Self::bounds_of(schema) else {
			return Ok(());
		};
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
		Ok(())
	}

	/// A number as an author wrote it, `5` rather than `5.0`.
	fn show(value: f64) -> String {
		match math_ext::fract(value) == 0. && value.abs() < 1e15 {
			true => format!("{}", value as i64),
			false => format!("{value}"),
		}
	}

	/// A collection item's description, where its schema has room for one.
	fn set_description(schema: &mut ValueSchema, description: SmolStr) {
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
		name: &str,
	) -> Result<Value, String> {
		let mut value = self.decode(schema, default).map_err(|err| {
			format!(
				"the default of `{name}` does not read as {}: {err}",
				schema.describe()
			)
		})?;
		let inner = match schema {
			ValueSchema::Optional(inner) if !value.is_null() => inner.as_ref(),
			schema => schema,
		};
		Self::check_number(inner, &value, name)?;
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
					"the default of `{name}` is {}",
					schema.mismatch(&value)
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

	/// A numeric default against its bounds, each failure in the author's
	/// words.
	fn check_number(
		schema: &ValueSchema,
		value: &Value,
		name: &str,
	) -> Result<(), String> {
		let number = match value {
			Value::Int(int) => *int as f64,
			Value::Uint(uint) => *uint as f64,
			Value::Float(float) => *float,
			_ => return Ok(()),
		};
		let Some((min, max, step)) = Self::bounds_of(schema) else {
			return Ok(());
		};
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
			if (steps - math_ext::round(steps)).abs() > 1e-9 {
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
		let Some(info) = schema.named_type(&types) else {
			return value.clone().xok();
		};
		match LiteralParser::parse_type(info.type_id(), value)? {
			Some(parsed) => {
				reflect_value_ext::reflect_to_value(parsed.as_ref(), &types)
					.ok_or_else(|| bevyhow!("it does not serialize"))
			}
			None => value.clone().xok(),
		}
	}
}
