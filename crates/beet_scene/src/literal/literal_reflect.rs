//! Literal-to-reflected-value resolution, with type inference.
//!
//! A [`DataLiteral`] becomes a `Box<dyn PartialReflect>`, inferring its concrete
//! type from the target field's [`TypeInfo`]: a `{x:0,y:0,z:2}` on a `Vec3` field
//! builds a `Vec3`, `Center` infers the enum variant, and `0` coerces to `0.0f32`
//! when the field is `f32`. Every dynamic value calls `set_represented_type` with
//! the target's `'static` `TypeInfo`, so `from_reflect`/`apply` resolve the
//! concrete type downstream.
//!
//! The dispatch and the registry lookups live here; the coercions each arm
//! reaches are [`super::scalar`] and [`super::composite`].

use super::LiteralValues;
use super::composite::*;
use super::scalar::*;
use beet_core::prelude::*;
use bevy::reflect::PartialReflect;
use bevy::reflect::TypeInfo;
use bevy::reflect::TypeRegistration;
use bevy::reflect::TypeRegistry;
use bevy::reflect::enums::DynamicEnum;
use bevy::reflect::enums::DynamicVariant;
use bevy::reflect::tuple::DynamicTuple;

/// Resolves a `$entity:name` entity reference to a concrete (possibly forward-mapped)
/// [`Entity`], threaded through nested literals so a spread component's
/// `Entity`-typed field resolves through the one entity model.
pub(crate) type EntityResolver<'a> = &'a mut dyn FnMut(&str) -> Entity;

/// A [`DataLiteral`] resolved to a reflected value, its type inferred from
/// the target's [`TypeInfo`].
pub struct LiteralReflect;

impl LiteralReflect {
	/// Resolve `literal` to a reflected value against `field_info` (the target
	/// field's [`TypeInfo`], when known), looking nested types up in `registry` and
	/// resolving any nested `$entity:name` through `resolver`.
	pub fn resolve(
		literal: &DataLiteral,
		field_info: Option<&'static TypeInfo>,
		registry: &TypeRegistry,
		resolver: EntityResolver,
	) -> Result<Box<dyn PartialReflect>> {
		// an `Option<T>` target wraps a plain value into `Some`: `title="x"` on an
		// `Option<String>` field resolves to `Some("x")`, and a `null` is
		// `None`. An explicit `Some`/`None` literal falls through to the
		// ordinary enum path.
		if let Some(some_info) =
			field_info.and_then(reflect_ext::option_some_inner)
			&& !is_option_literal(literal)
		{
			if matches!(literal, DataLiteral::Scalar(Value::Null)) {
				let mut option = DynamicEnum::new("None", DynamicVariant::Unit);
				option.set_represented_type(field_info);
				return Ok(Box::new(option));
			}
			let inner = LiteralReflect::resolve(
				literal,
				Some(some_info),
				registry,
				resolver,
			)?;
			let mut tuple = DynamicTuple::default();
			tuple.insert_boxed(inner);
			let mut option =
				DynamicEnum::new("Some", DynamicVariant::Tuple(tuple));
			option.set_represented_type(field_info);
			return Ok(Box::new(option));
		}
		// a type reading its literal whole takes it first, as authored
		if let Some(info) = field_info
			&& let Some(parsed) =
				LiteralParser::parse_literal_type(info.type_id(), literal)?
		{
			return Ok(parsed);
		}
		// a `Value` target takes the literal as data whatever its shape, so a
		// field holding arbitrary JSON (a tool call's arguments) is authored as
		// `{path:"a.txt", bytes:[104]}` rather than as an escaped string
		if let Some(info) = field_info
			&& info.type_id() == core::any::TypeId::of::<Value>()
		{
			return Ok(Box::new(LiteralValues::plain(literal)?));
		}
		// a map is data too, ie an `Instance`'s props
		if let Some(info) = field_info
			&& info.is::<Map>()
			&& let Value::Map(map) = LiteralValues::plain(literal)?
		{
			return Ok(Box::new(map));
		}
		// a named tuple literal wrapping ONE scalar (`<Name("x")/>`, `{Name("x")}`)
		// reduces to that scalar for a target whose type carries its own authored
		// spelling, so the parser sees the string the markup writes: a `Name`'s
		// hashed inner field cannot be reflect-built field-by-field.
		if let Some(info) = field_info
			&& LiteralParser::get(info.type_id()).is_some()
			&& let Some(value) = tuple_scalar(literal)
		{
			return scalar_to_reflect(value, field_info);
		}
		// an entity written by its key, the form a reference takes as data
		if let Some(info) = field_info
			&& info.is::<Entity>()
			&& let DataLiteral::Scalar(Value::Str(key)) = literal
		{
			return Ok(Box::new(resolver(key)));
		}
		let named = named_shape(literal, field_info);
		match named.as_ref().unwrap_or(literal) {
			DataLiteral::Scalar(value) => scalar_to_reflect(value, field_info),
			DataLiteral::List(items) => {
				list_to_reflect(items, field_info, registry, resolver)
			}
			DataLiteral::Struct(fields) => {
				struct_to_reflect(fields, field_info, registry, resolver)
			}
			DataLiteral::Enum(named) => {
				enum_to_reflect(named, field_info, registry, resolver)
			}
			DataLiteral::EntityRef(name) => {
				entity_ref_to_reflect(name, field_info, resolver)
			}
			DataLiteral::Binding(_) => bevybail!(
				"a binding has no value to author a field from: only an \
				`Instance`'s props take one"
			),
		}
	}
}

