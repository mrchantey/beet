//! [`SchemaResolver`]: the registries a schema resolves its indirections against.
use crate::prelude::*;
use alloc::borrow::Cow;
use bevy_reflect::TypeRegistry;

/// The registries a [`ValueSchema`] or [`SchemaRef`] resolves against,
/// threaded through every resolution and validation seam.
///
/// [`SchemaRegistry`] is the one by-name namespace, authored and reflect-derived
/// schemas alike, plus the by-location index a schema document registers into.
/// Bevy's [`TypeRegistry`] is the reflect fallback a [`SchemaRef::Def`]
/// resolves through, and the only place the schema layer meets reflection: the
/// by-name registry answers first, so a hand-authored schema registered under a
/// def id wins over what reflection would derive for it. A def id resolves
/// to its type through [`DefIds`], a world's own where
/// [`with_def_ids`](Self::with_def_ids) gives one.
///
/// Both borrows are optional, so [`SchemaResolver::default`] resolves no name
/// and every name defers to [`ValueSchema::Any`], exactly as a schema still
/// arriving does. A document reference is told apart ([`SchemaLookup`]): only
/// one still loading defers, and one missing or cyclic is an error.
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
}

/// What a [`SchemaRef`] names, as [`SchemaResolver::lookup`] finds it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SchemaLookup<'a> {
	/// The schema it names.
	Found(&'a ValueSchema),
	/// Not yet arrived: a document its package names whose record has not
	/// landed, or a name not yet registered. The one outcome that defers.
	Loading,
	/// No such document, or one declaring no field.
	Missing,
	/// A chain of references reaching itself with no composite between,
	/// `A`'s root naming `B`'s naming `A`.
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
			.field("schemas", &self.schemas.map(SchemaRegistry::len))
			.field("types", &self.types.is_some())
			.finish()
	}
}

