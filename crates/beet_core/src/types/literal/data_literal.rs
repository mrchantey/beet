//! An authored literal: the value model of beet's value grammar, what markup,
//! frontmatter and every other authored source resolve against a type.
use crate::prelude::*;
use alloc::boxed::Box;

/// A literal in the BSX value grammar, beet's own grammar inspired by bevy's
/// `bsn!` value surface.
#[derive(Debug, Clone, PartialEq)]
pub enum DataLiteral {
	/// A scalar resolved to the field's type, eg `42`, `"text"`, `true`.
	Scalar(Value),
	/// `[a, b, c]`.
	List(Vec<DataLiteral>),
	/// `{ key: value, .. }`.
	Struct(Vec<(SmolStr, DataLiteral)>),
	/// An enum variant, eg `Center`, `Rgb(1,2,3)`, `Point { x: 1 }`.
	Enum(NamedLiteral),
	/// An `$entity:name` reference nested inside a literal, eg an
	/// `Entity`-typed field of a spread component (`Linked{to:$entity:target}`).
	/// Resolved against the one entity model at build time.
	EntityRef(SmolStr),
	/// A binding nested inside a literal, ie a binding valued prop of an
	/// [`Instance`], `props={title:$record:title}`, and nowhere else.
	Binding(Box<BindingExpr>),
}

impl DataLiteral {
	/// What leads a token reference, `$token:Primary`, as written and as the
	/// text it lowers to.
	pub const TOKEN_PREFIX: &str = "$token:";

	/// The literal `$token:name` lowers to, its text, which a value naming
	/// a token reads, ie a paint's.
	pub fn token(name: &str) -> Self {
		Self::Scalar(Value::Str(format!("{}{name}", Self::TOKEN_PREFIX).into()))
	}

	/// The token name `$token:name` text holds, `None` for any other
	/// literal.
	pub fn as_token(&self) -> Option<&str> {
		match self {
			Self::Scalar(Value::Str(text)) => {
				text.strip_prefix(Self::TOKEN_PREFIX)
			}
			_ => None,
		}
	}

	/// The plain [`Value`] of this literal, or `None` for a non-literal (an
	/// entity ref carries no inline value).
	///
	/// Used at build time to resolve an authored literal against its target.
	pub fn value(&self) -> Option<Value> {
		match self {
			DataLiteral::Scalar(value) => Some(value.clone()),
			DataLiteral::List(items) => items
				.iter()
				.map(DataLiteral::value)
				.collect::<Option<Vec<_>>>()
				.map(Value::List),
			DataLiteral::Struct(fields) => {
				let mut map = Map::default();
				for (key, item) in fields {
					map.insert(key.clone(), item.value()?);
				}
				Some(Value::Map(map))
			}
			DataLiteral::Enum(named)
				if matches!(named.fields, NamedFields::Unit) =>
			{
				Some(Value::Str(named.name.clone()))
			}
			DataLiteral::Enum(_)
			| DataLiteral::EntityRef(_)
			| DataLiteral::Binding(_) => None,
		}
	}
}

/// A plain value as the literal that authors it, the inverse of
/// [`DataLiteral::value`]: a list as a [`List`](DataLiteral::List), a map as a
/// [`Struct`](DataLiteral::Struct), anything else a
/// [`Scalar`](DataLiteral::Scalar), so a frontmatter list lands in a `Vec`
/// field as a markup `[a, b]` does.
impl From<Value> for DataLiteral {
	fn from(value: Value) -> Self {
		match value {
			Value::List(items) => {
				Self::List(items.into_iter().map(Self::from).collect())
			}
			Value::Map(map) => Self::Struct(
				map.0
					.into_iter()
					.map(|(key, value)| (key, Self::from(value)))
					.collect(),
			),
			other => Self::Scalar(other),
		}
	}
}

/// A name plus its fields, used for enum variants (`Center`, `Rgb(..)`) and
/// spread components/templates (`ExampleComponent { .. }`). The name disambiguates a
/// bare enum variant from a typed component only at resolution, against the
/// target's `TypeInfo`.
#[derive(Debug, Clone, PartialEq)]
pub struct NamedLiteral {
	/// The variant or type name, eg `Center`, `Rgb`, `ExampleComponent`.
	pub name: SmolStr,
	/// The variant/struct fields.
	pub fields: NamedFields,
}