/// A literal read back from a plain [`Value`] as the named literal it was
/// written from: `{Rem: 1.0}` for an enum is its variant, a list for a tuple
/// struct its positions, and no fields at all the bare name.
fn named_shape(
	literal: &DataLiteral,
	field_info: Option<&'static TypeInfo>,
) -> Option<DataLiteral> {
	let (name, fields) = match (literal, field_info?) {
		(DataLiteral::Struct(fields), TypeInfo::Enum(info)) => {
			let [(name, payload)] = fields.as_slice() else {
				return None;
			};
			let variant = reflect_ext::variant_by_name(info, name)?;
			let fields = match payload {
				DataLiteral::Struct(fields) => {
					NamedFields::Struct(fields.clone())
				}
				DataLiteral::List(items) => NamedFields::Tuple(items.clone()),
				payload => NamedFields::Tuple(vec![payload.clone()]),
			};
			(variant.name().into(), fields)
		}
		// a type with its own spelling reads a list itself
		(DataLiteral::List(_), info)
			if LiteralParser::get(info.type_id()).is_some() =>
		{
			return None;
		}
		// a struct named as it was authored, `{Nested: {order: 1}}`
		(DataLiteral::Struct(fields), TypeInfo::Struct(info)) => {
			let [(name, DataLiteral::Struct(inner))] = fields.as_slice() else {
				return None;
			};
			if info.field(name).is_some()
				|| info.type_path_table().short_path() != name.as_str()
			{
				return None;
			}
			return Some(DataLiteral::Struct(inner.clone()));
		}
		// a newtype of an enum named with its variant, ie a `[Layout]` section
		(
			DataLiteral::Enum(NamedLiteral {
				name,
				fields: NamedFields::Struct(fields),
			}),
			TypeInfo::TupleStruct(info),
		) if info.field_len() == 1
			&& matches!(
				(fields.as_slice(), info.field_at(0)?.type_info()?),
				([(variant, _)], TypeInfo::Enum(inner))
					if inner.variant(variant).is_some()
			) =>
		{
			(
				name.clone(),
				NamedFields::Tuple(vec![DataLiteral::Struct(fields.clone())]),
			)
		}
		(DataLiteral::List(items), TypeInfo::TupleStruct(info)) => (
			info.type_path_table().short_path().into(),
			NamedFields::Tuple(items.clone()),
		),
		// a struct read from its fields in order, as serde reads one from a
		// sequence, ie a `Vec2` from `[1, 2]`
		(DataLiteral::List(items), TypeInfo::Struct(info))
			if items.len() == info.field_len() =>
		{
			(
				info.type_path_table().short_path().into(),
				NamedFields::Struct(
					info.field_names()
						.iter()
						.zip(items)
						.map(|(name, item)| ((*name).into(), item.clone()))
						.collect(),
				),
			)
		}
		(DataLiteral::Struct(fields), TypeInfo::TupleStruct(info))
			if fields.is_empty() =>
		{
			(
				info.type_path_table().short_path().into(),
				NamedFields::Unit,
			)
		}
		_ => return None,
	};
	Some(DataLiteral::Enum(NamedLiteral { name, fields }))
}

/// Resolve a `$entity:name` to the entity a field holds, or against an enum with one
/// variant holding an [`Entity`], to that variant: a field that takes either a
/// value or a reference to a declaration authors both bare, ie
/// `<StoreSync src="fs:site/assets" dest=$entity:assets/>`.
fn entity_ref_to_reflect(
	name: &str,
	field_info: Option<&'static TypeInfo>,
	resolver: EntityResolver,
) -> Result<Box<dyn PartialReflect>> {
	let Some(TypeInfo::Enum(info)) = field_info else {
		return Ok(Box::new(resolver(name)));
	};
	match entity_variant(info) {
		Some(variant) => Ok(newtype_variant(
			variant,
			field_info,
			Box::new(resolver(name)),
		)),
		// a bare entity would miss in `from_reflect` and leave the default
		None => bevybail!(
			"`$entity:{name}` names no one variant of `{}` holding an entity: write \
			 the variant, ie `Variant($entity:{name})`",
			info.type_path()
		),
	}
}

/// Whether a literal already names an `Option` variant (`Some`/`None`).
fn is_option_literal(literal: &DataLiteral) -> bool {
	matches!(literal, DataLiteral::Enum(named) if named.name == "Some" || named.name == "None")
}

/// The scalar a single-item named tuple literal wraps (`Name("x")`). `None` for
/// any other shape, which falls through to the ordinary path.
fn tuple_scalar(literal: &DataLiteral) -> Option<&Value> {
	let DataLiteral::Enum(named) = literal else {
		return None;
	};
	match &named.fields {
		NamedFields::Tuple(items) if items.len() == 1 => match &items[0] {
			DataLiteral::Scalar(value) => Some(value),
			_ => None,
		},
		_ => None,
	}
}

/// Resolve a `Type::Variant` spread name (eg `SteerTarget::Entity`) to the
/// *enum's* registration, so a `{SteerTarget::Entity($entity:cheese)}` spread builds
/// the variant through [`enum_to_reflect`] (which reduces the qualified name to
/// its last segment). `None` when the prefix is not a registered enum carrying
/// that variant, so a genuine miss still falls through to the unknown-name path.
pub(crate) fn enum_variant_registration<'a>(
	registry: &'a TypeRegistry,
	name: &str,
) -> Option<&'a TypeRegistration> {
	let (type_name, variant) = name.rsplit_once("::")?;
	let registration = reflect_ext::registration_by_name(registry, type_name)?;
	let TypeInfo::Enum(enum_info) = registration.type_info() else {
		return None;
	};
	enum_info.variant(variant).is_some().then_some(registration)
}

#[cfg(test)]
mod test {
	use super::*;
	use beet_core::prelude::reflect_ext::registration_by_name;
	use bevy::reflect::FromReflect;
	use bevy::reflect::Typed;

	/// A `GlobFilter` field takes the allowlist a human writes, as a list or as
	/// a bare string: the shorthand for the common case, an allowlist.
	#[beet_core::test]
	fn coerces_patterns_to_a_glob_filter() {
		#[derive(Reflect, PartialEq, Debug, Default)]
		struct Exposure {
			read: GlobFilter,
		}
		let expected = GlobFilter::default().with_include("guestbook.*");
		resolve::<Exposure>(DataLiteral::Enum(NamedLiteral {
			name: "Exposure".into(),
			fields: NamedFields::Struct(vec![(
				"read".into(),
				DataLiteral::List(vec![DataLiteral::Scalar(Value::Str(
					"guestbook.*".into(),
				))]),
			)]),
		}))
		.xpect_eq(Exposure {
			read: expected.clone(),
		});
		resolve::<Exposure>(DataLiteral::Enum(NamedLiteral {
			name: "Exposure".into(),
			fields: NamedFields::Struct(vec![(
				"read".into(),
				DataLiteral::Scalar(Value::Str("guestbook.*".into())),
			)]),
		}))
		.xpect_eq(Exposure { read: expected });
	}