/// Bound on a chain of [`SchemaRef::Name`] hops, so a cyclic graph
/// (`A -> B -> A`) terminates at a deferred wildcard rather than looping.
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

	/// Add the by-name schema registry.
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

	/// The by-name registry, when this resolver has one.
	pub fn registry(&self) -> Option<&'a SchemaRegistry> { self.schemas }

	/// Bevy's type registry, when this resolver has one.
	pub fn types(&self) -> Option<&'a TypeRegistry> { self.types }

	/// The def id index of [`types`](Self::types), when this resolver has one.
	pub fn def_ids(&self) -> Option<&'a DefIds> { self.def_ids }

	/// The schema registered under `name`, following a chain of references to
	/// the first schema that is not itself a reference.
	///
	/// `None` when the name is unregistered (still arriving, or never coming) or
	/// when the chain cycles. Self-recursion is *not* a cycle: a schema reaches
	/// its own reference only by descending into data, which is finite.
	pub fn schema(&self, name: &str) -> Option<&'a ValueSchema> {
		let registry = self.schemas?;
		let mut name = name;
		for _ in 0..MAX_REFERENCE_HOPS {
			match registry.get(name)? {
				ValueSchema::Ref(SchemaRef::Name(next)) => name = next.as_str(),
				schema => return Some(schema),
			}
		}
		None
	}

	/// Follow one [`SchemaRef`] to the schema it names, `None` for anything
	/// but [found](SchemaLookup::Found) ([`lookup`](Self::lookup)).
	pub fn follow(&self, schema_ref: &SchemaRef) -> Option<&'a ValueSchema> {
		self.lookup(schema_ref).found()
	}

	/// Follow one [`SchemaRef`] to what it names, where the walk meets it.
	///
	/// A name not registered is still arriving, and one whose chain cycles is
	/// cyclic. A document is found, loading (its package names it, its record
	/// not landed), missing, or cyclic when its root names another document's
	/// whose root names it again. An [`AtField`](SchemaRef::AtField) only the
	/// struct holding it can resolve, so it is bound before the walk descends
	/// and loads here.
	///
	/// A [`Def`](SchemaRef::Def) resolves through the by-name
	/// registry here rather than through reflection, because reflection builds
	/// an owned schema and this hop borrows. The reflect fallback lives at the
	/// declaration seam ([`ValueSchema::resolve`]), which returns one.
	pub fn lookup(&self, schema_ref: &SchemaRef) -> SchemaLookup<'a> {
		match schema_ref {
			SchemaRef::Name(name) => match self.schema(name) {
				Some(schema) => SchemaLookup::Found(schema),
				None if self.name_cycles(name) => SchemaLookup::Cyclic,
				None => SchemaLookup::Loading,
			},
			SchemaRef::Def(def) => match self.schema(def.as_str()) {
				Some(schema) => SchemaLookup::Found(schema),
				None => SchemaLookup::Loading,
			},
			SchemaRef::Document(path) => match path.fwd_path() {
				Ok(path) => self.lookup_document(&path, &mut Vec::new()),
				Err(_) => SchemaLookup::Missing,
			},
			SchemaRef::AtField(_) => SchemaLookup::Loading,
		}
	}

	/// The schema of the document at `path`, following a root that is itself
	/// a document reference, `visited` the chain so far.
	fn lookup_document(
		&self,
		path: &FwdPath,
		visited: &mut Vec<FwdPath>,
	) -> SchemaLookup<'a> {
		if visited.contains(path) {
			return SchemaLookup::Cyclic;
		}
		let found = match self.schemas {
			Some(schemas) => schemas.lookup_located(self.package, path),
			None => SchemaLookup::Missing,
		};
		match found {
			SchemaLookup::Found(ValueSchema::Ref(SchemaRef::Document(
				next,
			))) => {
				visited.push(path.clone());
				match next.fwd_path() {
					Ok(next) => self.lookup_document(&next, visited),
					Err(_) => SchemaLookup::Missing,
				}
			}
			SchemaLookup::Missing if self.defer_documents => {
				SchemaLookup::Loading
			}
			found => found,
		}
	}

	/// Whether the chain of names from `name` cycles rather than ending
	/// unregistered.
	fn name_cycles(&self, name: &str) -> bool {
		let Some(registry) = self.schemas else {
			return false;
		};
		let mut name = name;
		for _ in 0..MAX_REFERENCE_HOPS {
			match registry.get(name) {
				Some(ValueSchema::Ref(SchemaRef::Name(next))) => {
					name = next.as_str()
				}
				_ => return false,
			}
		}
		true
	}

	/// The schema of the document at `path` of the resolver's package, once
	/// it has arrived.
	///
	/// Resolution by *location*: a second way in to the one stored schema, not
	/// a second copy of it.
	pub fn located(&self, path: &FwdPath) -> Option<&'a ValueSchema> {
		self.lookup_document(path, &mut Vec::new()).found()
	}

	/// The schema of the registered Rust type `def` names: the by-name
	/// registry's, borrowed, else the one reflection derives, owned.
	pub fn type_schema(&self, def: &DefId) -> Result<Cow<'a, ValueSchema>> {
		if let Some(schema) = self.schema(def.as_str()) {
			return Cow::Borrowed(schema).xok();
		}
		match (self.types, self.def_ids) {
			(Some(types), Some(def_ids)) => def_ids.find(types, def)?,
			(Some(types), None) => DefIds::default().find(types, def)?,
			(None, _) => None,
		}
		.ok_or_else(|| bevyhow!("type `{def}` is not registered"))?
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
	/// walk, and validation follows a reference lazily where it meets it. A name
	/// or a document still loading defers to [`ValueSchema::Any`], and so does
	/// [`AtField`](SchemaRef::AtField), which only the struct holding it can
	/// answer. A document missing or cyclic errors, never validating as `Any`,
	/// and so does an unregistered [`Def`](SchemaRef::Def), a build
	/// mistake rather than a late arrival.
	pub fn resolve(&self, resolver: SchemaResolver<'_>) -> Result<ValueSchema> {
		match self {
			Self::Ref(SchemaRef::Def(def)) => {
				resolver.type_schema(def).map(Cow::into_owned)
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
		registry.insert("A", ValueSchema::reference("B"));
		registry.insert("B", ValueSchema::of::<i64>());
		SchemaResolver::default()
			.with_schemas(&registry)
			.schema("A")
			.unwrap()
			.xpect_eq(ValueSchema::of::<i64>());
	}

	#[crate::test]
	fn a_cyclic_chain_defers() {
		let mut registry = SchemaRegistry::default();
		registry.insert("A", ValueSchema::reference("B"));
		registry.insert("B", ValueSchema::reference("A"));
		SchemaResolver::default()
			.with_schemas(&registry)
			.schema("A")
			.is_none()
			.xpect_true();
	}

	/// The by-name registry answers before reflection, which is how the
	/// hand-authored meta-schema stands in for the opaque `ValueSchema` type.
	#[crate::test]
	fn an_authored_schema_wins_over_reflection() {
		let mut types = bevy_reflect::TypeRegistry::default();
		types.register::<ResolverCount>();
		let mut registry = SchemaRegistry::default();
		registry.insert(
			DefId::of::<ResolverCount>().as_str(),
			ValueSchema::of::<i64>(),
		);
		SchemaResolver::new(&registry, &types)
			.type_schema(&DefId::of::<ResolverCount>())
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
			.type_schema(&def_id!("org.beet.nope#nope"))
			.unwrap_err()
			.to_string()
			.xpect_contains("org.beet.nope#nope");
	}
}
