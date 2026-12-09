//! The by-name schema registry backing authored, composable and remote schemas.
//!
//! A [`SchemaRef::Name`] names another schema rather than inlining it, so
//! schemas form a graph mirroring the template graph. [`SchemaRegistry`] is the
//! index that resolves those names, and it holds authored schemas (a schema
//! document) beside reflect-derived ones: one namespace, because
//! an authored schema and a reflect-derived one are the same kind of thing.
//!
//! Identity is the **full** key: a Rust type's [`DefId`], an authored name,
//! or the package path of a schema document that declares no name. The short
//! name of an authored `::` path is authoring sugar, indexed as an alias; a
//! short name several full keys share is ambiguous, diagnosed where the
//! collision is created and resolving to nothing rather than to whichever
//! registered first.
//!
//! References may resolve asynchronously (a schema
//! document still being read), so a name that is not yet registered defers to
//! [`ValueSchema::Any`] rather than erroring.

use crate::prelude::*;
use bevy::reflect::Typed;

/// A by-name index of authored and type schemas, the manifest a reactive client
/// layer reads and the resolver for [`SchemaRef::Name`].
///
/// [`SchemaRegistry::located`] is the by-*location* index beside it, which a
/// schema document read out of a store registers into.
#[derive(Debug, Clone, Resource)]
pub struct SchemaRegistry {
	/// Keyed by full identity: a Rust type's def id or an authored name.
	schemas: HashMap<SmolStr, ValueSchema>,
	/// Short name to every full key ending in it. One key resolves, several are
	/// a collision.
	aliases: HashMap<SmolStr, Vec<SmolStr>>,
	/// A document's package and package absolute path, to where its schema
	/// stands: the key it is stored under, a pointer into `schemas` rather
	/// than a second copy, so the by-name and by-location views of one schema
	/// can never disagree.
	located: HashMap<LocatedKey, Located>,
	/// A reference with its extension left off, to the document's path.
	located_aliases: HashMap<FwdPath, FwdPath>,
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

/// Where a located document's schema stands.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Located {
	/// Landed, stored under this key.
	Schema(SmolStr),
	/// Named by its package, its record not yet landed.
	Pending,
	/// Landed, declaring no field, so no schema.
	NoField,
}

impl Default for SchemaRegistry {
	fn default() -> Self { Self::new() }
}

impl SchemaRegistry {
	/// A registry holding only the intrinsic schemas: the meta-schema, the
	/// scene, and the text schema of the two opaque components every scene
	/// carries.
	///
	/// All are intrinsic rather than opt-in. A schema is itself a value with a
	/// schema, so every registry can describe its own contents and a schema
	/// document validates wherever it is read; and a scene is the shape every
	/// beet page is, so a scene document validates wherever it is read too,
	/// each component against whatever this registry holds under its key.
	/// [`Name`] and [`Value`] derive `Any` from reflection, which nothing can
	/// edit, so the by-name entry that wins over reflection makes each text and
	/// an inspector edits both in a text field. A bevy `Color` is described
	/// by name, [`ValueSchema::COLOR`], and so are the protocol's two
	/// references, [`BlobRef`] and [`StrongRef`] by def id, so their entries
	/// are here too.
	pub fn new() -> Self {
		let mut registry = Self {
			schemas: HashMap::default(),
			aliases: HashMap::default(),
			located: HashMap::default(),
			located_aliases: HashMap::default(),
		};
		registry
			.insert(DefId::of::<ValueSchema>().as_str(), ValueSchema::meta())
			.insert(ValueSchema::SCENE, ValueSchema::scene())
			.insert(
				DefId::of::<Name>().as_str(),
				ValueSchema::String(default()),
			)
			.insert(
				DefId::of::<Value>().as_str(),
				ValueSchema::String(default()),
			)
			.insert(BlobRef::DEF.as_str(), BlobRef::wire_schema())
			.insert(StrongRef::DEF.as_str(), StrongRef::wire_schema());
		#[cfg(feature = "bevy_color")]
		registry.insert(ValueSchema::COLOR, ValueSchema::color());
		registry
	}

