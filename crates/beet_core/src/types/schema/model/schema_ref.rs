//! [`SchemaRef`]: the ways a schema can be named rather than written in place.
use crate::prelude::*;

/// How to find a schema that is not written inline.
///
/// The one vocabulary for "described by", reached through
/// [`ValueSchema::Ref`]. Writing a schema in place needs no arm here, because
/// a [`ValueSchema`] *is* the inline case; every other way of naming one is an
/// arm below.
///
/// Three of them resolve against a [`SchemaResolver`] alone, and are what a
/// document uses to declare its own shape:
///
/// - [`Name`](Self::Name), the one [`SchemaRegistry`] namespace, which holds
///   authored and reflect-derived schemas alike
/// - [`Def`](Self::Def), a registered Rust type by its [`DefId`], resolved
///   through the by-name registry first so a hand-authored schema can stand
///   in for what reflection would derive
/// - [`Document`](Self::Document), a schema document in this document's own
///   package, resolved by **location** in the by-location index
///
/// The fourth resolves against the *value* instead.
///
/// # `AtField`, the dependent arm
///
/// [`AtField`](Self::AtField) says "my schema is the one described at this key",
/// naming a field of the nearest enclosing struct value, exactly as
/// [`DocumentPath::Ancestor`] names the nearest enclosing document. It is what
/// lets a self-describing pair be written in the schema language rather than
/// hardcoded:
///
/// ```
/// # use beet_core::prelude::*;
/// // `{ "schema": .., "value": .. }`: the value is whatever the sibling says
/// let pair = ValueSchema::Struct(StructSchema {
///     name: Some("TypedDocument".into()),
///     description: None,
///     allow_additional: false,
///     fields: vec![
///         NamedFieldSchema::new("schema", ValueSchema::meta()),
///         NamedFieldSchema::new("value", ValueSchema::at_field("schema")),
///     ],
/// });
/// # let _ = pair;
/// ```
///
/// A nested struct establishes its own scope, so a key always resolves against
/// the innermost struct the field belongs to and never reaches sideways into an
/// unrelated subtree. The value found there is read as a schema: a map as a
/// [`ValueSchema`] (so `{"Bool":{}}` describes a boolean), and a bare string as
/// a [`Name`](Self::Name), which is the discriminator idiom
/// (`{ "kind": "circle", "props": .. }`).
///
/// It yields a *schema*, never a constraint. There is deliberately no way to say
/// "if this field is set then that one is required": that is where a dependent
/// schema stops being resolvable and starts being a rules engine.
///
/// A map whose *keys* name schemas is not a reference at all: that is a
/// [`MapSchema::Keyed`] map, declared on the map rather than in value
/// position.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Reflect)]
#[reflect(opaque)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum SchemaRef {
	/// A schema registered under this name in the [`SchemaRegistry`], the one
	/// by-name namespace.
	Name(SmolStr),
	/// A registered Rust type by its def id, ie `org.beet.core#valueSchema`.
	Def(DefId),
	/// A schema document in this document's own package, resolved by location.
	Document(DocPath),
	/// The schema described by the value at this key of the nearest enclosing
	/// struct.
	AtField(SmolStr),
}

impl SchemaRef {
	/// The identifying path of this reference, for diagnostics.
	pub fn as_str(&self) -> SmolStr {
		match self {
			Self::Name(name) => name.clone(),
			Self::Def(def) => def.as_str().into(),
			Self::Document(path) => path.as_str().into(),
			Self::AtField(key) => key.clone(),
		}
	}

	/// This reference's variant name, ie its externally tagged serde key.
	///
	/// The match is exhaustive, so adding a variant fails to compile until the
	/// meta-schema (which round trips through these names) describes it.
	pub fn variant_name(&self) -> &'static str {
		match self {
			Self::Name(_) => "Name",
			Self::Def(_) => "Def",
			Self::Document(_) => "Document",
			Self::AtField(_) => "AtField",
		}
	}
}

impl core::fmt::Display for SchemaRef {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		match self {
			Self::Name(name) => write!(f, "{name}"),
			Self::Def(def) => write!(f, "type `{def}`"),
			Self::Document(path) => write!(f, "document `{path}`"),
			Self::AtField(key) => write!(f, "the schema at `{key}`"),
		}
	}
}

impl ValueSchema {
	/// A schema registered under `name`, the by-name arm.
	pub fn reference(name: impl Into<SmolStr>) -> Self {
		Self::Ref(SchemaRef::Name(name.into()))
	}

	/// The schema of a registered Rust type by its def id, resolved at
	/// runtime.
	///
	/// # Panics
	/// Panics when `T` names no def id, see [`DefId::of`].
	pub fn type_ref<T: TypePath>() -> Self {
		Self::Ref(SchemaRef::Def(DefId::of::<T>()))
	}

	/// The schema held by the schema document at `path` of this document's own
	/// package, resolved by location.
	pub fn document(path: impl Into<FwdPath>) -> Self {
		Self::Ref(SchemaRef::Document(path.into().into()))
	}

	/// This schema as the document at `document` holds it, every
	/// [`SchemaRef::Document`] in it package absolute ([`DocPath::resolve`]),
	/// which is how the by-location index is keyed.
	///
	/// # Errors
	/// Errors when a relative reference climbs above the package.
	pub fn resolve_documents(mut self, document: &FwdPath) -> Result<Self> {
		self.resolve_documents_mut(document)?;
		self.xok()
	}

	fn resolve_documents_mut(&mut self, document: &FwdPath) -> Result {
		match self {
			Self::Ref(SchemaRef::Document(path)) => {
				*path = path.resolve(document)?.into();
			}
			Self::Optional(inner) => inner.resolve_documents_mut(document)?,
			Self::List(list) => list.item.resolve_documents_mut(document)?,
			Self::Map(MapSchema::Uniform { value }) => {
				value.resolve_documents_mut(document)?
			}
			Self::Struct(schema) => {
				for field in &mut schema.fields {
					field.schema.resolve_documents_mut(document)?;
				}
			}
			Self::Tuple(schema) => {
				for field in &mut schema.fields {
					field.schema.resolve_documents_mut(document)?;
				}
			}
			Self::Enum(schema) => {
				for payload in schema
					.variants
					.iter_mut()
					.filter_map(|variant| variant.payload.as_mut())
				{
					payload.resolve_documents_mut(document)?;
				}
			}
			_ => {}
		}
		Ok(())
	}

	/// The schema described by the value at `key` of the nearest enclosing
	/// struct, the dependent arm ([`SchemaRef::AtField`]).
	pub fn at_field(key: impl Into<SmolStr>) -> Self {
		Self::Ref(SchemaRef::AtField(key.into()))
	}

	/// The reference this schema is, if it is one.
	pub fn as_ref(&self) -> Option<&SchemaRef> {
		match self {
			Self::Ref(schema_ref) => Some(schema_ref),
			_ => None,
		}
	}
}
