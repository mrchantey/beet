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

	/// The Rust type this schema stands for by def id, seen through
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
			Self::Ref(SchemaRef::Def(def)) if *def == Self::COLOR => {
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
		self.references()
			.into_iter()
			.filter_map(|reference| match reference {
				SchemaRef::Document(path) => Some(path),
				_ => None,
			})
			.collect()
	}

	/// Every reference this schema makes, at any depth, in the order the
	/// schema writes them.
	pub fn references(&self) -> Vec<&SchemaRef> {
		let mut found = Vec::new();
		self.collect_references(&mut found);
		found
	}

	/// Every schema naming a document by [`SchemaRef::Document`], at any
	/// depth, in the order the schema writes them, to rewrite: how a
	/// dependency's schema is read under the names its dependent gives it.
	pub fn documents_mut(&mut self) -> Vec<&mut ValueSchema> {
		self.references_mut(|reference| {
			matches!(reference, SchemaRef::Document(_))
		})
	}

	/// Every schema at any depth that is a reference `keep` takes, in the
	/// order the schema writes them, to rewrite.
	fn references_mut(
		&mut self,
		keep: fn(&SchemaRef) -> bool,
	) -> Vec<&mut ValueSchema> {
		let mut found = Vec::new();
		self.collect_references_mut(keep, &mut found);
		found
	}

	/// This schema with each [`SchemaRef::Def`] at any depth that `lookup`
	/// answers replaced by the shape it names, and that shape's own in turn,
	/// so it reads with no resolver ([`inline_documents`]). An object is
	/// named by its def id, which is what its lexicon refers to it by. One
	/// `lookup` does not answer, a Rust type's, stays a reference, and so
	/// does one within its own shape.
	///
	/// [`inline_documents`]: Self::inline_documents
	pub fn inline_defs(
		mut self,
		lookup: &impl Fn(&DefId) -> Option<ValueSchema>,
	) -> Self {
		let mut visiting = self
			.name()
			.and_then(|name| DefId::parse(name).ok())
			.into_iter()
			.collect();
		self.inline_defs_in(lookup, &mut visiting);
		self
	}

	fn inline_defs_in(
		&mut self,
		lookup: &impl Fn(&DefId) -> Option<ValueSchema>,
		visiting: &mut Vec<DefId>,
	) {
		for named in self
			.references_mut(|reference| matches!(reference, SchemaRef::Def(_)))
		{
			let ValueSchema::Ref(SchemaRef::Def(def)) = named else {
				continue;
			};
			let def = def.clone();
			let Some(target) =
				lookup(&def).filter(|_| !visiting.contains(&def))
			else {
				continue;
			};
			let mut target = target.with_name(def.as_str());
			visiting.push(def);
			target.inline_defs_in(lookup, visiting);
			visiting.pop();
			*named = target;
		}
	}

	/// This schema with each [`SchemaRef::Document`] at any depth replaced
	/// by the schema of the document it names, as `lookup` answers it, and
	/// that schema's own in turn, so it reads with no resolver, ie the
	/// fields a store checks a collection's records against. An object
	/// keeps the document's name, `TodoItem` of `TodoItem.bsx`.
	///
	/// # Errors
	/// Errors when `lookup` answers no schema for a document named, or a
	/// document names itself through others with no def id to refer to it
	/// by.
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
			let Some(target) = lookup(&path) else {
				bevybail!("the document `{path}` declares no field");
			};
			if visiting.contains(&path) {
				let Some(def) =
					target.name().and_then(|name| DefId::parse(name).ok())
				else {
					bevybail!("the document `{path}` names itself");
				};
				*named = Self::reference(def);
				continue;
			}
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

	fn collect_references_mut<'a>(
		&'a mut self,
		keep: fn(&SchemaRef) -> bool,
		found: &mut Vec<&'a mut Self>,
	) {
		match self {
			Self::Ref(reference) => {
				if keep(reference) {
					found.push(self);
				}
			}
			Self::Optional(inner) => inner.collect_references_mut(keep, found),
			Self::List(list) => list.item.collect_references_mut(keep, found),
			Self::Map(MapSchema::Uniform { value }) => {
				value.collect_references_mut(keep, found)
			}
			Self::Struct(schema) => {
				for field in &mut schema.fields {
					field.schema.collect_references_mut(keep, found);
				}
			}
			Self::Tuple(schema) => {
				for field in &mut schema.fields {
					field.schema.collect_references_mut(keep, found);
				}
			}
			Self::Enum(schema) => {
				for payload in schema
					.variants
					.iter_mut()
					.filter_map(|variant| variant.payload.as_mut())
				{
					payload.collect_references_mut(keep, found);
				}
			}
			_ => {}
		}
	}

	fn collect_references<'a>(&'a self, found: &mut Vec<&'a SchemaRef>) {
		match self {
			Self::Ref(reference) => found.push(reference),
			Self::Optional(inner) => inner.collect_references(found),
			Self::List(list) => list.item.collect_references(found),
			Self::Map(MapSchema::Uniform { value }) => {
				value.collect_references(found)
			}
			Self::Struct(schema) => {
				for field in &schema.fields {
					field.schema.collect_references(found);
				}
			}
			Self::Tuple(schema) => {
				for field in &schema.fields {
					field.schema.collect_references(found);
				}
			}
			Self::Enum(schema) => {
				for payload in schema
					.variants
					.iter()
					.filter_map(|variant| variant.payload.as_ref())
				{
					payload.collect_references(found);
				}
			}
			_ => {}
		}
	}

	/// This schema declaring `name` for itself, any but a composite as it
	/// was.
	pub fn with_name(mut self, name: impl Into<SmolStr>) -> Self {
		match &mut self {
			ValueSchema::Struct(StructSchema { name: held, .. })
			| ValueSchema::Tuple(TupleSchema { name: held, .. })
			| ValueSchema::Enum(EnumSchema { name: held, .. }) => {
				*held = Some(name.into())
			}
			_ => {}
		}
		self
	}

	/// The name a composite schema declares for itself, if any.
	///
	/// What a caption reads and an export names its definition by: a def id, or
	/// the stem of the document declaring it.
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

	/// A document naming itself is read once where it has a def id, then
	/// referred to by that.
	#[crate::test]
	fn a_document_with_an_id_names_itself_by_it() {
		let node = def_id!("com.example.todo#node");
		let list = |item: ValueSchema| {
			ValueSchema::Struct(StructSchema {
				name: Some(node.as_str().into()),
				fields: vec![NamedFieldSchema::new(
					"nodes",
					ValueSchema::List(ListSchema {
						item: Box::new(item),
						..default()
					}),
				)],
				..default()
			})
		};
		let document = || ValueSchema::document(fwd_path!("Node.bsx"));
		document()
			.inline_documents(&|_| list(document()).xsome())
			.unwrap()
			.xpect_eq(list(ValueSchema::reference(node.clone())));
	}
}