	/// Register `schema` under `name`, its full identity key.
	///
	/// Re-registering a key replaces it, which is how an edited schema document
	/// updates in place.
	pub fn insert(
		&mut self,
		name: impl Into<SmolStr>,
		schema: ValueSchema,
	) -> &mut Self {
		let name = name.into();
		let short = TypeName::new(name.clone()).short();
		if short != name {
			let keys = self.aliases.entry(short.clone()).or_default();
			if !keys.contains(&name) {
				keys.push(name.clone());
				if keys.len() > 1 {
					warn!(
						"schema short name `{short}` is ambiguous between {}; \
						reference one of them by its full path",
						keys.join(", ")
					);
				}
			}
		}
		self.schemas.insert(name, schema);
		self
	}

	/// Register the reflect-derived schema of `T` under its [`DefId`], what a
	/// [`SchemaRef::Def`] names and a scene body keys it by.
	///
	/// # Panics
	/// Panics when `T` names no def id, see [`DefId::of`].
	pub fn register_type<T: TypePath + Typed>(&mut self) {
		self.insert(DefId::of::<T>().as_str(), ValueSchema::of::<T>());
	}

	/// Register the schema of the schema document at `path`, read with no
	/// package in hand, the by-location index a [`SchemaRef::Document`]
	/// resolves through ([`insert_located_in`](Self::insert_located_in)).
	pub fn insert_located(
		&mut self,
		path: impl Into<FwdPath>,
		schema: ValueSchema,
	) {
		self.locate_schema(None, path.into(), schema);
	}

	/// Register the schema of the document at `path` of `package`.
	///
	/// The schema is stored **once**, in the one by-name namespace, under the
	/// name it declares for itself or, declaring none, under its package and
	/// path; the by-location index holds that key alone. So an authored
	/// schema joins the namespace beside the reflect-derived ones (a
	/// `Reference("TodoItem")` in a document that only composes the row
	/// schema resolves to it), and editing it by either route is what the
	/// other route then reads. Re-registering replaces it, which is how a
	/// changed scene record's schema reaches every instance.
	pub fn insert_located_in(
		&mut self,
		package: &PackageKey,
		path: impl Into<FwdPath>,
		schema: ValueSchema,
	) {
		self.locate_schema(Some(package.clone()), path.into(), schema);
	}

	/// Register `schema` under its own name, else its package and path.
	fn locate_schema(
		&mut self,
		package: Option<PackageKey>,
		path: FwdPath,
		schema: ValueSchema,
	) {
		let key = self.located_key(package, &path);
		let name = match (schema.name(), &key.package) {
			(Some(name), _) => name.clone(),
			(None, None) => SmolStr::from(key.path.as_str()),
			(None, Some(package)) => {
				SmolStr::from(format!("{package}/{}", key.path))
			}
		};
		self.insert(name.clone(), schema);
		self.located.insert(key, Located::Schema(name));
	}

	/// Record that the document at `path`, read with no package in hand,
	/// declares no field ([`insert_no_field_in`](Self::insert_no_field_in)).
	pub fn insert_no_field(&mut self, path: impl Into<FwdPath>) {
		let key = self.located_key(None, &path.into());
		self.located.insert(key, Located::NoField);
	}

	/// Record that the document at `path` of `package` declares no field, so
	/// a reference to its schema is missing rather than loading.
	pub fn insert_no_field_in(
		&mut self,
		package: &PackageKey,
		path: impl Into<FwdPath>,
	) {
		let key = self.located_key(Some(package.clone()), &path.into());
		self.located.insert(key, Located::NoField);
	}

	/// Record that the schema document at `path`, read with no package in
	/// hand, is still loading ([`expect_located_in`](Self::expect_located_in)).
	pub fn expect_located(&mut self, path: impl Into<FwdPath>) {
		let key = self.located_key(None, &path.into());
		self.located.entry(key).or_insert(Located::Pending);
	}

