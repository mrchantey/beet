//! The schema registry: the shapes a [`SchemaRef`] names rather than inlining.
//!
//! Schemas form a graph mirroring the template graph, and [`SchemaRegistry`]
//! resolves its two kinds of edge: a [`SchemaRef::Def`] by the shape's public
//! id, and a [`SchemaRef::Document`] by where the document declaring its
//! fields stands. A Rust type needs no entry, reflection deriving its schema
//! where no entry stands in for it ([`SchemaResolver::def_schema`]).
//!
//! References may resolve asynchronously (a document whose scene is still
//! being read), so one not yet answered defers to [`ValueSchema::Any`] rather
//! than erroring.

use crate::prelude::*;
use bevy::reflect::Typed;

/// The shapes a [`SchemaRef`] resolves to: by def id, and by the document
/// declaring them.
#[derive(Debug, Clone, Resource)]
pub struct SchemaRegistry {
	/// The shapes every registry holds.
	intrinsic: HashMap<DefId, ValueSchema>,
	/// The shape each registered def id names, over an intrinsic one.
	defs: HashMap<DefId, ValueSchema>,
	/// A document's package and package absolute path, to where its schema
	/// stands.
	located: HashMap<LocatedKey, Located>,
}

/// A document in the by-location index: the package holding it and its
/// package absolute path. One path in two packages is two keys.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct LocatedKey {
	/// The package, `None` for a document read with no package in hand.
	package: Option<PackageKey>,
	/// The document's package absolute path.
	path: FwdPath,
}

impl LocatedKey {
	fn new(package: Option<&PackageKey>, path: impl Into<FwdPath>) -> Self {
		Self {
			package: package.cloned(),
			path: path.into(),
		}
	}
}

/// Where a located document's schema stands.
#[derive(Debug, Clone, PartialEq)]
enum Located {
	/// Landed.
	Schema(ValueSchema),
	/// Named by its package, its record not yet landed.
	Pending,
	/// Landed, declaring no field, so no schema.
	NoField,
}

impl Default for SchemaRegistry {
	fn default() -> Self { Self::new() }
}

impl SchemaRegistry {
	/// A registry holding only the intrinsic shapes: the scene, the text of
	/// the two opaque components every scene carries, a color, and the
	/// protocol's two references.
	///
	/// A scene is the shape every beet page is, so a scene document validates
	/// wherever it is read, each component against whatever this registry
	/// holds under its key. [`Name`] and [`Value`] derive `Any` from
	/// reflection, which nothing can edit, so the entry that wins over
	/// reflection makes each text and an inspector edits both in a text field.
	pub fn new() -> Self {
		Self {
			intrinsic: [
				(ValueSchema::SCENE, ValueSchema::scene()),
				(DefId::of::<Name>(), ValueSchema::String(default())),
				(DefId::of::<Value>(), ValueSchema::String(default())),
				(BlobRef::DEF, BlobRef::wire_schema()),
				(StrongRef::DEF, StrongRef::wire_schema()),
				#[cfg(feature = "bevy_color")]
				(ValueSchema::COLOR, ValueSchema::color()),
			]
			.into_iter()
			.collect(),
			defs: default(),
			located: default(),
		}
	}

	/// Register `schema` as the shape `def` names, replacing any other.
	pub fn insert(&mut self, def: DefId, schema: ValueSchema) -> &mut Self {
		self.defs.insert(def, schema);
		self
	}

	/// Register the reflect-derived schema of `T` under its [`DefId`], what a
	/// [`SchemaRef::Def`] names and a scene body keys it by.
	///
	/// # Panics
	/// Panics when `T` names no def id, see [`DefId::of`].
	pub fn register_type<T: TypePath + Typed>(&mut self) {
		self.insert(DefId::of::<T>(), ValueSchema::of::<T>());
	}

