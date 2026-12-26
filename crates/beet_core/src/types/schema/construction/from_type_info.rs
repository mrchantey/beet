//! Conversion from bevy reflect [`TypeInfo`] to [`ValueSchema`].
//!
//! The one interpretation of a reflected Rust type: validation, form generation
//! and the [`JsonSchema`] export in [`crate::types::json_schema`] all read what
//! this walk produced, rather than walking [`TypeInfo`] again themselves.
use crate::prelude::*;
use bevy::reflect::NamedField;
use bevy::reflect::TypeInfo;
use bevy::reflect::Typed;
use bevy::reflect::UnnamedField;
use bevy::reflect::array::ArrayInfo;
use bevy::reflect::enums::EnumInfo;
use bevy::reflect::enums::VariantInfo;
use bevy::reflect::list::ListInfo;
use bevy::reflect::map::MapInfo;
use bevy::reflect::set::SetInfo;
use bevy::reflect::structs::StructInfo;
use bevy::reflect::tuple::TupleInfo;
use bevy::reflect::tuple_struct::TupleStructInfo;
use core::any::TypeId;

impl ValueSchema {
	/// The def id of a bevy `Color`'s schema, [`color`](Self::color).
	pub const COLOR: DefId = def_id!("org.beet.core#color");

	/// Build a schema for `T` via its bevy reflect type info.
	pub fn of<T: Typed>() -> Self { Self::from_type_info(T::type_info()) }

	/// Build a schema from a bevy reflect [`TypeInfo`].
	///
	/// # Panics
	/// Panics naming a type that contains itself and has no def id for the
	/// inner one to be referred to by, ie a crate whose lexicon is past an
	/// NSID's limits.
	pub fn from_type_info(type_info: &TypeInfo) -> Self {
		Builder::default().build(type_info)
	}

	/// The schema of a bevy `Color`, the enum of color spaces it reflects
	/// and is stored as (`{"Srgba": {"red": 1.0, ..}}`). Registered under
	/// [`COLOR`](Self::COLOR) by every [`SchemaRegistry`], and a `Color`
	/// field anywhere lowers to a reference to it, so a form knows the field
	/// is a color by the def id it is described by.
	#[cfg(feature = "bevy_color")]
	pub fn color() -> Self {
		Builder::default().build_type(bevy::color::Color::type_info())
	}
}

/// The recursive walk, tracking named ancestor types so a self-referential
/// type (eg `SidebarNode { children: Vec<SidebarNode> }`) lowers to a
/// [`SchemaRef::Def`] by its def id instead of recursing forever.
#[derive(Default)]
struct Builder {
	visiting: Vec<SmolStr>,
}

impl Builder {
	fn build(&mut self, type_info: &TypeInfo) -> ValueSchema {
		// a `Value` is json by nature: its serde form is the value itself, never
		// the tagged shape of the enum it reflects as, so a field holding one
		// admits anything
		if type_info.type_id() == TypeId::of::<Value>() {
			return ValueSchema::Any;
		}
		// a color is described by its def id, so a form tells it from any other
		// enum and gives it a color control
		#[cfg(feature = "bevy_color")]
		if type_info.type_id() == TypeId::of::<bevy::color::Color>() {
			return ValueSchema::reference(ValueSchema::COLOR);
		}
		if let Some(schema) = declared_schema(type_info) {
			return schema.clone();
		}
		self.build_type(type_info)
	}

	/// [`build`](Self::build) without the types described by reference.
	fn build_type(&mut self, type_info: &TypeInfo) -> ValueSchema {
		// only named types (struct/tuple-struct/enum) can cycle
		let named = matches!(
			type_info,
			TypeInfo::Struct(_) | TypeInfo::TupleStruct(_) | TypeInfo::Enum(_)
		);
		let path = SmolStr::from(type_info.type_path());
		if named {
			if self.visiting.contains(&path) {
				return ValueSchema::reference(DefId::of_table(
					type_info.type_path_table(),
				));
			}
			self.visiting.push(path);
		}
		let schema = match type_info {
			TypeInfo::Struct(info) => ValueSchema::Struct(
				self.struct_schema(info, type_docs(type_info)),
			),
			TypeInfo::TupleStruct(info) => {
				self.tuple_struct_schema(info, type_docs(type_info))
			}
			TypeInfo::Tuple(info) => {
				if info.field_len() == 0 {
					ValueSchema::Null
				} else {
					ValueSchema::Tuple(self.tuple_schema(info, None))
				}
			}
			TypeInfo::List(info) => ValueSchema::List(self.list_schema(info)),
			TypeInfo::Array(info) => ValueSchema::List(self.array_schema(info)),
			TypeInfo::Map(info) => ValueSchema::Map(self.map_schema(info)),
			TypeInfo::Set(info) => ValueSchema::List(set_schema(info)),
			TypeInfo::Enum(info) => {
				self.enum_schema(info, type_docs(type_info))
			}
			TypeInfo::Opaque(info) => type_path_schema(info.type_path()),
		};
		if named {
			self.visiting.pop();
		}
		schema
	}

