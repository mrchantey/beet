//! [`SchemaResolver`]: the registries a schema resolves its indirections against.
use crate::prelude::*;
use alloc::borrow::Cow;
use bevy_reflect::TypeRegistry;

/// The registries a [`ValueSchema`] or [`SchemaRef`] resolves against,
/// threaded through every resolution and validation seam.
///
/// [`SchemaRegistry`] holds the shapes registered by def id and the fields
/// each document declares. Bevy's [`TypeRegistry`] is the reflect fallback a
/// [`SchemaRef::Def`] resolves through, and the only place the schema layer
/// meets reflection: the schema registry answers first, so a hand-authored
/// schema registered under a def id wins over what reflection would derive for
/// it. A def id resolves to its type through [`DefIds`], a world's own where
/// [`with_def_ids`](Self::with_def_ids) gives one.
///
/// Both borrows are optional, so [`SchemaResolver::default`] follows nothing
/// and a walk takes each reference for a wildcard. A document reference is told
/// apart ([`SchemaLookup`]): only one still loading defers, and one missing or
/// cyclic is an error.
#[derive(Default, Clone, Copy)]
pub struct SchemaResolver<'a> {
	schemas: Option<&'a SchemaRegistry>,
	types: Option<&'a TypeRegistry>,
	/// The def id of each of `types`, built on demand where absent.
	def_ids: Option<&'a DefIds>,
	/// The package a [`SchemaRef::Document`] resolves in, else whichever
	/// package holds its path alone.
	package: Option<&'a PackageKey>,
	/// Whether a document not in hand is still loading rather than missing,
	/// for a check that sees one document and defers the rest.
	defer_documents: bool,
	/// The shape named by a def id the walk is within, so one naming itself
	/// resolves with no registry.
	within: Option<&'a SchemaScope<'a>>,
}

/// A struct named by its def id that a walk is within, and the one around
/// that.
#[derive(Clone, Copy)]
pub(crate) struct SchemaScope<'a> {
	schema: &'a ValueSchema,
	around: Option<&'a SchemaScope<'a>>,
}

impl<'a> SchemaScope<'a> {
	fn find(&self, def: &DefId) -> Option<&'a ValueSchema> {
		match self.schema.name().is_some_and(|name| name == def.as_str()) {
			true => Some(self.schema),
			false => self.around?.find(def),
		}
	}
}

/// What a [`SchemaRef`] names, as [`SchemaResolver::lookup`] finds it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SchemaLookup<'a> {
	/// The schema it names.
	Found(&'a ValueSchema),
	/// Not yet arrived: a document its package names whose record has not
	/// landed, or a def id not registered. The one outcome that defers.
	Loading,
	/// No such document, or one declaring no field.
	Missing,
	/// A chain of references reaching itself with no composite between,
	/// `A`'s root naming `B`'s naming `A`, or a nullable `A`.
	Cyclic,
}

impl<'a> SchemaLookup<'a> {
	/// The schema found, if one was.
	pub fn found(self) -> Option<&'a ValueSchema> {
		match self {
			Self::Found(schema) => Some(schema),
			_ => None,
		}
	}
}

impl core::fmt::Debug for SchemaResolver<'_> {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.debug_struct("SchemaResolver")
			.field("schemas", &self.schemas.is_some())
			.field("types", &self.types.is_some())
			.finish()
	}
}

/// Bound on a chain of references with no composite between, so a cyclic
/// graph (`A -> B -> A`) terminates rather than looping.
const MAX_REFERENCE_HOPS: usize = 64;

impl<'a> SchemaResolver<'a> {
	/// A resolver over both registries.
	pub fn new(schemas: &'a SchemaRegistry, types: &'a TypeRegistry) -> Self {
		Self {
			schemas: Some(schemas),
			types: Some(types),
			def_ids: None,
			package: None,
			defer_documents: false,
			within: None,
		}
	}

	/// Resolve each [`SchemaRef::Document`] in `package`, the key its loader
	/// names it by.
	pub fn with_package(mut self, package: &'a PackageKey) -> Self {
		self.package = Some(package);
		self
	}