	/// Register the schema of the document at `path`, read with no package
	/// in hand ([`insert_located_in`](Self::insert_located_in)).
	pub fn insert_located(
		&mut self,
		path: impl Into<FwdPath>,
		schema: ValueSchema,
	) {
		self.located
			.insert(LocatedKey::new(None, path), Located::Schema(schema));
	}

	/// Register the schema the fields of the document at `path` of `package`
	/// declare, which a [`SchemaRef::Document`] resolves to. Registering it
	/// again replaces it, which is how a changed scene record's schema
	/// reaches every instance.
	pub fn insert_located_in(
		&mut self,
		package: &PackageKey,
		path: impl Into<FwdPath>,
		schema: ValueSchema,
	) {
		self.located.insert(
			LocatedKey::new(Some(package), path),
			Located::Schema(schema),
		);
	}

	/// Record that the document at `path`, read with no package in hand,
	/// declares no field ([`insert_no_field_in`](Self::insert_no_field_in)).
	pub fn insert_no_field(&mut self, path: impl Into<FwdPath>) {
		self.located
			.insert(LocatedKey::new(None, path), Located::NoField);
	}

	/// Record that the document at `path` of `package` declares no field, so
	/// a reference to its schema is missing rather than loading.
	pub fn insert_no_field_in(
		&mut self,
		package: &PackageKey,
		path: impl Into<FwdPath>,
	) {
		self.located
			.insert(LocatedKey::new(Some(package), path), Located::NoField);
	}

	/// Record that `package` names the document at `path`, its record not yet
	/// landed, so a reference to it loads rather than missing. One already
	/// landed keeps its entry.
	pub fn expect_located_in(
		&mut self,
		package: &PackageKey,
		path: impl Into<FwdPath>,
	) {
		self.located
			.entry(LocatedKey::new(Some(package), path))
			.or_insert(Located::Pending);
	}

	/// The schema of the document at `path`, if it has arrived, in
	/// whichever package holds it alone.
	pub fn located(&self, path: &FwdPath) -> Option<&ValueSchema> {
		match self.lookup_located(None, path) {
			SchemaLookup::Found(schema) => Some(schema),
			_ => None,
		}
	}