	fn resolve_field(
		&mut self,
		type_info: Option<&TypeInfo>,
		type_path: &str,
	) -> ValueSchema {
		match type_info {
			Some(info) => self.build(info),
			None => type_path_schema(type_path),
		}
	}

	fn struct_schema(
		&mut self,
		info: &StructInfo,
		description: Option<SmolStr>,
	) -> StructSchema {
		let fields = info
			.iter()
			.map(|field| self.named_field_schema(field))
			.collect();
		StructSchema {
			name: Some(type_name(info.type_path_table())),
			description,
			allow_additional: false,
			fields,
		}
	}

	fn named_field_schema(&mut self, field: &NamedField) -> NamedFieldSchema {
		// a field read with its zero when absent, `#[serde(default)]`,
		// declares so, `#[reflect(@OnMissing::Zero)]`, and is never required
		let on_missing = field.get_attribute::<OnMissing>().cloned();
		let required =
			on_missing.is_none() && is_required_field(field.type_path());
		// a field serialized `with` a form of its own declares that form
		let schema = match field.get_attribute::<ValueSchema>() {
			Some(schema) => schema.clone(),
			None => self.resolve_field(field.type_info(), field.type_path()),
		};
		let schema = bounded(schema, field);

		#[cfg(feature = "bevy_reflect_documentation")]
		let description = field.docs().map(doc_text);
		#[cfg(not(feature = "bevy_reflect_documentation"))]
		let description = None;

		NamedFieldSchema {
			key: SmolStr::from(field.name()),
			required,
			label: field
				.get_attribute::<FieldLabel>()
				.map(|label| SmolStr::new_static(label.0)),
			description,
			on_missing,
			write: None,
			schema,
		}
	}

	fn unnamed_field_schema(
		&mut self,
		field: &UnnamedField,
	) -> UnnamedFieldSchema {
		let required = is_required_field(field.type_path());
		let schema = self.resolve_field(field.type_info(), field.type_path());

		#[cfg(feature = "bevy_reflect_documentation")]
		let description = field.docs().map(doc_text);
		#[cfg(not(feature = "bevy_reflect_documentation"))]
		let description = None;

		UnnamedFieldSchema {
			required,
			description,
			schema,
		}
	}

	fn tuple_struct_schema(
		&mut self,
		info: &TupleStructInfo,
		description: Option<SmolStr>,
	) -> ValueSchema {
		// Newtypes unwrap to their inner type; the wrapper's own name and docs
		// go with the wrapper.
		if info.field_len() == 1 {
			let field = info.field_at(0).expect("tuple struct has 1 field");
			return self.resolve_field(field.type_info(), field.type_path());
		}
		let fields = info
			.iter()
			.map(|field| self.unnamed_field_schema(field))
			.collect();
		ValueSchema::Tuple(TupleSchema {
			name: Some(type_name(info.type_path_table())),
			description,
			fields,
		})
	}

	fn tuple_schema(
		&mut self,
		info: &TupleInfo,
		name: Option<SmolStr>,
	) -> TupleSchema {
		let fields = info
			.iter()
			.map(|field| self.unnamed_field_schema(field))
			.collect();
		TupleSchema {
			name,
			description: None,
			fields,
		}
	}

	fn list_schema(&mut self, info: &ListInfo) -> ListSchema {
		let item = self.resolve_field(info.item_info(), info.item_ty().path());
		ListSchema {
			item: Box::new(item),
			min_items: None,
			max_items: None,
			unique: false,
		}
	}

	fn array_schema(&mut self, info: &ArrayInfo) -> ListSchema {
		let item = self.resolve_field(info.item_info(), info.item_ty().path());
		ListSchema {
			item: Box::new(item),
			min_items: Some(info.capacity()),
			max_items: Some(info.capacity()),
			unique: false,
		}
	}

	fn map_schema(&mut self, info: &MapInfo) -> MapSchema {
		let value =
			self.resolve_field(info.value_info(), info.value_ty().path());
		MapSchema::uniform(value)
	}