	/// A bare variant name spells a tuple variant carrying only `()`, as an
	/// `Outcome::Fail(())` does: `value=Fail` once built a passing leaf, the
	/// name missing every unit variant and the field keeping its default.
	#[beet_core::test]
	fn spells_a_unit_carrying_tuple_variant_by_name() {
		#[derive(Reflect, PartialEq, Debug, Default)]
		enum Verdict {
			#[default]
			Pass,
			Fail(()),
		}
		#[derive(Reflect, PartialEq, Debug, Default)]
		struct Leaf {
			value: Verdict,
		}
		resolve::<Leaf>(DataLiteral::Enum(NamedLiteral {
			name: "Leaf".into(),
			fields: NamedFields::Struct(vec![(
				"value".into(),
				DataLiteral::Scalar(Value::Str("Fail".into())),
			)]),
		}))
		.xpect_eq(Leaf {
			value: Verdict::Fail(()),
		});
	}

	/// A `Value` field takes any literal as data: a struct literal is a map,
	/// a list a list, so arbitrary JSON authors as markup.
	#[beet_core::test]
	fn lowers_any_literal_into_a_value_field() {
		#[derive(Reflect, PartialEq, Debug, Default)]
		struct Call {
			arguments: Value,
		}
		resolve::<Call>(DataLiteral::Enum(NamedLiteral {
			name: "Call".into(),
			fields: NamedFields::Struct(vec![(
				"arguments".into(),
				DataLiteral::Struct(vec![(
					"bytes".into(),
					DataLiteral::List(vec![DataLiteral::Scalar(Value::Int(
						104,
					))]),
				)]),
			)]),
		}))
		.xpect_eq(Call {
			arguments: Value::Map(
				[("bytes".into(), Value::List(vec![Value::Int(104)]))]
					.into_iter()
					.collect(),
			),
		});
	}

	/// The two-list form: a `GlobFilter` struct literal names either list, each
	/// pattern coercing from its string, so a denylist authors as directly as an
	/// allowlist (`{filter:{exclude:["blog/**"]}}`). The includes lead and the
	/// excludes ride last, which is what the two words mean under the filter's
	/// last-match-wins.
	#[beet_core::test]
	fn coerces_a_glob_filter_struct_literal() {
		#[derive(Reflect, PartialEq, Debug, Default)]
		struct Discovery {
			filter: GlobFilter,
		}
		resolve::<Discovery>(DataLiteral::Enum(NamedLiteral {
			name: "Discovery".into(),
			fields: NamedFields::Struct(vec![(
				"filter".into(),
				DataLiteral::Enum(NamedLiteral {
					name: "GlobFilter".into(),
					fields: NamedFields::Struct(vec![(
						"exclude".into(),
						DataLiteral::List(vec![DataLiteral::Scalar(
							Value::Str("blog/**".into()),
						)]),
					)]),
				}),
			)]),
		}))
		.xpect_eq(Discovery {
			filter: GlobFilter::default().with_exclude("blog/**"),
		});
		// ..and unnamed, the form a colocated field spread authors
		// (`{StoreSync{filter:{exclude:["*/blobs/*"]}}}`)
		resolve::<Discovery>(DataLiteral::Struct(vec![(
			"filter".into(),
			DataLiteral::Struct(vec![(
				"exclude".into(),
				DataLiteral::List(vec![DataLiteral::Scalar(Value::Str(
					"blog/**".into(),
				))]),
			)]),
		)]))
		.xpect_eq(Discovery {
			filter: GlobFilter::default().with_exclude("blog/**"),
		});
	}

	/// An order the two words cannot express is authored as the rules
	/// themselves, which the parser declines so they build structurally.
	#[beet_core::test]
	fn coerces_glob_filter_rules() {
		#[derive(Reflect, PartialEq, Debug, Default)]
		struct RuleDiscovery {
			filter: GlobFilter,
		}
		let rule = |name: &str, pattern: &str| {
			DataLiteral::Enum(NamedLiteral {
				name: name.into(),
				fields: NamedFields::Tuple(vec![DataLiteral::Scalar(
					Value::Str(pattern.into()),
				)]),
			})
		};
		resolve::<RuleDiscovery>(DataLiteral::Enum(NamedLiteral {
			name: "RuleDiscovery".into(),
			fields: NamedFields::Struct(vec![(
				"filter".into(),
				DataLiteral::Enum(NamedLiteral {
					name: "GlobFilter".into(),
					fields: NamedFields::Struct(vec![(
						"rules".into(),
						DataLiteral::List(vec![
							rule("Exclude", "logs/*"),
							rule("Include", "logs/keep.txt"),
						]),
					)]),
				}),
			)]),
		}))
		.xpect_eq(RuleDiscovery {
			filter: GlobFilter::default()
				.with_exclude("logs/*")
				.with_include("logs/keep.txt"),
		});
	}

	/// A struct literal naming a field the target does not have is an error
	/// naming both, never a value that quietly drops it: a declaration written
	/// against a field that has since moved must fail rather than do something
	/// else (a sync's `paths:".."` once synced a whole checkout).
	#[beet_core::test]
	fn an_unknown_field_is_refused() {
		#[derive(Reflect, PartialEq, Debug, Default)]
		struct Sync {
			delete: bool,
		}
		let registry = TypeRegistry::default();
		let mut resolver = |_: &str| Entity::PLACEHOLDER;
		LiteralReflect::resolve(
			&DataLiteral::Enum(NamedLiteral {
				name: "Sync".into(),
				fields: NamedFields::Struct(vec![
					("delete".into(), DataLiteral::Scalar(Value::Bool(true))),
					(
						"paths".into(),
						DataLiteral::Scalar(Value::Str("main.bsx".into())),
					),
				]),
			}),
			Some(Sync::type_info()),
			&registry,
			&mut resolver,
		)
		.unwrap_err()
		.to_string()
		.xpect_contains("`Sync` has no field `paths`");
	}