	/// Count a document not in hand as still loading, for a check seeing one
	/// document that defers the rest to the compile.
	pub fn deferring_documents(mut self) -> Self {
		self.defer_documents = true;
		self
	}

	/// The scope of a walk entering `schema`, a struct.
	pub(crate) fn scope(&self, schema: &'a ValueSchema) -> SchemaScope<'a> {
		SchemaScope {
			schema,
			around: self.within,
		}
	}

	/// Resolve a def id nothing registers against the shapes the walk is
	/// within, `scope` the innermost: a shape naming itself holds its own
	/// reference, whether or not a registry holds the shape.
	pub(crate) fn within(mut self, scope: &'a SchemaScope<'a>) -> Self {
		self.within = Some(scope);
		self
	}

	/// Add the schema registry.
	pub fn with_schemas(mut self, schemas: &'a SchemaRegistry) -> Self {
		self.schemas = Some(schemas);
		self
	}

	/// Add bevy's type registry, the reflect fallback.
	pub fn with_types(mut self, types: &'a TypeRegistry) -> Self {
		self.types = Some(types);
		self
	}

	/// Add the def id index of the type registry, which a scene body's keys
	/// resolve through.
	pub fn with_def_ids(mut self, def_ids: &'a DefIds) -> Self {
		self.def_ids = Some(def_ids);
		self
	}

	/// The schema registry, when this resolver has one.
	pub fn registry(&self) -> Option<&'a SchemaRegistry> { self.schemas }

	/// Bevy's type registry, when this resolver has one.
	pub fn types(&self) -> Option<&'a TypeRegistry> { self.types }

	/// The def id index of [`types`](Self::types), when this resolver has one.
	pub fn def_ids(&self) -> Option<&'a DefIds> { self.def_ids }

	/// The shape registered under `def`, following a chain of references to
	/// the first schema that is not itself one.
	///
	/// `None` when the def id is unregistered or when the chain cycles.
	/// Self-recursion is *not* a cycle: a schema reaches its own reference only
	/// by descending into data, which is finite.
	pub fn schema(&self, def: &DefId) -> Option<&'a ValueSchema> {
		self.settle(self.registered_def(def)).found()
	}