	fn enum_schema(
		&mut self,
		info: &EnumInfo,
		description: Option<SmolStr>,
	) -> ValueSchema {
		// Treat `Option<T>` specially: an optional wrapper over the inner schema, so a
		// null or missing value validates while a present value is typed as `T`.
		if matches!(generic_parts(info.type_path()), Some(("Option", _)))
			&& let Some(VariantInfo::Tuple(some_info)) = info.variant("Some")
			&& let Some(field) = some_info.field_at(0)
		{
			return ValueSchema::Optional(Box::new(
				self.resolve_field(field.type_info(), field.type_path()),
			));
		}

		let variants = info
			.iter()
			.map(|variant| match variant {
				VariantInfo::Unit(variant) => VariantSchema {
					name: SmolStr::from(variant.name()),
					payload: None,
				},
				VariantInfo::Tuple(variant) => {
					if variant.field_len() == 1 {
						let field = variant.field_at(0).expect("len == 1");
						VariantSchema {
							name: SmolStr::from(variant.name()),
							payload: Some(self.resolve_field(
								field.type_info(),
								field.type_path(),
							)),
						}
					} else {
						let fields = variant
							.iter()
							.map(|field| self.unnamed_field_schema(field))
							.collect();
						VariantSchema {
							name: SmolStr::from(variant.name()),
							payload: Some(ValueSchema::Tuple(TupleSchema {
								name: None,
								description: None,
								fields,
							})),
						}
					}
				}
				VariantInfo::Struct(variant) => {
					let fields = variant
						.iter()
						.map(|field| self.named_field_schema(field))
						.collect();
					VariantSchema {
						name: SmolStr::from(variant.name()),
						payload: Some(ValueSchema::Struct(StructSchema {
							name: None,
							description: None,
							allow_additional: false,
							fields,
						})),
					}
				}
			})
			.collect();
		ValueSchema::Enum(EnumSchema {
			name: Some(type_name(info.type_path_table())),
			description,
			variants,
		})
	}
}

fn set_schema(info: &SetInfo) -> ListSchema {
	let item = type_path_schema(info.value_ty().path());
	ListSchema {
		item: Box::new(item),
		min_items: None,
		max_items: None,
		unique: true,
	}
}

/// The schema a type declares for its serialized form,
/// `#[reflect(@ValueSchema::string_format(StringFormat::AtUri))]`, where that
/// form is not its reflected shape: an `AtUri` reflects as its parts and
/// serializes as one string.
fn declared_schema(type_info: &TypeInfo) -> Option<&ValueSchema> {
	match type_info {
		TypeInfo::Struct(info) => info.get_attribute::<ValueSchema>(),
		TypeInfo::TupleStruct(info) => info.get_attribute::<ValueSchema>(),
		TypeInfo::Enum(info) => info.get_attribute::<ValueSchema>(),
		_ => None,
	}
}

/// The name a named type's schema carries: its def id, else its short path
/// for a type no def id names.
fn type_name(table: &bevy::reflect::TypePathTable) -> SmolStr {
	match DefId::computed(table, None) {
		Ok(Some(def)) => def.as_str().into(),
		_ => table.short_path().into(),
	}
}

/// The type's own doc comment, the type-level twin of a field's description.
#[cfg(feature = "bevy_reflect_documentation")]
fn type_docs(type_info: &TypeInfo) -> Option<SmolStr> {
	type_info.docs().map(doc_text)
}

/// A doc comment as prose, the space `///` leaves before each line removed.
#[cfg_attr(not(feature = "bevy_reflect_documentation"), allow(dead_code))]
fn doc_text(docs: &str) -> SmolStr {
	docs.lines()
		.map(|line| line.strip_prefix(' ').unwrap_or(line))
		.collect::<Vec<_>>()
		.join("\n")
		.trim()
		.into()
}
#[cfg(not(feature = "bevy_reflect_documentation"))]
fn type_docs(_type_info: &TypeInfo) -> Option<SmolStr> { None }