	/// The literal's form must match the target's: a tuple struct is written
	/// positionally and a named-field struct by name, and the other form is an
	/// error naming the right spelling rather than an empty patch over the
	/// default.
	///
	/// REGRESSION: `{CloudflareAccount{id:".."}}` against the tuple struct
	/// `CloudflareAccount(SmolStr)` built an account with an EMPTY id, and the
	/// only thing that noticed was a provider field that happened to be
	/// required; an R2 endpoint composed from it would have read
	/// `https://.r2.cloudflarestorage.com` without complaint.
	#[beet_core::test]
	fn a_literal_in_the_wrong_form_is_refused() {
		#[derive(Reflect, PartialEq, Debug, Default)]
		struct Account(SmolStr);
		#[derive(Reflect, PartialEq, Debug, Default)]
		struct Zone {
			domain: SmolStr,
		}
		fn build(
			name: &str,
			fields: NamedFields,
			info: &'static TypeInfo,
		) -> Result<Box<dyn PartialReflect>> {
			let registry = TypeRegistry::default();
			let mut resolver = |_: &str| Entity::PLACEHOLDER;
			LiteralReflect::resolve(
				&DataLiteral::Enum(NamedLiteral {
					name: name.into(),
					fields,
				}),
				Some(info),
				&registry,
				&mut resolver,
			)
		}
		let id = || DataLiteral::Scalar(Value::Str("acct".into()));
		build(
			"Account",
			NamedFields::Struct(vec![("id".into(), id())]),
			Account::type_info(),
		)
		.unwrap_err()
		.to_string()
		.xpect_contains("`Account` is a tuple struct")
		.xpect_contains("`Account(..)`")
		.xpect_contains("`id`");
		build(
			"Account",
			NamedFields::Tuple(vec![id(), id()]),
			Account::type_info(),
		)
		.unwrap_err()
		.to_string()
		.xpect_contains("`Account` has 1 field(s) and is given 2");
		build("Zone", NamedFields::Tuple(vec![id()]), Zone::type_info())
			.unwrap_err()
			.to_string()
			.xpect_contains("`Zone` has named fields (domain)")
			.xpect_contains("`Zone{domain:..}`");
		// ..and the right form still builds
		resolve::<Account>(DataLiteral::Enum(NamedLiteral {
			name: "Account".into(),
			fields: NamedFields::Tuple(vec![id()]),
		}))
		.xpect_eq(Account("acct".into()));
	}

	/// Fields written for an enum error rather than panicking where a
	/// dynamic struct would represent it, ie a held `Transform{..}` read
	/// against the css `Transform`.
	#[beet_core::test]
	fn fields_for_an_enum_name_it() {
		#[derive(Reflect, PartialEq, Debug, Default)]
		enum Turn {
			#[default]
			None,
			Rotate(f32),
		}
		let registry = TypeRegistry::default();
		let mut resolver = |_: &str| Entity::PLACEHOLDER;
		LiteralReflect::resolve(
			&DataLiteral::Struct(vec![(
				"scale".into(),
				DataLiteral::Scalar(Value::Uint(1)),
			)]),
			Some(Turn::type_info()),
			&registry,
			&mut resolver,
		)
		.unwrap_err()
		.to_string()
		.xpect_contains("`Turn` has no named fields");
	}

	/// A malformed pattern errors rather than panicking inside the glob
	/// validator, since a markup attribute is authored input.
	#[beet_core::test]
	fn a_malformed_glob_pattern_names_itself() {
		#[derive(Reflect, PartialEq, Debug, Default)]
		struct MalformedExposure {
			read: GlobFilter,
		}
		let registry = TypeRegistry::default();
		let mut resolver = |_: &str| Entity::PLACEHOLDER;
		LiteralReflect::resolve(
			&DataLiteral::Scalar(Value::Str("[".into())),
			MalformedExposure::type_info()
				.as_struct()
				.unwrap()
				.field("read")
				.unwrap()
				.type_info(),
			&registry,
			&mut resolver,
		)
		.unwrap_err()
		.to_string()
		.xpect_contains("invalid glob pattern");
	}

	/// A `ValueSchema` field takes the one word a human means, because the type
	/// is reflect-opaque and cannot be built field by field.
	#[beet_core::test]
	fn coerces_a_kind_to_a_value_schema() {
		#[derive(Reflect, PartialEq, Debug, Default)]
		struct Declaration {
			schema: ValueSchema,
		}
		for (source, expected) in [
			("any", ValueSchema::Any),
			("u64", ValueSchema::U64(default())),
			("bytes", ValueSchema::Bytes(default())),
		] {
			resolve::<Declaration>(schema_literal(source))
				.xpect_eq(Declaration { schema: expected });
		}
	}

	/// A shape with more to say than a kind is written as a JSON Schema, which
	/// is the schema language a document author is likeliest to already know.
	#[cfg(feature = "json")]
	#[beet_core::test]
	fn coerces_a_json_schema_to_a_value_schema() {
		#[derive(Reflect, PartialEq, Debug, Default)]
		struct JsonDeclaration {
			schema: ValueSchema,
		}
		let source = r#"{"type":"array","items":{"type":"integer"}}"#;
		resolve::<JsonDeclaration>(schema_literal(source))
			.schema
			.xpect_eq(ValueSchema::from_json(source).unwrap());
	}

	/// A misspelled kind names the ones that exist rather than becoming a
	/// wildcard that quietly validates nothing.
	#[beet_core::test]
	fn an_unknown_schema_names_the_kinds() {
		resolve_err::<ValueSchema>(DataLiteral::Scalar(Value::str("uint64")))
			.xpect_contains("unknown schema")
			.xpect_contains("\"u64\"");
	}

	/// One `schema:` field, as a struct literal targeting it.
	fn schema_literal(source: &str) -> DataLiteral {
		DataLiteral::Enum(NamedLiteral {
			name: "Declaration".into(),
			fields: NamedFields::Struct(vec![(
				"schema".into(),
				DataLiteral::Scalar(Value::Str(source.into())),
			)]),
		})
	}

	/// The message a literal that cannot resolve against `T` reports.
	fn resolve_err<T: Typed>(literal: DataLiteral) -> String {
		LiteralReflect::resolve(
			&literal,
			Some(T::type_info()),
			&TypeRegistry::default(),
			&mut |_: &str| Entity::PLACEHOLDER,
		)
		.unwrap_err()
		.to_string()
	}

	fn resolve<T: FromReflect + Typed>(literal: DataLiteral) -> T {
		let registry = TypeRegistry::default();
		let mut resolver = |_: &str| Entity::PLACEHOLDER;
		let reflected = LiteralReflect::resolve(
			&literal,
			Some(T::type_info()),
			&registry,
			&mut resolver,
		)
		.unwrap();
		T::from_reflect(reflected.as_ref()).unwrap()
	}

	/// A bare number coerces into a single-field tuple-struct newtype (eg
	/// `LinearVelocity(f32)`), so `<SetDrive linear=60>` builds the typed wrapper from a
	/// plain attribute. The stored field takes the number directly, in whatever unit
	/// the newtype stores.
	#[beet_core::test]
	fn coerces_number_to_newtype() {
		#[derive(Reflect, PartialEq, Debug)]
		struct Speed(f32);
		resolve::<Speed>(DataLiteral::Scalar(Value::Float(60.0)))
			.xpect_eq(Speed(60.0));
		resolve::<Speed>(DataLiteral::Scalar(Value::Int(90)))
			.xpect_eq(Speed(90.0));
	}