	/// The schema registered under `def`, else the shape around this walk
	/// `def` names.
	fn registered_def(&self, def: &DefId) -> SchemaLookup<'a> {
		self.schemas
			.and_then(|schemas| schemas.get(def))
			.or_else(|| self.within?.find(def))
			.map(SchemaLookup::Found)
			.unwrap_or(SchemaLookup::Loading)
	}

	/// The fields the document at `path` declares, one not in hand loading
	/// where this resolver defers it.
	fn located_document(&self, path: &FwdPath) -> SchemaLookup<'a> {
		let found = match self.schemas {
			Some(schemas) => schemas.lookup_located(self.package, path),
			None => SchemaLookup::Missing,
		};
		match found {
			SchemaLookup::Missing if self.defer_documents => {
				SchemaLookup::Loading
			}
			found => found,
		}
	}

	/// `first`, a reference followed to the first schema that is not itself
	/// one, cyclic where it reaches itself: through references alone, or
	/// through a nullable value, which holds the same value again. So a walk
	/// following what this finds always ends.
	fn settle(&self, first: SchemaLookup<'a>) -> SchemaLookup<'a> {
		let SchemaLookup::Found(mut schema) = first else {
			return first;
		};
		let mut settled = None;
		for _ in 0..MAX_REFERENCE_HOPS {
			if !matches!(schema, ValueSchema::Ref(_)) {
				settled.get_or_insert(schema);
			}
			let next = match schema.through_optional() {
				ValueSchema::Ref(SchemaRef::Def(def)) => {
					self.registered_def(def)
				}
				ValueSchema::Ref(SchemaRef::Document(path)) => {
					match path.fwd_path() {
						Ok(path) => self.located_document(&path),
						Err(_) => SchemaLookup::Missing,
					}
				}
				_ => return SchemaLookup::Found(settled.unwrap_or(schema)),
			};
			schema = match (next, settled) {
				(SchemaLookup::Found(next), _) => next,
				(_, Some(settled)) => return SchemaLookup::Found(settled),
				(next, None) => return next,
			};
		}
		SchemaLookup::Cyclic
	}

	/// Follow one [`SchemaRef`] to the schema it names, `None` for anything
	/// but [found](SchemaLookup::Found) ([`lookup`](Self::lookup)).
	pub fn follow(&self, schema_ref: &SchemaRef) -> Option<&'a ValueSchema> {
		self.lookup(schema_ref).found()
	}

	/// Follow one [`SchemaRef`] to what it names, where the walk meets it.
	///
	/// A def id not registered loads, unless it names a shape the walk is
	/// within. A document is found, loading (its package names it, its record
	/// not landed) or missing. Either is cyclic where it reaches itself with
	/// no composite between, ie a document whose root names another's whose
	/// root names it again. An [`AtField`](SchemaRef::AtField) only the
	/// struct holding it can resolve, so it is bound before the walk descends
	/// and loads here.
	///
	/// A [`Def`](SchemaRef::Def) resolves through the schema registry here
	/// rather than through reflection, because reflection builds an owned
	/// schema and this hop borrows. The reflect fallback lives at the
	/// declaration seam ([`ValueSchema::resolve`]), which returns one.
	pub fn lookup(&self, schema_ref: &SchemaRef) -> SchemaLookup<'a> {
		self.settle(match schema_ref {
			SchemaRef::Def(def) => self.registered_def(def),
			SchemaRef::Document(path) => match path.fwd_path() {
				Ok(path) => self.located_document(&path),
				Err(_) => SchemaLookup::Missing,
			},
			SchemaRef::AtField(_) => SchemaLookup::Loading,
		})
	}

	/// The schema of the document at `path` of the resolver's package, once
	/// it has arrived.
	pub fn located(&self, path: &FwdPath) -> Option<&'a ValueSchema> {
		self.settle(self.located_document(path)).found()
	}

	/// The shape `def` names: the schema registry's, borrowed, else the one
	/// reflection derives of the registered Rust type, owned.
	pub fn def_schema(&self, def: &DefId) -> Result<Cow<'a, ValueSchema>> {
		if let Some(schema) = self.schema(def) {
			return Cow::Borrowed(schema).xok();
		}
		match (self.types, self.def_ids) {
			(Some(types), Some(def_ids)) => def_ids.find(types, def)?,
			(Some(types), None) => DefIds::default().find(types, def)?,
			(None, _) => None,
		}
		.ok_or_else(|| bevyhow!("no schema is registered as `{def}`"))?
		.type_info()
		.xmap(ValueSchema::from_type_info)
		.xmap(Cow::<'a, ValueSchema>::Owned)
		.xok()
	}
}