/// The schema for a type known only by its path: an opaque type, or a field
/// whose type carries no [`TypeInfo`].
///
/// The standard containers are recognized by base name, so a `Vec<String>` with
/// no type info still lowers to a list of strings rather than losing its shape.
/// An unrecognized type is [`ValueSchema::Any`], the "nothing is known about
/// this" schema: a `Null` would instead reject every non-null value the type
/// actually holds.
fn type_path_schema(type_path: &str) -> ValueSchema {
	match generic_parts(type_path) {
		Some(("Option", inner)) => {
			return ValueSchema::Optional(Box::new(type_path_schema(inner)));
		}
		Some(("Vec", inner)) => {
			return ValueSchema::List(ListSchema {
				item: Box::new(type_path_schema(inner)),
				min_items: None,
				max_items: None,
				unique: false,
			});
		}
		Some(("HashSet" | "BTreeSet", inner)) => {
			return ValueSchema::List(ListSchema {
				item: Box::new(type_path_schema(inner)),
				min_items: None,
				max_items: None,
				unique: true,
			});
		}
		Some(("HashMap" | "BTreeMap", args)) => {
			return ValueSchema::Map(MapSchema::uniform(type_path_schema(
				map_value_arg(args),
			)));
		}
		_ => {}
	}
	let short = type_path
		.rsplit("::")
		.next()
		.unwrap_or(type_path)
		.trim_start_matches('&');
	match short {
		// `Duration` reflects as opaque but is authored as a unit-suffixed string
		// (eg `"30s"`), coerced by `scalar_to_reflect`, so validate it as a string;
		// the dates, `Version`, `VersionReq`, `Uuid` and `Url` are opaque, carrying
		// no attribute to declare a form with, and serialize as their written
		// strings; a `PrecisionDate` has no `datetime` format, since a partial
		// date is not one.
		"String" | "str" | "char" | "Cow<str>" | "PathBuf" | "OsString"
		| "SmolStr" | "SmolPath" | "FwdPath" | "AbsPath" | "WsPath"
		| "Duration" | "Date" | "PrecisionDate" | "YearMonth" | "Year"
		| "Version" | "VersionReq" | "Uuid" | "Url" => {
			ValueSchema::String(StringSchema::default())
		}
		// beet's own, any value under each key
		"Map" | "EntityBody" => ValueSchema::Map(default()),
		// a narrow width bounds its kind, so a value outside it is refused
		// rather than truncated
		"u8" => ValueSchema::U64(U64Schema::bounded(
			None,
			Some(u8::MAX as u64),
			None,
		)),
		"u16" => ValueSchema::U64(U64Schema::bounded(
			None,
			Some(u16::MAX as u64),
			None,
		)),
		"u32" => ValueSchema::U64(U64Schema::bounded(
			None,
			Some(u32::MAX as u64),
			None,
		)),
		"u64" | "u128" | "usize" => ValueSchema::U64(U64Schema::default()),
		"i8" => ValueSchema::I64(I64Schema::bounded(
			Some(i8::MIN as i64),
			Some(i8::MAX as i64),
			None,
		)),
		"i16" => ValueSchema::I64(I64Schema::bounded(
			Some(i16::MIN as i64),
			Some(i16::MAX as i64),
			None,
		)),
		"i32" => ValueSchema::I64(I64Schema::bounded(
			Some(i32::MIN as i64),
			Some(i32::MAX as i64),
			None,
		)),
		"i64" | "i128" | "isize" => ValueSchema::I64(I64Schema::default()),
		"f32" | "f64" => ValueSchema::F64(F64Schema::default()),
		"bool" => ValueSchema::Bool(BoolSchema::default()),
		// a node reference, not a number: its own kind so it remaps through the
		// entity map and a UI renders a picker.
		"Entity" => ValueSchema::Entity(EntitySchema::default()),
		"()" => ValueSchema::Null,
		_ => ValueSchema::Any,
	}
}

/// The base name and generic arguments of a path like `alloc::vec::Vec<T>`,
/// ie `("Vec", "T")`.
fn generic_parts(type_path: &str) -> Option<(&str, &str)> {
	let path = type_path.trim();
	let open = path.find('<')?;
	let args = path[open + 1..].strip_suffix('>')?;
	Some((path[..open].rsplit("::").next()?, args))
}

/// The value argument of a map's `K, V` argument list, splitting at the one
/// comma that is not itself inside a generic.
fn map_value_arg(args: &str) -> &str {
	let mut depth = 0;
	for (idx, char) in args.char_indices() {
		match char {
			'<' => depth += 1,
			'>' => depth -= 1,
			',' if depth == 0 => return args[idx + 1..].trim(),
			_ => {}
		}
	}
	args.trim()
}

/// Whether a field must be present: everything but an `Option`, which is
/// [`ValueSchema::Optional`] and validates when absent or null.
fn is_required_field(type_path: &str) -> bool {
	!matches!(generic_parts(type_path), Some(("Option", _)))
}