	/// A plain string coerces into a one-string-field struct, ie a label
	/// reference (`SecretRef`), so `<EnsureSecret secret="db-password"/>`
	/// authors the reference as the label it wraps.
	///
	/// REGRESSION: without the coercion the `String` patch missed the struct
	/// field, `from_reflect` fell back to the type's default, and the block
	/// pointed at the EMPTY label, a deploy that composes `/name/stage/` and
	/// reads someone else's parameter, silently.
	#[beet_core::test]
	fn coerces_string_to_label_ref() {
		#[derive(Reflect, PartialEq, Debug, Default)]
		struct SecretRef {
			label: SmolStr,
		}
		#[derive(Reflect, PartialEq, Debug, Default)]
		struct Owned {
			label: String,
		}
		resolve::<SecretRef>(DataLiteral::Scalar(Value::Str(
			"db-password".into(),
		)))
		.xpect_eq(SecretRef {
			label: "db-password".into(),
		});
		resolve::<Owned>(DataLiteral::Scalar(Value::Str("net".into())))
			.xpect_eq(Owned {
				label: "net".into(),
			});
	}

	/// ..but only a struct that wraps ONE string: a second field means the
	/// string cannot say which one it is, so the coercion must not guess, and
	/// must say so, since a `String` fallthrough would miss in `from_reflect`
	/// and leave the target at its default.
	#[beet_core::test]
	fn does_not_coerce_string_to_a_wider_struct() {
		#[derive(Reflect, PartialEq, Debug, Default)]
		struct Pair {
			label: SmolStr,
			other: SmolStr,
		}
		resolve_err::<Pair>(DataLiteral::Scalar(Value::Str("net".into())))
			.xpect_contains("cannot author")
			.xpect_contains("Pair");
	}

	/// A nested struct literal names only the fields it cares about, the rest
	/// coming from the target's `Default` — in a struct-typed field and in a
	/// list item alike.
	///
	/// REGRESSION: the partial `DynamicStruct` reached `FromReflect`, which
	/// needs every field, so `mailboxes=[{localpart:"probe"}]` produced an
	/// EMPTY list and the declaration silently lost its mailboxes.
	#[beet_core::test]
	fn completes_a_nested_struct_over_its_default() {
		#[derive(Reflect, PartialEq, Debug)]
		struct Item {
			label: SmolStr,
			admin: bool,
		}
		impl Default for Item {
			fn default() -> Self {
				Self {
					label: "none".into(),
					admin: true,
				}
			}
		}
		#[derive(Reflect, PartialEq, Debug, Default)]
		struct Host {
			one: Item,
			many: Vec<Item>,
		}
		// the `Default` data is what the fill reads, so it must be registered
		let mut registry = TypeRegistry::default();
		registry.register::<Item>();
		registry
			.register_type_data::<Item, bevy::reflect::std_traits::ReflectDefault>(
			);
		let mut resolver = |_: &str| Entity::PLACEHOLDER;
		let literal = DataLiteral::Enum(NamedLiteral {
			name: "Host".into(),
			fields: NamedFields::Struct(vec![
				(
					"one".into(),
					DataLiteral::Struct(vec![(
						"label".into(),
						DataLiteral::Scalar(Value::Str("solo".into())),
					)]),
				),
				(
					"many".into(),
					DataLiteral::List(vec![DataLiteral::Struct(vec![(
						"label".into(),
						DataLiteral::Scalar(Value::Str("probe".into())),
					)])]),
				),
			]),
		});
		let reflected = LiteralReflect::resolve(
			&literal,
			Some(Host::type_info()),
			&registry,
			&mut resolver,
		)
		.unwrap();
		Host::from_reflect(reflected.as_ref())
			.unwrap()
			.xpect_eq(Host {
				one: Item {
					label: "solo".into(),
					admin: true,
				},
				many: vec![Item {
					label: "probe".into(),
					admin: true,
				}],
			});
	}

	/// An enum's struct variant has no default to complete from, so a literal
	/// that omits a field is an error naming it rather than a value that
	/// quietly resolves to the target's default.
	#[beet_core::test]
	fn a_partial_enum_variant_is_an_error() {
		#[derive(Reflect, PartialEq, Debug, Default)]
		enum Provider {
			#[default]
			None,
			Zone {
				authority: SmolStr,
				id: SmolStr,
			},
		}
		let complete = DataLiteral::Enum(NamedLiteral {
			name: "Zone".into(),
			fields: NamedFields::Struct(vec![
				(
					"authority".into(),
					DataLiteral::Scalar(Value::Str(
						"beetmania.beet.org".into(),
					)),
				),
				("id".into(), DataLiteral::Scalar(Value::Str("z1".into()))),
			]),
		});
		resolve::<Provider>(complete).xpect_eq(Provider::Zone {
			authority: "beetmania.beet.org".into(),
			id: "z1".into(),
		});

		let partial = DataLiteral::Enum(NamedLiteral {
			name: "Zone".into(),
			fields: NamedFields::Struct(vec![(
				"authority".into(),
				DataLiteral::Scalar(Value::Str("beetmania.beet.org".into())),
			)]),
		});
		let registry = TypeRegistry::default();
		let mut resolver = |_: &str| Entity::PLACEHOLDER;
		LiteralReflect::resolve(
			&partial,
			Some(Provider::type_info()),
			&registry,
			&mut resolver,
		)
		.unwrap_err()
		.to_string()
		.xpect_contains("\"id\"");
	}

	/// A `[a, b, ..]` literal fills an array-typed field (eg an `HttpServer`'s
	/// `host: [u8; 4]` from `{HttpServer{host:[0,0,0,0]}}`), not just a `Vec`.
	#[beet_core::test]
	fn coerces_list_to_array_field() {
		#[derive(Reflect, PartialEq, Debug)]
		struct Server {
			host: [u8; 4],
			ports: Vec<u16>,
		}
		resolve::<Server>(DataLiteral::Enum(NamedLiteral {
			name: "Server".into(),
			fields: NamedFields::Struct(vec![
				(
					"host".into(),
					DataLiteral::List(vec![
						DataLiteral::Scalar(Value::Int(0)),
						DataLiteral::Scalar(Value::Int(0)),
						DataLiteral::Scalar(Value::Int(0)),
						DataLiteral::Scalar(Value::Int(0)),
					]),
				),
				(
					"ports".into(),
					DataLiteral::List(vec![DataLiteral::Scalar(Value::Int(
						8337,
					))]),
				),
			]),
		}))
		.xpect_eq(Server {
			host: [0, 0, 0, 0],
			ports: vec![8337],
		});
	}

