//! [`ValueSchema`]: an interface-oriented schema for [`Value`]s.
use crate::prelude::*;

/// An interface-oriented description of a [`Value`]'s shape.
///
/// Used for driving dynamic UIs, performing validation and exporting a
/// [`JsonSchema`] representation.
#[derive(
	Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Reflect, Component,
)]
#[reflect(opaque)]
#[reflect(Component)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(remote = "Self"))]
#[cfg_attr(feature = "serde", reflect(Serialize, Deserialize))]
pub enum ValueSchema {
	/// Matches any value. An escape hatch that disables validation and
	/// type-checking for this field.
	Any,
	/// Always [`Value::Null`].
	Null,
	/// A boolean value.
	Bool(BoolSchema),
	/// A signed 64-bit integer.
	I64(I64Schema),
	/// An unsigned 64-bit integer.
	U64(U64Schema),
	/// A 64-bit float.
	F64(F64Schema),
	/// A string.
	String(StringSchema),
	/// Raw bytes.
	Bytes(BytesSchema),
	/// A reference to another node, ie an [`Entity`].
	Entity(EntitySchema),
	/// A struct with named fields.
	Struct(StructSchema),
	/// A fixed-arity tuple (also used for tuple structs).
	Tuple(TupleSchema),
	/// A homogenous sequence (list, array or set).
	List(ListSchema),
	/// A map with string keys.
	Map(MapSchema),
	/// A tagged union.
	Enum(EnumSchema),
	/// An optional value: [`Value::Null`] is accepted, anything else is
	/// validated against the inner schema. This is how an `Option`-typed field
	/// is represented so a missing or null value validates rather than failing.
	Optional(Box<ValueSchema>),
	/// A schema named rather than written in place, by any of the ways a
	/// [`SchemaRef`] can name one.
	///
	/// This is what makes schemas composable: an `items` array of `TodoItem`
	/// names `TodoItem`'s schema, so schemas form a graph mirroring the template
	/// graph and validate recursively. It is also how a document declares its
	/// own shape, and how a field says it is described by a sibling.
	/// Validation follows it where it meets it ([`SchemaResolver::lookup`]):
	/// one still loading is a wildcard (deferred), since the named schema may
	/// resolve asynchronously, and a document missing or naming itself is an
	/// error, never a wildcard.
	Ref(SchemaRef),
}

/// The derived form.
#[cfg(feature = "serde")]
impl serde::Serialize for ValueSchema {
	fn serialize<S: serde::Serializer>(
		&self,
		serializer: S,
	) -> core::result::Result<S::Ok, S::Error> {
		Self::serialize(self, serializer)
	}
}

/// The derived form, read through the one type-erased deserializer: a schema
/// holds every kind of schema, so a reader of its own for each format is a
/// large part of a small binary.
#[cfg(feature = "serde")]
impl<'de> serde::Deserialize<'de> for ValueSchema {
	fn deserialize<D: serde::Deserializer<'de>>(
		deserializer: D,
	) -> core::result::Result<Self, D::Error> {
		let mut erased = <dyn erased_serde::Deserializer>::erase(deserializer);
		let erased: &mut dyn erased_serde::Deserializer = &mut erased;
		Self::deserialize(erased).map_err(serde::de::Error::custom)
	}
}

impl core::fmt::Display for ValueSchema {
	/// The name a diagnostic calls this schema: what it names when it names
	/// something, else the name it declares for itself, else its kind.
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		match self {
			Self::Ref(schema_ref) => write!(f, "{schema_ref}"),
			schema => match schema.name() {
				Some(name) => write!(f, "{name}"),
				None => write!(f, "{}", schema.variant_name()),
			},
		}
	}
}

impl Default for ValueSchema {
	fn default() -> Self { Self::Null }
}