impl ValueSchema {
	/// This schema with its outermost [`SchemaRef`] followed, or itself when it
	/// names nothing.
	///
	/// One hop, not a deep expansion: [`SchemaRegistry::resolve`] is the eager
	/// walk, and validation follows a reference lazily where it meets it. A
	/// document still loading defers to [`ValueSchema::Any`], and so does
	/// [`AtField`](SchemaRef::AtField), which only the struct holding it can
	/// answer. A document missing or cyclic errors, never validating as `Any`,
	/// and so does an unregistered [`Def`](SchemaRef::Def), a build
	/// mistake rather than a late arrival.
	pub fn resolve(&self, resolver: SchemaResolver<'_>) -> Result<ValueSchema> {
		match self {
			Self::Ref(SchemaRef::Def(def)) => {
				resolver.def_schema(def).map(Cow::into_owned)
			}
			Self::Ref(schema_ref) => match resolver.lookup(schema_ref) {
				SchemaLookup::Found(schema) => schema.clone().xok(),
				SchemaLookup::Loading => ValueSchema::Any.xok(),
				SchemaLookup::Missing => {
					bevybail!("the schema of {schema_ref} is missing")
				}
				SchemaLookup::Cyclic => {
					bevybail!("the schema of {schema_ref} names itself")
				}
			},
			schema => schema.clone().xok(),
		}
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	#[derive(Reflect)]
	struct ResolverCount(#[allow(dead_code)] u32);

	#[crate::test]
	fn follows_a_reference_chain() {
		let mut registry = SchemaRegistry::default();
		registry.insert(
			def_id!("com.example.todo#a"),
			ValueSchema::reference(def_id!("com.example.todo#b")),
		);
		registry
			.insert(def_id!("com.example.todo#b"), ValueSchema::of::<i64>());
		SchemaResolver::default()
			.with_schemas(&registry)
			.schema(&def_id!("com.example.todo#a"))
			.unwrap()
			.xpect_eq(ValueSchema::of::<i64>());
	}

	#[crate::test]
	fn a_cyclic_chain_names_no_schema() {
		let mut registry = SchemaRegistry::default();
		registry.insert(
			def_id!("com.example.todo#a"),
			ValueSchema::reference(def_id!("com.example.todo#b")),
		);
		registry.insert(
			def_id!("com.example.todo#b"),
			ValueSchema::reference(def_id!("com.example.todo#a")),
		);
		SchemaResolver::default()
			.with_schemas(&registry)
			.schema(&def_id!("com.example.todo#a"))
			.is_none()
			.xpect_true();
	}

	/// The schema registry answers before reflection, which is how a [`Name`]
	/// reads as text though its type is opaque.
	#[crate::test]
	fn an_authored_schema_wins_over_reflection() {
		let mut types = bevy_reflect::TypeRegistry::default();
		types.register::<ResolverCount>();
		let mut registry = SchemaRegistry::default();
		registry.insert(DefId::of::<ResolverCount>(), ValueSchema::of::<i64>());
		SchemaResolver::new(&registry, &types)
			.def_schema(&DefId::of::<ResolverCount>())
			.unwrap()
			.into_owned()
			.xpect_eq(ValueSchema::of::<i64>());
	}

	/// A document reference is found, loading, missing or cyclic, and only
	/// loading defers.
	#[crate::test]
	async fn a_document_lookup_tells_its_four_outcomes() {
		let package = PackageKey::parse("did:web:alice.test/pkg#main").unwrap();
		let mut registry = SchemaRegistry::default();
		registry.insert_located_in(
			&package,
			fwd_path!("Part.bsx"),
			ValueSchema::of::<i64>(),
		);
		registry.expect_located_in(&package, fwd_path!("Late.bsx"));
		registry.insert_no_field_in(&package, fwd_path!("Plain.bsx"));
		registry.insert_located_in(
			&package,
			fwd_path!("A.bsx"),
			ValueSchema::document(fwd_path!("B.bsx")),
		);
		registry.insert_located_in(
			&package,
			fwd_path!("B.bsx"),
			ValueSchema::document(fwd_path!("A.bsx")),
		);
		let resolver = SchemaResolver::default()
			.with_schemas(&registry)
			.with_package(&package);
		let lookup = |path: &str| {
			resolver.lookup(&SchemaRef::Document(DocPath::parse(path).unwrap()))
		};
		lookup("Part.bsx")
			.xpect_eq(SchemaLookup::Found(&ValueSchema::of::<i64>()));
		lookup("Late.bsx").xpect_eq(SchemaLookup::Loading);
		lookup("Plain.bsx").xpect_eq(SchemaLookup::Missing);
		lookup("Gone.bsx").xpect_eq(SchemaLookup::Missing);
		lookup("A.bsx").xpect_eq(SchemaLookup::Cyclic);
		// loading defers, missing and cyclic never validate as anything
		for (path, valid) in
			[("Late.bsx", true), ("Plain.bsx", false), ("A.bsx", false)]
		{
			ValueSchema::document(FwdPath::new(path).unwrap())
				.validate_in(resolver, &mut value!("anything"))
				.await
				.is_empty()
				.xpect_eq(valid);
		}
	}

	/// One path in two packages is two entries, each package reading its own.
	#[crate::test]
	fn one_path_in_two_packages_is_two_entries() {
		let key = |name: &str| {
			PackageKey::parse(&format!("did:web:alice.test/{name}#main"))
				.unwrap()
		};
		let (first, second) = (key("first"), key("second"));
		let mut registry = SchemaRegistry::default();
		registry.insert_located_in(
			&first,
			fwd_path!("Card.bsx"),
			ValueSchema::of::<i64>(),
		);
		registry.insert_located_in(
			&second,
			fwd_path!("Card.bsx"),
			ValueSchema::of::<bool>(),
		);
		for (package, schema) in [
			(&first, ValueSchema::of::<i64>()),
			(&second, ValueSchema::of::<bool>()),
		] {
			SchemaResolver::default()
				.with_schemas(&registry)
				.with_package(package)
				.located(&fwd_path!("Card.bsx"))
				.unwrap()
				.clone()
				.xpect_eq(schema);
		}
		// with no package named, a path two packages hold is no guess
		registry.located(&fwd_path!("Card.bsx")).xpect_none();
	}

	#[crate::test]
	fn an_unregistered_type_errors() {
		SchemaResolver::default()
			.def_schema(&def_id!("org.beet.nope#nope"))
			.unwrap_err()
			.to_string()
			.xpect_contains("org.beet.nope#nope");
	}

	/// A shape reaching only itself through a nullable value, by id, by
	/// document or by both, is cyclic: a walk following it would never end.
	#[crate::test]
	async fn a_nullable_shape_of_itself_is_cyclic() {
		let nullable =
			|schema: ValueSchema| ValueSchema::Optional(Box::new(schema));
		let one = def_id!("com.example.todo#one");
		let other = def_id!("com.example.todo#other");
		let document = || ValueSchema::document(fwd_path!("Node.bsx"));
		let mut registry = SchemaRegistry::default();
		registry
			.insert(one.clone(), nullable(ValueSchema::reference(one.clone())));
		registry.insert(other.clone(), nullable(document()));
		registry.insert_located(
			fwd_path!("Node.bsx"),
			nullable(ValueSchema::reference(other.clone())),
		);
		let resolver = SchemaResolver::default().with_schemas(&registry);
		for schema in [
			ValueSchema::reference(one),
			ValueSchema::reference(other),
			document(),
		] {
			schema
				.validate_in(resolver, &mut value!(5))
				.await
				.first()
				.unwrap()
				.to_string()
				.xpect_contains("names itself");
			schema.through_references(resolver).xpect_eq(schema.clone());
		}
	}

	/// A shape naming itself is checked as deep as its value goes with no
	/// registry holding it, as a store checks a record.
	#[crate::test]
	async fn a_shape_naming_itself_is_checked_alone() {
		let comment = def_id!("com.example.todo#comment");
		let fields = |replies: ValueSchema| {
			ValueSchema::Struct(StructSchema {
				name: Some(comment.as_str().into()),
				fields: vec![
					NamedFieldSchema::new(
						"text",
						ValueSchema::String(default()),
					),
					NamedFieldSchema::new(
						"replies",
						ValueSchema::List(ListSchema {
							item: Box::new(replies),
							..default()
						}),
					)
					.optional(),
				],
				..default()
			})
		};
		let schema = fields(ValueSchema::reference(comment.clone()))
			.inline_defs(&|_| {
				fields(ValueSchema::reference(comment.clone())).xsome()
			});
		let reply = |innermost: Value| {
			value!({ "text": "a", "replies": [
				{ "text": "b", "replies": [
					{ "text": "c", "replies": [innermost] }
				] }
			] })
		};
		schema
			.clone()
			.xpect_eq(fields(ValueSchema::reference(comment.clone())));
		schema
			.validate(&mut reply(value!({ "text": "d" })))
			.await
			.xpect_empty();
		schema
			.validate(&mut reply(value!({ "text": 7, "bogus": true })))
			.await
			.len()
			.xpect_eq(2);
	}
}