	/// REGRESSION: `min=[0, 1]` against a `Vec2` panicked inside
	/// `bevy_reflect`, a list being built for a struct. A list fills a
	/// struct's fields in order, as serde reads one from a sequence, and a
	/// list of another length is refused.
	#[beet_core::test]
	fn coerces_list_to_struct_fields() {
		#[derive(Reflect, PartialEq, Debug)]
		struct Polygon {
			origin: Vec2,
			points: Vec<Vec2>,
		}
		let number = |number| DataLiteral::Scalar(Value::Float(number));
		let point = |x, y| DataLiteral::List(vec![number(x), number(y)]);
		let polygon = |origin| {
			DataLiteral::Enum(NamedLiteral {
				name: "Polygon".into(),
				fields: NamedFields::Struct(vec![
					("origin".into(), origin),
					(
						"points".into(),
						DataLiteral::List(vec![point(0., 1.), point(2., 3.)]),
					),
				]),
			})
		};
		resolve::<Polygon>(polygon(point(4., 5.))).xpect_eq(Polygon {
			origin: Vec2::new(4., 5.),
			points: vec![Vec2::new(0., 1.), Vec2::new(2., 3.)],
		});
		resolve_err::<Polygon>(polygon(DataLiteral::List(vec![number(1.)])))
			.xpect_contains("`Vec2` is no list");
	}

	/// A generic marker whose registered short path keeps its argument
	/// (`GenericMarker<u32>`), to exercise base-name resolution.
	#[derive(Reflect)]
	struct GenericMarker<T: Reflect>(
		#[reflect(ignore)] core::marker::PhantomData<T>,
	);

	/// A bare base name resolves to the sole generic instantiation, so a
	/// `{Repeat}` spread / `<Repeat>` tag finds `Repeat<(), ()>` despite the argument
	/// kept in its short path. Ambiguity (more than one) resolves to nothing
	/// rather than guessing.
	#[beet_core::test]
	fn generic_resolves_by_base_name() {
		let mut registry = TypeRegistry::default();
		registry.register::<GenericMarker<u32>>();
		registration_by_name(&registry, "GenericMarker")
			.unwrap()
			.type_info()
			.type_path()
			.xpect_eq(GenericMarker::<u32>::type_info().type_path());
		// the exact short path still resolves; an unknown name does not
		registration_by_name(&registry, "GenericMarker<u32>").xpect_some();
		registration_by_name(&registry, "Nope").xpect_none();
		// a second instantiation makes the bare name ambiguous
		registry.register::<GenericMarker<bool>>();
		registration_by_name(&registry, "GenericMarker").xpect_none();
	}

	/// A fully-qualified type path resolves a type whose short path is ambiguous
	/// (two registered `Dup`s), where the bare short name resolves to nothing.
	#[beet_core::test]
	fn qualified_type_path_disambiguates() {
		mod outer {
			#[derive(bevy::prelude::Reflect)]
			pub struct Dup;
		}
		#[derive(Reflect)]
		struct Dup;

		let mut registry = TypeRegistry::default();
		registry.register::<Dup>();
		registry.register::<outer::Dup>();
		// the bare short name is ambiguous, so it resolves to nothing
		registration_by_name(&registry, "Dup").xpect_none();
		// each fully-qualified path resolves unambiguously
		registration_by_name(&registry, Dup::type_info().type_path())
			.unwrap()
			.type_info()
			.type_path()
			.xpect_eq(Dup::type_info().type_path());
		registration_by_name(&registry, outer::Dup::type_info().type_path())
			.unwrap()
			.type_info()
			.type_path()
			.xpect_eq(outer::Dup::type_info().type_path());
	}

	/// A string attribute targeting an `AbsPath` field coerces workspace-relative,
	/// so `<FsStore path="assets"/>` resolves under the workspace root (the seam that
	/// replaced the `MountFsStore` string-prop adapter).
	#[cfg(feature = "std")]
	#[beet_core::test]
	fn coerces_string_to_abs_path() {
		resolve::<AbsPath>(DataLiteral::Scalar(Value::str("assets")))
			.xpect_eq(WsPath::from(fwd_path!("assets")).into_abs());
	}

	/// A store uri string coerces to its [`StoreUri`], the one spelling the
	/// `--package` flag and a markup `uri="s3://.."` share, and a malformed one
	/// errors rather than keeping the field's default.
	#[beet_core::test]
	fn coerces_to_store_uri() {
		resolve::<StoreUri>(DataLiteral::Scalar(Value::str("s3://site/docs")))
			.xpect_eq(StoreUri::parse("s3://site/docs").unwrap());
		resolve::<StoreUri>(DataLiteral::Scalar(Value::str("fs:../site")))
			.xpect_eq(StoreUri::parse("fs:../site").unwrap());
	}

	/// A unit-suffixed string coerces to its duration, so a markup `duration="1s"`
	/// authors an `EndInDuration` delay. The unit is required: a bare number or an
	/// unknown unit does not parse, and a malformed value targeting a `Duration`
	/// field is a hard error rather than a silent miss.
	#[beet_core::test]
	fn coerces_to_duration() {
		resolve::<Duration>(DataLiteral::Scalar(Value::str("250ms")))
			.xpect_eq(Duration::from_millis(250));
		resolve::<Duration>(DataLiteral::Scalar(Value::str("2s")))
			.xpect_eq(Duration::from_secs(2));
		resolve::<Duration>(DataLiteral::Scalar(Value::str("1h")))
			.xpect_eq(Duration::from_secs(60 * 60));
		resolve::<Duration>(DataLiteral::Scalar(Value::str("7d")))
			.xpect_eq(Duration::from_secs(7 * 24 * 60 * 60));
		// the unit is required
		Duration::from_human_str("50").xpect_none();
		Duration::from_human_str("50years").xpect_none();
		// a malformed value targeting a `Duration` field errors, rather than
		// silently falling through to a value that cannot apply
		let registry = TypeRegistry::default();
		let mut resolver = |_: &str| Entity::PLACEHOLDER;
		LiteralReflect::resolve(
			&DataLiteral::Scalar(Value::Uint(50)),
			Some(Duration::type_info()),
			&registry,
			&mut resolver,
		)
		.is_err()
		.xpect_true();
	}