	/// Where the schema of the document at `path` stands: in `package`, or
	/// with none named in whichever package holds the path alone, several
	/// holding it being missing rather than a guess.
	pub fn lookup_located(
		&self,
		package: Option<&PackageKey>,
		path: &FwdPath,
	) -> SchemaLookup<'_> {
		let entries = self
			.located
			.iter()
			.filter(|(key, _)| {
				&key.path == path
					&& match package {
						Some(package) => key
							.package
							.as_ref()
							.is_none_or(|key| key == package),
						None => true,
					}
			})
			.map(|(_, located)| located)
			.collect::<Vec<_>>();
		let found = entries
			.iter()
			.filter_map(|located| match located {
				Located::Schema(schema) => Some(schema),
				_ => None,
			})
			.collect::<Vec<_>>();
		match found.as_slice() {
			[schema] => SchemaLookup::Found(schema),
			[_, _, ..] => SchemaLookup::Missing,
			[] if entries
				.iter()
				.any(|located| **located == Located::Pending) =>
			{
				SchemaLookup::Loading
			}
			[] => SchemaLookup::Missing,
		}
	}

	/// Whether the located index holds `path` under any package, a schema or
	/// a document declaring no field, so a change to it must reach the index.
	pub fn is_located(&self, path: &FwdPath) -> bool {
		self.located.iter().any(|(key, located)| {
			&key.path == path && *located != Located::Pending
		})
	}

	/// Whether a package names the document at `path` and its record has not
	/// landed, so its schema arrives with that.
	pub fn is_awaited(&self, path: &FwdPath) -> bool {
		self.located.iter().any(|(key, located)| {
			key.package.is_some()
				&& &key.path == path
				&& *located == Located::Pending
		})
	}

	/// The shape `def` names, its own references unresolved.
	pub fn get(&self, def: &DefId) -> Option<&ValueSchema> {
		self.registered(def).or_else(|| self.intrinsic.get(def))
	}

	/// The shape registered under `def`, ie one a package offers, never an
	/// intrinsic one, which its readers know by its def id.
	pub fn registered(&self, def: &DefId) -> Option<&ValueSchema> {
		self.defs.get(def)
	}

	/// Whether `def` names a shape held here.
	pub fn contains(&self, def: &DefId) -> bool { self.get(def).is_some() }

	/// Every def id held, with the shape it names.
	pub fn iter(&self) -> impl Iterator<Item = (&DefId, &ValueSchema)> {
		self.intrinsic
			.iter()
			.filter(|(def, _)| !self.defs.contains_key(*def))
			.chain(&self.defs)
	}

	/// Resolve `schema` against this registry, replacing each reference it
	/// holds the target of with that target, recursively.
	///
	/// A reference it does not hold stays one, as does a reference back to a
	/// shape already being expanded, so a recursive schema resolves to a
	/// finite tree rather than expanding forever; validation follows it
	/// lazily instead.
	pub fn resolve(&self, schema: &ValueSchema) -> ValueSchema {
		self.resolve_inner(schema, &mut Vec::new())
	}

	fn resolve_inner(
		&self,
		schema: &ValueSchema,
		visiting: &mut Vec<SchemaRef>,
	) -> ValueSchema {
		match schema {
			ValueSchema::Ref(schema_ref) => {
				if visiting.contains(schema_ref) {
					return schema.clone();
				}
				let target = match schema_ref {
					SchemaRef::Def(def) => self.get(def),
					// as the located index answers it, so a holder rendering
					// it follows an edit to that document
					SchemaRef::Document(path) => path
						.fwd_path()
						.ok()
						.and_then(|path| self.located(&path)),
					SchemaRef::AtField(_) => None,
				};
				let Some(target) = target else {
					return schema.clone();
				};
				visiting.push(schema_ref.clone());
				let resolved = self.resolve_inner(target, visiting);
				visiting.pop();
				resolved
			}
			ValueSchema::Optional(inner) => ValueSchema::Optional(Box::new(
				self.resolve_inner(inner, visiting),
			)),
			ValueSchema::List(list) => ValueSchema::List(ListSchema {
				item: Box::new(self.resolve_inner(&list.item, visiting)),
				min_items: list.min_items,
				max_items: list.max_items,
				unique: list.unique,
			}),
			ValueSchema::Map(MapSchema::Uniform { value }) => ValueSchema::Map(
				MapSchema::uniform(self.resolve_inner(value, visiting)),
			),
			ValueSchema::Struct(struct_schema) => {
				ValueSchema::Struct(StructSchema {
					name: struct_schema.name.clone(),
					description: struct_schema.description.clone(),
					allow_additional: struct_schema.allow_additional,
					fields: struct_schema
						.fields
						.iter()
						.map(|field| NamedFieldSchema {
							key: field.key.clone(),
							required: field.required,
							label: field.label.clone(),
							description: field.description.clone(),
							on_missing: field.on_missing.clone(),
							write: field.write,
							schema: self.resolve_inner(&field.schema, visiting),
						})
						.collect(),
				})
			}
			ValueSchema::Tuple(tuple) => ValueSchema::Tuple(TupleSchema {
				name: tuple.name.clone(),
				description: tuple.description.clone(),
				fields: tuple
					.fields
					.iter()
					.map(|field| UnnamedFieldSchema {
						required: field.required,
						description: field.description.clone(),
						schema: self.resolve_inner(&field.schema, visiting),
					})
					.collect(),
			}),
			ValueSchema::Enum(enum_schema) => ValueSchema::Enum(EnumSchema {
				name: enum_schema.name.clone(),
				description: enum_schema.description.clone(),
				variants: enum_schema
					.variants
					.iter()
					.map(|variant| VariantSchema {
						name: variant.name.clone(),
						payload: variant.payload.as_ref().map(|payload| {
							self.resolve_inner(payload, visiting)
						}),
					})
					.collect(),
			}),
			// scalars and wildcards resolve to themselves
			other => other.clone(),
		}
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// A document's schema resolves through the located index, so a holder
	/// rendering a list of its rows follows an edit to the document.
	#[crate::test]
	fn a_document_reference_resolves() {
		let mut registry = SchemaRegistry::default();
		let rows = ValueSchema::List(ListSchema {
			item: Box::new(ValueSchema::document(fwd_path!("TodoItem.bsx"))),
			..default()
		});
		registry.insert_located(fwd_path!("TodoItem.bsx"), todo_item());
		registry
			.resolve(&rows)
			.xpect_eq(ValueSchema::List(ListSchema {
				item: Box::new(registry.resolve(&todo_item())),
				..default()
			}));
	}

	#[derive(Reflect)]
	struct Count(#[allow(dead_code)] u32);

	/// `{ label: String }`, an authored schema that names itself.
	fn todo_item() -> ValueSchema {
		ValueSchema::Struct(StructSchema {
			name: Some("TodoItem".into()),
			description: None,
			allow_additional: false,
			fields: vec![NamedFieldSchema::new(
				"label",
				ValueSchema::String(default()),
			)],
		})
	}

	/// The opaque components every scene carries resolve as text out of the
	/// box, ahead of the `Any` reflection would derive for them.
	#[crate::test]
	fn a_name_and_a_value_are_text() {
		let registry = SchemaRegistry::default();
		let mut types = bevy_reflect::TypeRegistry::default();
		types.register::<Name>();
		let resolver = SchemaResolver::new(&registry, &types);
		for def in [DefId::of::<Name>(), DefId::of::<Value>()] {
			resolver
				.def_schema(&def)
				.unwrap()
				.into_owned()
				.xpect_eq(ValueSchema::String(default()));
		}
	}

	#[crate::test]
	fn resolves_a_reference() {
		let mut registry = SchemaRegistry::default();
		registry.insert(
			def_id!("com.example.todo#count"),
			ValueSchema::of::<i64>(),
		);
		let schema = ValueSchema::reference(def_id!("com.example.todo#count"));
		registry.resolve(&schema).xpect_eq(ValueSchema::of::<i64>());
	}

	#[crate::test]
	fn resolves_nested_list_reference() {
		let mut registry = SchemaRegistry::default();
		registry
			.insert(def_id!("com.example.todo#item"), ValueSchema::of::<i64>());
		let schema = ValueSchema::List(ListSchema {
			item: Box::new(ValueSchema::reference(def_id!(
				"com.example.todo#item"
			))),
			min_items: None,
			max_items: None,
			unique: false,
		});
		let ValueSchema::List(list) = registry.resolve(&schema) else {
			panic!("expected list");
		};
		(*list.item).xpect_eq(ValueSchema::of::<i64>());
	}

	/// A reference the registry does not hold stays one.
	#[crate::test]
	fn an_unresolved_reference_stays() {
		let missing =
			ValueSchema::reference(def_id!("com.example.todo#missing"));
		SchemaRegistry::default()
			.resolve(&missing)
			.xpect_eq(missing);
	}

	/// A reference back into a shape already being expanded is left in place, so
	/// a recursive schema resolves to a finite tree.
	#[crate::test]
	fn cyclic_reference_terminates() {
		let mut registry = SchemaRegistry::default();
		registry.insert(
			def_id!("com.example.todo#a"),
			ValueSchema::reference(def_id!("com.example.todo#b")),
		);
		registry.insert(
			def_id!("com.example.todo#b"),
			ValueSchema::reference(def_id!("com.example.todo#a")),
		);
		registry
			.resolve(&ValueSchema::reference(def_id!("com.example.todo#a")))
			.xpect_eq(ValueSchema::reference(def_id!("com.example.todo#a")));
	}

	/// A type registers under its def id, the only identity.
	#[crate::test]
	fn a_type_registers_by_def_id() {
		let mut registry = SchemaRegistry::default();
		registry.register_type::<Count>();
		registry
			.get(&def_id!("org.beet.core#count"))
			.unwrap()
			.xpect_eq(ValueSchema::of::<Count>());
	}

	/// An authored schema and a reflect-derived one are registered alike.
	#[crate::test]
	async fn an_authored_schema_sits_beside_a_derived_one() {
		let mut registry = SchemaRegistry::default();
		registry.register_type::<Count>();
		registry.insert(
			def_id!("com.example.todo#item"),
			ValueSchema::Struct(StructSchema {
				name: Some("TodoItem".into()),
				description: None,
				allow_additional: false,
				fields: vec![NamedFieldSchema::new(
					"label",
					ValueSchema::String(default()),
				)],
			}),
		);
		let resolver = SchemaResolver::default().with_schemas(&registry);
		ValueSchema::reference(def_id!("com.example.todo#item"))
			.validate_in(resolver, &mut value!({ "label": "buy milk" }))
			.await
			.is_empty()
			.xpect_true();
		ValueSchema::type_ref::<Count>()
			.validate_in(resolver, &mut value!(7u64))
			.await
			.is_empty()
			.xpect_true();
	}

	/// A self-referential Rust type lowers to a reference by its def id,
	/// so registering it is what lets validation follow the recursion instead of
	/// deferring one level in.
	#[crate::test]
	async fn a_recursive_type_validates_to_the_depth_of_its_data() {
		#[derive(Reflect)]
		#[allow(dead_code)]
		struct SidebarNode {
			label: String,
			children: Vec<SidebarNode>,
		}
		let mut registry = SchemaRegistry::default();
		registry.register_type::<SidebarNode>();
		let resolver = SchemaResolver::default().with_schemas(&registry);
		let schema = ValueSchema::of::<SidebarNode>();
		schema
			.validate_in(
				resolver,
				&mut value!({
					"label": "root",
					"children": [{ "label": "child", "children": [] }],
				}),
			)
			.await
			.is_empty()
			.xpect_true();
		// the nested level is really validated, not swallowed as a wildcard
		schema
			.validate_in(
				resolver,
				&mut value!({
					"label": "root",
					"children": [{ "children": [] }],
				}),
			)
			.await
			.is_empty()
			.xpect_false();
	}

	#[crate::test]
	async fn resolved_composable_schema_validates() {
		// a `todos` list of `TodoItem`, the composable case spanning two schemas
		let mut registry = SchemaRegistry::default();
		registry.insert(
			def_id!("com.example.todo#item"),
			ValueSchema::Struct(StructSchema {
				name: Some("TodoItem".into()),
				description: None,
				allow_additional: false,
				fields: vec![NamedFieldSchema::new(
					"label",
					ValueSchema::String(StringSchema::default()),
				)],
			}),
		);
		let list_schema = ValueSchema::List(ListSchema {
			item: Box::new(ValueSchema::reference(def_id!(
				"com.example.todo#item"
			))),
			min_items: None,
			max_items: None,
			unique: false,
		});
		let resolved = registry.resolve(&list_schema);
		// a valid list of todo items passes
		resolved
			.validate(&mut value!([{ "label": "buy milk" }]))
			.await
			.is_empty()
			.xpect_true();
		// a todo item missing its required `label` fails recursively
		resolved
			.validate(&mut value!([{}]))
			.await
			.is_empty()
			.xpect_false();
	}

	/// What a group says of itself resolves with it, so a form showing it
	/// follows an edit.
	#[crate::test]
	fn a_resolved_shape_keeps_its_description() {
		let item = def_id!("com.example.todo#item");
		let mut registry = SchemaRegistry::default();
		registry.insert(
			item.clone(),
			ValueSchema::Struct(StructSchema {
				description: Some("What to do".into()),
				..default()
			}),
		);
		registry
			.resolve(&ValueSchema::reference(item))
			.description()
			.unwrap()
			.as_str()
			.xpect_eq("What to do");
	}
}