/// `schema` with the [`NumberBounds`] a field declares as a reflect attribute,
/// `#[reflect(@NumberBounds::range(0., 1.))]`, the reflected spelling of JSON
/// Schema's `minimum`, `maximum` and `multipleOf`.
///
/// A bound that cannot apply to the field's type (a string field, a fractional
/// bound on an integer) is a mistake in the type's declaration, which a schema
/// walk has no caller to return to, so it is warned of and the field stays
/// unbounded.
fn bounded(schema: ValueSchema, field: &NamedField) -> ValueSchema {
	let Some(bounds) = field.get_attribute::<NumberBounds>() else {
		return schema;
	};
	match bounds.apply(schema.clone()) {
		Ok(bounded) => bounded,
		Err(err) => {
			warn!("the bounds on field `{}`: {err}", field.name());
			schema
		}
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	#[derive(Reflect)]
	#[allow(dead_code)]
	struct UserProfile {
		name: String,
		age: u32,
		email: Option<String>,
	}

	#[derive(Reflect)]
	#[allow(dead_code)]
	enum Status {
		Active,
		Banned,
		Pending(String),
	}

	/// A self-referential tree type, the schema cycle case.
	#[derive(Default, Reflect)]
	struct Node {
		#[allow(dead_code)]
		label: String,
		#[allow(dead_code)]
		children: Vec<Node>,
	}

	/// A field whose type carries no [`TypeInfo`] is known only by its path, and
	/// the standard containers still lower to their shape rather than to `Any`.
	#[crate::test]
	fn a_type_path_alone_still_names_a_shape() {
		use super::type_path_schema;
		type_path_schema("alloc::string::String")
			.xpect_eq(ValueSchema::String(default()));
		type_path_schema("smol_str::SmolStr")
			.xpect_eq(ValueSchema::String(default()));
		type_path_schema("core::time::Duration")
			.xpect_eq(ValueSchema::String(default()));
		type_path_schema("uuid::Uuid").xpect_eq(ValueSchema::String(default()));
		type_path_schema("u32").xpect_eq(ValueSchema::U64(U64Schema::bounded(
			None,
			Some(u32::MAX as u64),
			None,
		)));
		type_path_schema("i64").xpect_eq(ValueSchema::I64(default()));
		type_path_schema("f64").xpect_eq(ValueSchema::F64(default()));
		type_path_schema("bool").xpect_eq(ValueSchema::Bool(default()));
		type_path_schema("()").xpect_eq(ValueSchema::Null);
		type_path_schema("bevy_ecs::entity::Entity")
			.xpect_eq(ValueSchema::Entity(default()));
		// nothing is known about an unregistered opaque type, which is `Any`
		// rather than a `Null` that would reject every value it holds
		type_path_schema("example_crate::ExampleCustomType")
			.xpect_eq(ValueSchema::Any);

		type_path_schema("alloc::vec::Vec<alloc::string::String>").xpect_eq(
			ValueSchema::List(ListSchema {
				item: Box::new(ValueSchema::String(default())),
				min_items: None,
				max_items: None,
				unique: false,
			}),
		);
		type_path_schema("std::collections::HashSet<u32>").xpect_eq(
			ValueSchema::List(ListSchema {
				item: Box::new(ValueSchema::of::<u32>()),
				min_items: None,
				max_items: None,
				unique: true,
			}),
		);
		// the value type is what a map validates, past the key argument
		type_path_schema("bevy::platform::collections::HashMap<String, bool>")
			.xpect_eq(ValueSchema::Map(MapSchema::uniform(ValueSchema::Bool(
				default(),
			))));
		type_path_schema("core::option::Option<bool>").xpect_eq(
			ValueSchema::Optional(Box::new(ValueSchema::Bool(default()))),
		);
	}

	/// A [`Value`] admits any json, its serde form, rather than the tagged shape
	/// of the enum it reflects as, wherever it is met in a walk.
	#[crate::test]
	fn a_value_admits_anything() {
		ValueSchema::of::<Value>().xpect_eq(ValueSchema::Any);
		ValueSchema::of::<Vec<Value>>().xpect_eq(ValueSchema::List(
			ListSchema {
				item: Box::new(ValueSchema::Any),
				min_items: None,
				max_items: None,
				unique: false,
			},
		));
	}

	/// Only an `Option` may be absent; the check reads the path because a field
	/// is asked about before its type is walked.
	#[crate::test]
	fn only_an_option_field_is_optional() {
		use super::is_required_field;
		is_required_field("alloc::string::String").xpect_true();
		is_required_field("i32").xpect_true();
		is_required_field("core::option::Option<String>").xpect_false();
		is_required_field("Option<i32>").xpect_false();
	}

	#[crate::test]
	fn primitive_schemas() {
		matches!(ValueSchema::of::<bool>(), ValueSchema::Bool(_)).xpect_true();
		matches!(ValueSchema::of::<i32>(), ValueSchema::I64(_)).xpect_true();
		matches!(ValueSchema::of::<u32>(), ValueSchema::U64(_)).xpect_true();
		matches!(ValueSchema::of::<f32>(), ValueSchema::F64(_)).xpect_true();
		matches!(ValueSchema::of::<String>(), ValueSchema::String(_))
			.xpect_true();
		matches!(ValueSchema::of::<()>(), ValueSchema::Null).xpect_true();
	}

	#[crate::test]
	fn struct_schema_from_type_info() {
		let schema = ValueSchema::of::<UserProfile>();
		let ValueSchema::Struct(schema) = schema else {
			panic!("expected struct schema");
		};
		schema.fields.len().xpect_eq(3);
		schema.fields[0].key.as_str().xpect_eq("name");
		schema.fields[0].required.xpect_true();
		// Option<String> is represented by an optional, non-required field.
		schema.fields[2].key.as_str().xpect_eq("email");
		schema.fields[2].required.xpect_false();
	}

	#[crate::test]
	fn enum_schema_from_type_info() {
		let schema = ValueSchema::of::<Status>();
		let ValueSchema::Enum(schema) = schema else {
			panic!("expected enum schema");
		};
		schema.variants.len().xpect_eq(3);
		schema.variants[0].name.as_str().xpect_eq("Active");
		schema.variants[0].payload.is_none().xpect_true();
		schema.variants[2].name.as_str().xpect_eq("Pending");
		schema.variants[2].payload.is_some().xpect_true();
	}

	#[crate::test]
	fn optional_schema_built_for_option_field() {
		let schema = ValueSchema::of::<UserProfile>();
		let ValueSchema::Struct(struct_schema) = schema else {
			panic!("expected struct schema");
		};
		// `email: Option<String>` is an Optional wrapper over String.
		let email = &struct_schema.fields[2];
		matches!(email.schema, ValueSchema::Optional(_)).xpect_true();
	}

	/// A struct holding an entity reference lowers the field to the entity kind,
	/// so a form generated from the type knows to render a picker.
	#[crate::test]
	fn entity_field_lowers_to_the_entity_kind() {
		#[derive(Reflect)]
		#[allow(dead_code)]
		struct Link {
			target: Entity,
		}
		let ValueSchema::Struct(schema) = ValueSchema::of::<Link>() else {
			panic!("expected struct schema");
		};
		schema.fields[0]
			.schema
			.clone()
			.xpect_eq(ValueSchema::Entity(default()));
	}

	#[crate::test]
	fn recursive_type_lowers_to_reference() {
		let ValueSchema::Struct(schema) = ValueSchema::of::<Node>() else {
			panic!("expected struct schema");
		};
		// the recursive `children` list item is a reference by def id, not a
		// cycle
		let children = schema
			.fields
			.iter()
			.find(|field| field.key == "children")
			.unwrap();
		let ValueSchema::List(list) = &children.schema else {
			panic!("expected list schema");
		};
		list.item.as_ref().xpect_eq(ValueSchema::type_ref::<Node>());
	}

	/// A color field, bare or optional, names the color schema, which is the
	/// color space enum it is stored as.
	#[cfg(feature = "bevy_color")]
	#[crate::test]
	fn a_color_names_its_schema() {
		#[derive(Reflect)]
		#[allow(dead_code)]
		struct Swatch {
			color: bevy::color::Color,
			accent: Option<bevy::color::Color>,
		}
		let ValueSchema::Struct(schema) = ValueSchema::of::<Swatch>() else {
			panic!("expected struct schema");
		};
		let color = ValueSchema::reference(ValueSchema::COLOR);
		schema.fields[0].schema.clone().xpect_eq(color.clone());
		schema.fields[1]
			.schema
			.clone()
			.xpect_eq(ValueSchema::Optional(Box::new(color)));
		let ValueSchema::Enum(color) = ValueSchema::color() else {
			panic!("expected enum schema");
		};
		color.variants[0].name.as_str().xpect_eq("Srgba");
	}
}
