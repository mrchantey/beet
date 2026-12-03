//! [`Field`] and [`Variant`]: the parts of a document's input, each an entity
//! of its own in the document declaring it.
use crate::prelude::*;

/// One part of a document's input, kept in its body as an entity that renders
/// nothing and runs nothing. The document's whole tree of fields is hoisted at
/// compile into its [`Props`], one root [`ValueSchema`]: named top-level
/// fields fold into a struct in declaration order, and one unnamed top-level
/// field is the root itself, of any kind. The body reads the input with
/// `@prop:name`, or whole with a bare `@prop`.
///
/// Exactly one of four says its kind, never inferred from a default:
/// [`schema`](Self::schema), [`document`](Self::document),
/// [`options`](Self::options), or child fields (a group) or [`Variant`]s (an
/// enum with payloads). A `list` or `map` holds one unnamed child field, its
/// item's schema.
///
/// ```html
/// <Field name="title" schema="string" description="The card's heading"/>
/// <Field name="count" schema="u32" min={1} max={12} default={3}/>
/// <Field name="tone" options={["plain", "loud"]} default="plain"/>
/// <Field name="stem" label="Stem">
/// 	<Field name="at" schema="f64" min={0} max={1} step={0.01} default={0.55}/>
/// </Field>
/// <Field name="tags" schema="list" optional>
/// 	<Field schema="string"/>
/// </Field>
/// <Field name="shape" default="none">
/// 	<Variant name="none"/>
/// 	<Variant name="circle"><Field name="radius" schema="f64" default={1}/></Variant>
/// </Field>
/// ```
#[derive(Debug, Default, Clone, PartialEq, Component, Reflect)]
#[reflect(Component, Default)]
// hoisted with the rest of its document's fields into `Props` at compile; a
// serde of its own, so a `default={null}` stays a null default
#[cfg_attr(
	feature = "serde",
	derive(Serialize, Deserialize),
	serde(default),
	reflect(SceneMeta, Serialize, Deserialize)
)]
pub struct Field {
	/// The key, snake case ([`field_name_ext`]); absent for a root field or a
	/// collection's item.
	pub name: Option<SmolStr>,
	/// A primitive word (`string`, `bool`, `u64`, `i64`, `f64`, `bytes`,
	/// `entity`, `any`), a width word (`u8` to `i32`, its range as bounds),
	/// `list` or `map`, or a registered schema name, a `::` path naming a
	/// Rust type.
	pub schema: Option<SmolStr>,
	/// Another document's root schema, a reference the compiler finds by its
	/// type.
	pub document: Option<DocPath>,
	/// An enum of unit variants, its value the bare variant name.
	pub options: Option<Vec<SmolStr>>,
	/// The value an absent field takes, decoded against its schema, a
	/// present null a null default.
	#[cfg_attr(
		feature = "serde",
		serde(
			skip_serializing_if = "Option::is_none",
			deserialize_with = "serde_ext::present"
		)
	)]
	pub default: Option<Value>,
	/// The field may be absent.
	#[reflect(default)]
	pub optional: bool,
	/// The field may hold null.
	#[reflect(default)]
	pub nullable: bool,
	/// The form's label in place of the key.
	pub label: Option<SmolStr>,
	/// What it is for.
	pub description: Option<SmolStr>,
	/// The least a number may be.
	pub min: Option<Value>,
	/// The most a number may be.
	pub max: Option<Value>,
	/// The step a number takes, counted from zero.
	pub step: Option<Value>,
	/// When a control's edit of the field lands.
	pub write: Option<WritePolicy>,
}

impl Field {
	/// A field named `name` of the schema word `schema`.
	pub fn new(name: impl Into<SmolStr>, schema: impl Into<SmolStr>) -> Self {
		Self {
			name: Some(name.into()),
			schema: Some(schema.into()),
			..default()
		}
	}
}

/// One case of an enum [`Field`], a child of it: a unit case holds nothing,
/// a struct payload named child fields and a newtype payload one unnamed
/// field. An enum of units alone is written with
/// [`options`](Field::options).
///
/// ```html
/// <Field name="shape" default="none">
/// 	<Variant name="none"/>
/// 	<Variant name="circle"><Field name="radius" schema="f64" default={1}/></Variant>
/// </Field>
/// ```
#[derive(Debug, Default, Clone, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, Default)]
#[cfg_attr(feature = "serde", reflect(SceneMeta))]
pub struct Variant {
	/// The case's name, the value's tag.
	pub name: SmolStr,
}