	/// Record that `package` names the document at `path`, its record not yet
	/// landed, so a reference to it loads rather than missing. One already
	/// landed keeps its entry.
	pub fn expect_located_in(
		&mut self,
		package: &PackageKey,
		path: impl Into<FwdPath>,
	) {
		let key = self.located_key(Some(package.clone()), &path.into());
		self.located.entry(key).or_insert(Located::Pending);
	}

	/// The by-location key of `path` in `package`, its alias followed.
	fn located_key(
		&self,
		package: Option<PackageKey>,
		path: &FwdPath,
	) -> LocatedKey {
		LocatedKey {
			package,
			path: self.full_path(path).clone(),
		}
	}

	/// The schema of the schema document at `path`, if it has arrived, in
	/// whichever package holds it alone.
	pub fn located(&self, path: &FwdPath) -> Option<&ValueSchema> {
		match self.lookup_located(None, path) {
			SchemaLookup::Found(schema) => Some(schema),
			_ => None,
		}
	}

	/// Where the schema of the document at `path` stands: in `package`, or
	/// with none named in whichever package holds the path alone, several
	/// holding it being missing rather than a guess. A schema found wins over
	/// a document declaring no field, so a schema document read from its file
	/// stands though its package compiled it to a scene with no fields.
	pub fn lookup_located(
		&self,
		package: Option<&PackageKey>,
		path: &FwdPath,
	) -> SchemaLookup<'_> {
		let path = self.full_path(path);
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
				Located::Schema(key) => self.schemas.get(key),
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
		let path = self.full_path(path);
		self.located.iter().any(|(key, located)| {
			&key.path == path && *located != Located::Pending
		})
	}

	/// Whether a package names the document at `path` and its record has not
	/// landed, so its schema arrives with its scene record rather than by
	/// reading its source.
	pub fn is_a_package_document(&self, path: &FwdPath) -> bool {
		let path = self.full_path(path);
		self.located.iter().any(|(key, located)| {
			key.package.is_some()
				&& &key.path == path
				&& *located == Located::Pending
		})
	}

	/// Have `alias`, a reference with its extension left off, locate the
	/// document at `path`.
	pub fn alias_located(
		&mut self,
		alias: impl Into<FwdPath>,
		path: impl Into<FwdPath>,
	) {
		let (alias, path) = (alias.into(), path.into());
		if alias != path {
			self.located_aliases.insert(alias, path);
		}
	}

	/// The path `path` is [aliased](Self::alias_located) to, else itself.
	fn full_path<'a>(&'a self, path: &'a FwdPath) -> &'a FwdPath {
		self.located_aliases.get(path).unwrap_or(path)
	}

	/// The raw (still-referencing) schema registered under `name`, matching the
	/// full key first and a short-name alias second.
	///
	/// An ambiguous short name resolves to `None`: a collision is never resolved
	/// first-wins. Use [`try_get`](Self::try_get) to fail loudly instead.
	pub fn get(&self, name: &str) -> Option<&ValueSchema> {
		self.schemas.get(name).or_else(|| {
			self.unique_alias(name)
				.and_then(|key| self.schemas.get(key))
		})
	}

	/// [`get`](Self::get), naming both candidates when `name` is an ambiguous
	/// short name.
	pub fn try_get(&self, name: &str) -> Result<Option<&ValueSchema>> {
		if self.schemas.contains_key(name) {
			return Ok(self.schemas.get(name));
		}
		match self.aliases.get(name).map(Vec::as_slice) {
			Some([key]) => Ok(self.schemas.get(key)),
			Some(keys) => bevybail!(
				"schema short name `{name}` is ambiguous between {}",
				keys.join(", ")
			),
			None => Ok(None),
		}
	}

	/// Whether a schema is registered under `name`.
	pub fn contains(&self, name: &str) -> bool { self.get(name).is_some() }

	/// The number of registered schemas, the intrinsic ones included.
	pub fn len(&self) -> usize { self.schemas.len() }

	/// Whether the registry is empty, which a registry built by
	/// [`new`](Self::new) never is.
	pub fn is_empty(&self) -> bool { self.schemas.is_empty() }

	/// Every registered name paired with its schema.
	pub fn iter(&self) -> impl Iterator<Item = (&SmolStr, &ValueSchema)> {
		self.schemas.iter()
	}

	/// Resolve `schema` against this registry, replacing every
	/// [`SchemaRef::Name`] with the named schema recursively.
	///
	/// An unregistered reference stays deferred as [`ValueSchema::Any`], so a
	/// schema still arriving validates as a wildcard until it does. A reference
	/// back to a name already being expanded is left as a reference, so a
	/// recursive schema (the meta-schema is one) resolves to a finite tree
	/// rather than expanding forever; validation follows it lazily instead.
	pub fn resolve(&self, schema: &ValueSchema) -> ValueSchema {
		self.resolve_inner(schema, &mut Vec::new())
	}

	/// Resolve a named reference directly, the entrypoint a tag resolution uses.
	///
	/// Returns [`ValueSchema::Any`] when the name is not (yet) registered.
	pub fn resolve_name(&self, name: &str) -> ValueSchema {
		match self.get(name) {
			Some(schema) => {
				self.resolve_inner(schema, &mut vec![SmolStr::from(name)])
			}
			None => ValueSchema::Any,
		}
	}

	/// The sole full key `short` aliases, or `None` when it aliases several.
	fn unique_alias(&self, short: &str) -> Option<&SmolStr> {
		match self.aliases.get(short)?.as_slice() {
			[key] => Some(key),
			_ => None,
		}
	}

	fn resolve_inner(
		&self,
		schema: &ValueSchema,
		visiting: &mut Vec<SmolStr>,
	) -> ValueSchema {
		match schema {
			ValueSchema::Ref(SchemaRef::Name(name)) => {
				if visiting.iter().any(|visited| visited == name) {
					return schema.clone();
				}
				let Some(target) = self.get(name) else {
					return ValueSchema::Any;
				};
				visiting.push(name.clone());
				let resolved = self.resolve_inner(target, visiting);
				visiting.pop();
				resolved
			}
			// a document's schema, as the located index answers it, so a
			// holder rendering it follows an edit to that document
			ValueSchema::Ref(SchemaRef::Document(path)) => {
				let key = SmolStr::from(path.as_str());
				if visiting.contains(&key) {
					return schema.clone();
				}
				let target = path.fwd_path().ok().and_then(|path| {
					match self.lookup_located(None, &path) {
						SchemaLookup::Found(target) => Some(target.clone()),
						_ => None,
					}
				});
				let Some(target) = target else {
					return schema.clone();
				};
				visiting.push(key);
				let resolved = self.resolve_inner(&target, visiting);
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
					description: None,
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
				description: None,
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
				description: None,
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
				.type_schema(&def)
				.unwrap()
				.into_owned()
				.xpect_eq(ValueSchema::String(default()));
		}
	}

	#[crate::test]
	fn resolves_a_reference() {
		let mut registry = SchemaRegistry::default();
		registry.insert("Count", ValueSchema::of::<i64>());
		let schema = ValueSchema::reference("Count");
		registry.resolve(&schema).xpect_eq(ValueSchema::of::<i64>());
	}

	#[crate::test]
	fn unresolved_reference_is_wildcard() {
		let registry = SchemaRegistry::default();
		registry
			.resolve(&ValueSchema::reference("Missing"))
			.xpect_eq(ValueSchema::Any);
	}

	#[crate::test]
	fn resolves_nested_list_reference() {
		let mut registry = SchemaRegistry::default();
		registry.insert("Item", ValueSchema::of::<i64>());
		let schema = ValueSchema::List(ListSchema {
			item: Box::new(ValueSchema::reference("Item")),
			min_items: None,
			max_items: None,
			unique: false,
		});
		let ValueSchema::List(list) = registry.resolve(&schema) else {
			panic!("expected list");
		};
		(*list.item).xpect_eq(ValueSchema::of::<i64>());
	}

	/// A reference back into a name already being expanded is left in place, so
	/// a recursive schema resolves to a finite tree.
	#[crate::test]
	fn cyclic_reference_terminates() {
		let mut registry = SchemaRegistry::default();
		registry.insert("A", ValueSchema::reference("B"));
		registry.insert("B", ValueSchema::reference("A"));
		registry
			.resolve_name("A")
			.xpect_eq(ValueSchema::reference("A"));
	}

	/// A type registers under its def id, the only identity.
	#[crate::test]
	fn a_type_registers_by_def_id() {
		let mut registry = SchemaRegistry::default();
		registry.register_type::<Count>();
		registry
			.get("org.beet.core#count")
			.unwrap()
			.xpect_eq(ValueSchema::of::<Count>());
	}

	/// A generic key aliases as its reflect short path, every segment shortened.
	#[crate::test]
	fn a_generic_short_name_shortens_every_segment() {
		let mut registry = SchemaRegistry::default();
		registry.insert("a::Wrap<alloc::string::String>", ValueSchema::Any);
		registry.get("Wrap<String>").is_some().xpect_true();
	}

	/// Two full keys sharing a short name are a collision: it resolves to
	/// nothing rather than to whichever registered first, and asking loudly
	/// names both candidates.
	#[crate::test]
	fn an_ambiguous_short_name_never_first_wins() {
		let mut registry = SchemaRegistry::default();
		registry.insert("a::Item", ValueSchema::of::<i64>());
		registry.insert("b::Item", ValueSchema::of::<String>());
		registry.get("Item").is_none().xpect_true();
		registry
			.try_get("Item")
			.unwrap_err()
			.to_string()
			.xpect_contains("a::Item")
			.xpect_contains("b::Item");
		// each is still reachable by its full key
		registry
			.get("a::Item")
			.unwrap()
			.xpect_eq(ValueSchema::of::<i64>());
	}

	/// An authored schema and a reflect-derived one share the one namespace.
	#[crate::test]
	async fn an_authored_schema_sits_beside_a_derived_one() {
		let mut registry = SchemaRegistry::default();
		registry.register_type::<Count>();
		registry.insert(
			"TodoItem",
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
		ValueSchema::reference("TodoItem")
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

	/// A schema document that names itself joins the by-name namespace, so a
	/// document composing it by reference resolves without knowing where it is
	/// stored. One declaring no name is keyed by its path instead.
	#[crate::test]
	fn a_schema_document_is_keyed_by_its_name_or_its_path() {
		let mut registry = SchemaRegistry::default();
		registry.insert_located(fwd_path!("schema/todo.json"), todo_item());
		registry.get("TodoItem").unwrap().xpect_eq(todo_item());

		registry.insert_located(
			fwd_path!("schema/count.json"),
			ValueSchema::of::<i64>(),
		);
		registry
			.get("schema/count.json")
			.unwrap()
			.xpect_eq(ValueSchema::of::<i64>());
	}

	/// The by-location index points at the one stored schema rather than
	/// holding a copy, so editing it by name is what a read by location sees.
	#[crate::test]
	fn a_located_schema_is_stored_once() {
		let mut registry = SchemaRegistry::default();
		let path = fwd_path!("schema/todo.json");
		registry.insert_located(path.clone(), todo_item());
		registry.insert("TodoItem", ValueSchema::of::<i64>());
		registry
			.located(&path)
			.unwrap()
			.xpect_eq(ValueSchema::of::<i64>());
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
			"TodoItem",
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
			item: Box::new(ValueSchema::reference("TodoItem")),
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
}