impl ValueSchema {
	/// This schema's variant name, ie its externally tagged serde key and the
	/// kind a diagnostic names.
	///
	/// The match is exhaustive, so adding a variant fails to compile until the
	/// meta-schema (which round trips through these names) describes it.
	pub fn variant_name(&self) -> &'static str {
		match self {
			Self::Any => "Any",
			Self::Null => "Null",
			Self::Bool(_) => "Bool",
			Self::I64(_) => "I64",
			Self::U64(_) => "U64",
			Self::F64(_) => "F64",
			Self::String(_) => "String",
			Self::Bytes(_) => "Bytes",
			Self::Entity(_) => "Entity",
			Self::Struct(_) => "Struct",
			Self::Tuple(_) => "Tuple",
			Self::List(_) => "List",
			Self::Map(_) => "Map",
			Self::Enum(_) => "Enum",
			Self::Optional(_) => "Optional",
			Self::Ref(_) => "Ref",
		}
	}

	/// This schema with any `Optional` seen through: what a value present
	/// where it stands is described by.
	pub fn through_optional(&self) -> &Self {
		match self {
			Self::Optional(inner) => inner.through_optional(),
			schema => schema,
		}
	}

	/// The Rust type this schema stands for by name, seen through
	/// `Optional`: a bevy `Color` by [`COLOR`](Self::COLOR), a
	/// [`SchemaRef::Def`] its registered type. What reads the authored
	/// spelling of a value of it, ie a color's hex, through its
	/// [`LiteralParser`].
	pub fn named_type(
		&self,
		types: &bevy::reflect::TypeRegistry,
	) -> Option<&'static bevy::reflect::TypeInfo> {
		match self.through_optional() {
			#[cfg(feature = "bevy_color")]
			Self::Ref(SchemaRef::Name(name)) if name == Self::COLOR => {
				use bevy::reflect::Typed;
				Some(bevy::color::Color::type_info())
			}
			Self::Ref(SchemaRef::Def(def)) => DefIds::default()
				.find(types, def)
				.ok()
				.flatten()
				.map(|registration| registration.type_info()),
			_ => None,
		}
	}

	/// Whether this schema describes a value with *parts*: a struct, tuple,
	/// list, map or enum.
	///
	/// The kinds a walk can descend through, and so the ones a depth budget is
	/// spent on; an `Optional` or a [`ValueSchema::Ref`] is the same value seen
	/// more precisely rather than a level of it.
	pub fn is_composite(&self) -> bool {
		matches!(
			self,
			Self::Struct(_)
				| Self::Tuple(_)
				| Self::List(_)
				| Self::Map(_)
				| Self::Enum(_)
		)
	}

	/// Every document this schema names by [`SchemaRef::Document`], at any
	/// depth, in the order the schema writes them.
	pub fn documents(&self) -> Vec<&DocPath> {
		let mut found = Vec::new();
		self.collect_documents(&mut found);
		found
	}

	/// Every schema naming a document by [`SchemaRef::Document`], at any
	/// depth, in the order the schema writes them, to rewrite: how a
	/// dependency's schema is read under the names its dependent gives it.
	pub fn documents_mut(&mut self) -> Vec<&mut ValueSchema> {
		let mut found = Vec::new();
		self.collect_documents_mut(&mut found);
		found
	}

	/// This schema with each [`SchemaRef::Document`] at any depth replaced
	/// by the schema of the document it names, as `lookup` answers it, and
	/// that schema's own in turn, so it reads with no resolver, ie the
	/// fields a store checks a collection's records against. An object
	/// keeps the document's name, `TodoItem` of `TodoItem.bsx`.
	///
	/// # Errors
	/// Errors when `lookup` answers no schema for a document named, or a
	/// document names itself through others.
	pub fn inline_documents(
		mut self,
		lookup: &impl Fn(&FwdPath) -> Option<ValueSchema>,
	) -> Result<Self> {
		self.inline_documents_in(lookup, &mut Vec::new())?;
		self.xok()
	}

	fn inline_documents_in(
		&mut self,
		lookup: &impl Fn(&FwdPath) -> Option<ValueSchema>,
		visiting: &mut Vec<FwdPath>,
	) -> Result {
		for named in self.documents_mut() {
			let ValueSchema::Ref(SchemaRef::Document(path)) = named else {
				continue;
			};
			let path = path.fwd_path()?;
			if visiting.contains(&path) {
				bevybail!("the document `{path}` names itself");
			}
			let Some(target) = lookup(&path) else {
				bevybail!("the document `{path}` declares no field");
			};
			let mut target = target.resolve_documents(&path)?;
			visiting.push(path);
			target.inline_documents_in(lookup, visiting)?;
			let path = visiting.pop();
			if let (Self::Struct(schema), Some(path)) = (&mut target, path)
				&& schema.name.is_none()
			{
				schema.name = path.file_stem().map(SmolStr::from);
			}
			*named = target;
		}
		OK
	}

	fn collect_documents_mut<'a>(&'a mut self, found: &mut Vec<&'a mut Self>) {
		match self {
			Self::Ref(SchemaRef::Document(_)) => found.push(self),
			Self::Optional(inner) => inner.collect_documents_mut(found),
			Self::List(list) => list.item.collect_documents_mut(found),
			Self::Map(MapSchema::Uniform { value }) => {
				value.collect_documents_mut(found)
			}
			Self::Struct(schema) => {
				for field in &mut schema.fields {
					field.schema.collect_documents_mut(found);
				}
			}
			Self::Tuple(schema) => {
				for field in &mut schema.fields {
					field.schema.collect_documents_mut(found);
				}
			}
			Self::Enum(schema) => {
				for payload in schema
					.variants
					.iter_mut()
					.filter_map(|variant| variant.payload.as_mut())
				{
					payload.collect_documents_mut(found);
				}
			}
			_ => {}
		}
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

	/// The name a composite schema declares for itself, if any.
	///
	/// The authored equivalent of a Rust type's short path, and the key an
	/// authored schema joins the one by-name namespace under.
	pub fn name(&self) -> Option<&SmolStr> {
		match self {
			ValueSchema::Struct(schema) => schema.name.as_ref(),
			ValueSchema::Tuple(schema) => schema.name.as_ref(),
			ValueSchema::Enum(schema) => schema.name.as_ref(),
			_ => None,
		}
	}

	/// The documentation a composite schema carries for itself, if any.
	///
	/// The type-level twin of a field's description: what the Rust type's doc
	/// comment said, or what an authored schema wrote in its place.
	pub fn description(&self) -> Option<&SmolStr> {
		match self {
			ValueSchema::Struct(schema) => schema.description.as_ref(),
			ValueSchema::Tuple(schema) => schema.description.as_ref(),
			ValueSchema::Enum(schema) => schema.description.as_ref(),
			_ => None,
		}
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	fn part(name: Option<&str>) -> ValueSchema {
		ValueSchema::Struct(StructSchema {
			name: name.map(SmolStr::from),
			description: None,
			allow_additional: false,
			fields: vec![NamedFieldSchema::new(
				"tone",
				ValueSchema::U64(default()),
			)],
		})
	}

	/// A document named at any depth reads as its schema, an object of the
	/// document's name, and one naming itself is refused rather than looped.
	#[beet_core::test]
	fn inlines_each_document_named() {
		let logo = ValueSchema::Struct(StructSchema {
			name: None,
			description: None,
			allow_additional: false,
			fields: vec![NamedFieldSchema::new(
				"left",
				ValueSchema::document(fwd_path!("design/Part.bsx")),
			)],
		});
		let lookup = |path: &FwdPath| {
			(path.as_str() == "design/Part.bsx").then(|| part(None))
		};
		let inlined = logo.inline_documents(&lookup).unwrap();
		inlined.documents().xpect_empty();
		let ValueSchema::Struct(inlined) = inlined else {
			panic!("a struct inlines as one");
		};
		inlined.fields[0]
			.schema
			.clone()
			.xpect_eq(part(Some("Part")));

		let cyclic = |_: &FwdPath| {
			ValueSchema::document(fwd_path!("design/Part.bsx")).xsome()
		};
		ValueSchema::document(fwd_path!("design/Part.bsx"))
			.inline_documents(&cyclic)
			.unwrap_err()
			.to_string()
			.xpect_contains("names itself");
	}
}