impl NamedLiteral {
	/// The component `name` with named `fields`, as `Foo{a:1}` authors it, or
	/// bare, as `Foo`, when there are none.
	pub fn component<'a>(
		name: &str,
		fields: impl IntoIterator<Item = (&'a str, DataLiteral)>,
	) -> Self {
		let fields = fields
			.into_iter()
			.map(|(key, value)| (SmolStr::new(key), value))
			.collect::<Vec<_>>();
		Self {
			name: name.into(),
			fields: match fields.is_empty() {
				true => NamedFields::Unit,
				false => NamedFields::Struct(fields),
			},
		}
	}
}

/// The fields of a [`NamedLiteral`]: unit, tuple, or named-struct.
#[derive(Debug, Clone, PartialEq)]
pub enum NamedFields {
	/// No fields, ie a unit variant `Center` or a bare component `ExampleComponent`.
	Unit,
	/// Positional fields, ie a tuple variant `Rgb(1, 2, 3)`.
	Tuple(Vec<DataLiteral>),
	/// Named fields, ie a struct variant `Point { x: 1, y: 2 }`.
	Struct(Vec<(SmolStr, DataLiteral)>),
}

/// A reactive binding, a `$scheme:address` reference to a value: the address
/// a [`SceneAddress`] relative to the scheme, which says which parts it takes.
///
/// ```text
/// reference = "$" scheme ":" address init?       one escape, the scheme saying where
/// binding = "$record"  [ ":" field init? ]          eg $record:count, $record:count=0, $record
///         | "$prop" [ ":" field ]                eg $prop:title, $prop
///         | "$res"  ":" component [ "." field ]  eg $res:RuntimeConfig.title
///         | "$entity" ":" [ name "/" ] component [ "." field ]
///                                                eg $entity:Bar.boo, $entity:slider/Slider.value
///         | "$entity" ":" [ name "/" ] "@" attribute
///                                                eg $entity:@fill, $entity:bottom/@fill
/// field   = a FieldPath, names, data keys and [n]   eg user.name, rows.[0].name
/// init    = "=" literal                          $record only
/// ```
///
/// An `$entity` naming a place alone, `$entity:bottom`, is no binding but the
/// entity itself ([`DataLiteral::EntityRef`]), which never changes once
/// resolved. A bare `$record` or `$prop` binds the whole value. An `$entity` binds this
/// entity's component or attribute, or with a place that of the entity a
/// `bx:ref` names, or a reserved one (`BuildRoot`, `SnippetRoot`, `PageRoot`,
/// `Router`, see `ReservedRef` in the resolver), ie
/// `$entity:PageRoot/DocMeta.title`. A component is written as markup names its
/// type, or by its def id with the fragment, `$entity:org.beet.ui#theme.hue`,
/// and lowers to the def id. An attribute is one the document writes. A
/// binding never takes a step `>`.
#[derive(Debug, Clone, PartialEq)]
pub struct BindingExpr {
	/// What the binding reads from and writes to.
	pub source: BindingSource,
	/// Where in the source, parsed with the root the source names.
	pub address: SceneAddress,
	/// The `=init` initializer literal, `$record` or `$param` only.
	pub init: Option<DataLiteral>,
}

impl BindingExpr {
	/// A `$record:path` binding without an initializer.
	pub fn record<M>(field_path: impl IntoFieldPath<M>) -> Self {
		Self {
			source: BindingSource::Record,
			address: SceneAddress::of_field(field_path.into_field_path()),
			init: None,
		}
	}
}

/// The scheme of a binding, where it reads from and writes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BindingSource {
	/// `$record:` the nearest [`Record`](crate::prelude::Record) in reach, an
	/// inline one placed on its document's root when none is.
	Record,
	/// `$res:` a reflected resource field.
	Res,
	/// `$entity:` a reflected component field or an attribute of an entity
	/// of the document.
	Entity,
	/// `$prop:` what the [`Instance`] using the document passed.
	Prop,
	/// `$param:` a param of the request the process launched with, read one
	/// way, ie `$param:filter` for `--filter=bevy`, see [`ParamRef`].
	Param,
	/// `$user:` what the user set of the nearest component of a type, null
	/// where they set nothing, read one way, ie `$user:Theme.scheme`, see
	/// [`UserFieldRef`].
	User,
}