	/// A `"true"`/`"false"` string attribute coerces to a `bool` field, so a markup
	/// `home="false"` authors a flag; a non-bool string is a hard error.
	#[beet_core::test]
	fn coerces_to_bool() {
		resolve::<bool>(DataLiteral::Scalar(Value::str("true"))).xpect_eq(true);
		resolve::<bool>(DataLiteral::Scalar(Value::str("false")))
			.xpect_eq(false);
		let registry = TypeRegistry::default();
		let mut resolver = |_: &str| Entity::PLACEHOLDER;
		LiteralReflect::resolve(
			&DataLiteral::Scalar(Value::str("yes")),
			Some(bool::type_info()),
			&registry,
			&mut resolver,
		)
		.is_err()
		.xpect_true();
	}

	/// A numeric string coerces to a numeric field, the quoted twin of the bare
	/// number, so a markup `<HttpServer port="0"/>` authors an `Option<u16>`
	/// port; a non-numeric string targeting a numeric field is a hard error
	/// rather than a silent miss (`from_reflect` would keep the default).
	#[beet_core::test]
	fn coerces_string_to_number() {
		resolve::<u16>(DataLiteral::Scalar(Value::str("0"))).xpect_eq(0);
		resolve::<f32>(DataLiteral::Scalar(Value::str("1.5"))).xpect_eq(1.5);
		resolve::<Option<u16>>(DataLiteral::Scalar(Value::str("8080")))
			.xpect_eq(Some(8080));
		#[derive(Reflect, PartialEq, Debug)]
		struct ParsedSpeed(f32);
		resolve::<ParsedSpeed>(DataLiteral::Scalar(Value::str("60")))
			.xpect_eq(ParsedSpeed(60.0));
		let registry = TypeRegistry::default();
		let mut resolver = |_: &str| Entity::PLACEHOLDER;
		LiteralReflect::resolve(
			&DataLiteral::Scalar(Value::str("nope")),
			Some(u16::type_info()),
			&registry,
			&mut resolver,
		)
		.is_err()
		.xpect_true();
	}

	/// A string names a unit variant of an enum field (`records="IdentityOnly"`),
	/// and a string naming NO variant is an error rather than a fallthrough.
	///
	/// REGRESSION for the second half: the miss fell through to a `String`
	/// patch, `from_reflect` kept the field's default, and a mistyped variant
	/// read as a working declaration — for a `MailRecords` field that is
	/// `All`, ie a cutover-staged mail domain publishing the very records the
	/// stage exists to withhold.
	#[beet_core::test]
	fn a_mistyped_variant_name_errors() {
		#[derive(Debug, Default, PartialEq, Reflect)]
		enum Records {
			#[default]
			All,
			IdentityOnly,
		}
		resolve::<Records>(DataLiteral::Scalar(Value::str("IdentityOnly")))
			.xpect_eq(Records::IdentityOnly);
		// ..and case-insensitively, since a markup attribute is prose: a human
		// writes `records="identityonly"`, the variant is `IdentityOnly`
		resolve::<Records>(DataLiteral::Scalar(Value::str("identityonly")))
			.xpect_eq(Records::IdentityOnly);
		let registry = TypeRegistry::default();
		let mut resolver = |_: &str| Entity::PLACEHOLDER;
		LiteralReflect::resolve(
			&DataLiteral::Scalar(Value::str("identity-only")),
			Some(Records::type_info()),
			&registry,
			&mut resolver,
		)
		.xpect_err();
	}

	/// Two variants that differ only by case are an ambiguity a case-insensitive
	/// match cannot resolve, so it refuses rather than picking the one declared
	/// first. An exact spelling still resolves each of them.
	#[beet_core::test]
	fn an_ambiguous_variant_case_errors() {
		#[derive(Debug, Default, PartialEq, Reflect)]
		#[allow(non_camel_case_types)]
		enum Casing {
			#[default]
			Draft,
			draft,
		}
		resolve::<Casing>(DataLiteral::Scalar(Value::str("draft")))
			.xpect_eq(Casing::draft);
		let registry = TypeRegistry::default();
		let mut resolver = |_: &str| Entity::PLACEHOLDER;
		LiteralReflect::resolve(
			&DataLiteral::Scalar(Value::str("DRAFT")),
			Some(Casing::type_info()),
			&registry,
			&mut resolver,
		)
		.unwrap_err()
		.to_string()
		.xpect_contains("spell one exactly");
	}

	/// A hex string coerces to a `Color` field, bare or wrapped in an `Option`, so
	/// a markup `<Theme primary="#006c4f"/>` authors a color directly. A value
	/// that is not a color errors rather than silently keeping the default.
	#[cfg(feature = "std")]
	#[beet_core::test]
	fn coerces_hex_to_color() {
		use bevy::color::Color;
		use bevy::color::Srgba;
		resolve::<Color>(DataLiteral::Scalar(Value::str("#006c4f")))
			.xpect_eq(Color::Srgba(Srgba::hex("#006c4f").unwrap()));
		resolve::<Option<Color>>(DataLiteral::Scalar(Value::str("#f028a8")))
			.xpect_eq(Some(Color::Srgba(Srgba::hex("#f028a8").unwrap())));
		LiteralReflect::resolve(
			&DataLiteral::Scalar(Value::str("beetroot")),
			Some(Color::type_info()),
			&TypeRegistry::default(),
			&mut |_: &str| Entity::PLACEHOLDER,
		)
		.is_err()
		.xpect_true();
	}

