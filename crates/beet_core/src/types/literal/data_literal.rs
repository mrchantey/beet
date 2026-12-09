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
	/// [`Instance`], `props={{title:$doc:title}}`, and nowhere else.
	Binding(Box<BindingExpr>),
}

impl DataLiteral {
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
/// spread components/templates (`MyComponent { .. }`). The name disambiguates a
/// bare enum variant from a typed component only at resolution, against the
/// target's `TypeInfo`.
#[derive(Debug, Clone, PartialEq)]
pub struct NamedLiteral {
	/// The variant or type name, eg `Center`, `Rgb`, `MyComponent`.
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
	/// No fields, ie a unit variant `Center` or a bare component `MyComponent`.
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
/// binding = "$doc"  [ ":" field init? ]          eg $doc:count, $doc:count=0, $doc
///         | "$prop" [ ":" field ]                eg $prop:title, $prop
///         | "$res"  ":" component [ "." field ]  eg $res:RuntimeConfig.title
///         | "$entity" ":" [ name "/" ] component [ "." field ]
///                                                eg $entity:Bar.boo, $entity:slider/Slider.value
///         | "$entity" ":" [ name "/" ] "@" attribute
///                                                eg $entity:@fill, $entity:bottom/@fill
/// field   = a FieldPath, names, data keys and [n]   eg user.name, rows.[0].name
/// init    = "=" literal                          $doc only
/// ```
///
/// An `$entity` naming a place alone, `$entity:bottom`, is no binding but the
/// entity itself ([`DataLiteral::EntityRef`]), which never changes once
/// resolved. A bare `$doc` or `$prop` binds the whole value. An `$entity` binds this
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
	/// The `=init` initializer literal, `$doc` only.
	pub init: Option<DataLiteral>,
}

impl BindingExpr {
	/// A `$doc:path` binding without an initializer.
	pub fn doc<M>(field_path: impl IntoFieldPath<M>) -> Self {
		Self {
			source: BindingSource::Doc,
			address: SceneAddress::of_field(field_path.into_field_path()),
			init: None,
		}
	}
}

/// The scheme of a binding, where it reads from and writes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BindingSource {
	/// `$doc:` the nearest ancestor user [`Document`](beet_core::prelude::Document).
	Doc,
	/// `$res:` a reflected resource field.
	Res,
	/// `$entity:` a reflected component field or an attribute of an entity
	/// of the document.
	Entity,
	/// `$prop:` what the [`Instance`] using the document passed.
	Prop,
}