	/// A string coerces to a `Cow<'static, str>` field, so a tuple literal carrying
	/// a string (eg `<LogLike::Message("hi")/>`, whose variant field is a `Cow`)
	/// reflect-applies instead of panicking on the `String`->`Cow` mismatch.
	#[beet_core::test]
	fn coerces_to_cow_str() {
		resolve::<alloc::borrow::Cow<'static, str>>(DataLiteral::Scalar(
			Value::str("hi"),
		))
		.xpect_eq(alloc::borrow::Cow::Borrowed("hi"));
	}

	#[beet_core::test]
	fn wraps_scalar_into_option() {
		resolve::<Option<String>>(DataLiteral::Scalar(Value::str("beet")))
			.xpect_eq(Some("beet".to_string()));
		resolve::<Option<u32>>(DataLiteral::Scalar(Value::Uint(7)))
			.xpect_eq(Some(7));
	}

	/// A `null` authors an absent option, ie `default=null` on an
	/// `Option<String>` field.
	#[beet_core::test]
	fn a_null_is_none() {
		resolve::<Option<String>>(DataLiteral::Scalar(Value::Null))
			.xpect_eq(None);
	}

	#[beet_core::test]
	fn explicit_none_passes_through() {
		resolve::<Option<String>>(DataLiteral::Enum(NamedLiteral {
			name: "None".into(),
			fields: NamedFields::Unit,
		}))
		.xpect_eq(None);
	}

	#[derive(Debug, Default, PartialEq, Reflect)]
	enum Emphasis {
		#[default]
		Low,
		High,
	}

	/// A qualified unit-variant path (`Emphasis::High`) resolves to its variant,
	/// not the enum default, the bug that left a `<Link variant=ButtonVariant::Outlined>`
	/// rendering filled.
	#[beet_core::test]
	fn qualified_unit_variant_resolves() {
		resolve::<Emphasis>(DataLiteral::Enum(NamedLiteral {
			name: "Emphasis::High".into(),
			fields: NamedFields::Unit,
		}))
		.xpect_eq(Emphasis::High);
	}

	/// An enum holding a value or an entity takes both bare: a string its one
	/// valued variant parses, and a `$entity:name` its one entity variant, so a field
	/// naming a store by uri or by declaration is one field.
	#[beet_core::test]
	fn authors_a_value_or_a_reference_bare() {
		#[derive(Reflect, PartialEq, Debug)]
		enum End {
			Uri(StoreUri),
			Store(Entity),
		}
		#[derive(Reflect, PartialEq, Debug, Default)]
		struct BareSync {
			src: Option<End>,
			dest: Option<End>,
		}
		let mut world = World::new();
		let declared = world.spawn_empty().id();
		let registry = TypeRegistry::default();
		let mut resolver = |name: &str| {
			name.xpect_eq("assets");
			declared
		};
		let build =
			|src: DataLiteral, dest: DataLiteral, resolver: EntityResolver| {
				LiteralReflect::resolve(
					&DataLiteral::Enum(NamedLiteral {
						name: "BareSync".into(),
						fields: NamedFields::Struct(vec![
							("src".into(), src),
							("dest".into(), dest),
						]),
					}),
					Some(BareSync::type_info()),
					&registry,
					resolver,
				)
			};
		let string = |text: &str| DataLiteral::Scalar(Value::str(text));
		let reference = || DataLiteral::EntityRef("assets".into());
		let expected = BareSync {
			src: Some(End::Uri(StoreUri::parse("fs:site/assets").unwrap())),
			dest: Some(End::Store(declared)),
		};
		build(string("fs:site/assets"), reference(), &mut resolver)
			.unwrap()
			.xmap(|reflected| {
				BareSync::from_reflect(reflected.as_ref()).unwrap()
			})
			.xpect_eq(expected);
		// the variant spelled out is the same value
		let named = DataLiteral::Enum(NamedLiteral {
			name: "End::Store".into(),
			fields: NamedFields::Tuple(vec![reference()]),
		});
		build(named, reference(), &mut resolver)
			.unwrap()
			.xmap(|reflected| {
				BareSync::from_reflect(reflected.as_ref()).unwrap()
			})
			.xpect_eq(BareSync {
				src: Some(End::Store(declared)),
				dest: Some(End::Store(declared)),
			});
		// a malformed value is the parser's own error
		build(string("nope"), reference(), &mut resolver)
			.unwrap_err()
			.to_string()
			.xpect_contains("unknown store `nope`");
	}

	/// A variant holding a value is spelled in any case, as a unit one is.
	#[beet_core::test]
	fn a_variant_with_a_value_reads_in_any_case() {
		#[derive(Reflect, PartialEq, Debug)]
		enum Ending {
			Done,
			ReplacedBy(SmolStr),
		}
		for name in ["ReplacedBy", "replacedby"] {
			resolve::<Ending>(DataLiteral::Struct(vec![(
				name.into(),
				DataLiteral::Scalar(Value::str("other")),
			)]))
			.xpect_eq(Ending::ReplacedBy("other".into()));
		}
		resolve::<Ending>(DataLiteral::Scalar(Value::str("done")))
			.xpect_eq(Ending::Done);
		// one holding nothing refuses a value rather than dropping it
		resolve_err::<Ending>(DataLiteral::Struct(vec![(
			"done".into(),
			DataLiteral::Scalar(Value::str("other")),
		)]))
		.xpect_contains("`Done` of `Ending` holds nothing");
	}

	/// An enum that cannot tell which variant a bare reference or string is
	/// says so, rather than keeping the field's default.
	#[beet_core::test]
	fn an_ambiguous_reference_is_refused() {
		#[derive(Reflect, PartialEq, Debug)]
		enum Both {
			From(Entity),
			To(Entity),
		}
		#[derive(Reflect, PartialEq, Debug)]
		enum Plain {
			Uri(StoreUri),
		}
		for info in [Both::type_info(), Plain::type_info()] {
			LiteralReflect::resolve(
				&DataLiteral::EntityRef("assets".into()),
				Some(info),
				&TypeRegistry::default(),
				&mut |_: &str| Entity::PLACEHOLDER,
			)
			.unwrap_err()
			.to_string()
			.xpect_contains("Variant($entity:assets)");
		}
		// a string still names a variant of an enum holding no entity
		resolve_err::<Plain>(DataLiteral::Scalar(Value::str("fs:site")))
			.xpect_contains("names no unit variant");
	}

	/// A struct literal authors a reflected map, each name a key, so a
	/// `HashMap` field reads as the `{KEY:"value"}` it is written as.
	#[beet_core::test]
	fn authors_a_reflected_map() {
		#[derive(Reflect, PartialEq, Debug, Default)]
		struct Variables {
			envs: HashMap<SmolStr, SmolStr>,
		}
		resolve::<Variables>(DataLiteral::Enum(NamedLiteral {
			name: "Variables".into(),
			fields: NamedFields::Struct(vec![(
				"envs".into(),
				DataLiteral::Struct(vec![(
					"CARGO_BUILD_JOBS".into(),
					DataLiteral::Scalar(Value::str("4")),
				)]),
			)]),
		}))
		.envs
		.get("CARGO_BUILD_JOBS")
		.cloned()
		.xpect_eq(Some(SmolStr::new("4")));
	}
}
