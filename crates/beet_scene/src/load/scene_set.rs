//! [`SceneSet`]: every scene record in reach of one package, and the package
//! meta read off them, which a compile and an edit both derive.
use crate::prelude::*;
use alloc::collections::BTreeMap;
use alloc::collections::BTreeSet;
use beet_core::prelude::*;
use beet_net::prelude::*;
use bevy::ecs::reflect::AppTypeRegistry;

/// Every scene in reach of one package, by its document's path: this
/// package's own, and each dependency's its documents name, with the files
/// beside them. What needs more than one scene's meta is read off it: the
/// load sets, the instance cycles, the by-location index of every
/// document's [`DocumentSchema`] and the checks of a schema naming itself.
pub(crate) struct SceneSet {
	/// The record of every scene, as its document's path names it, a
	/// dependency's by the name this package gives it.
	pub records: BTreeMap<FwdPath, EntityBodyRecord>,
	/// This package's files.
	pub files: FileIndex,
	/// The load set of each file of a dependency this package's documents
	/// name, by that name: the dependency's own for a document, already
	/// closed over everything it reaches, and the blob alone for a plain
	/// file.
	pub dependency_sets: BTreeMap<FwdPath, LoadSet>,
	/// Each dependency's document in reach, by that name, with its package
	/// record, which holds what that package's compile derived of it.
	pub dependencies: BTreeMap<FwdPath, DependencyDocument>,
	/// Every shape a schema of the package names by its def id.
	pub schema_defs: SchemaDefs,
}

/// What one document brings to every load set holding it.
struct LoadMember {
	/// Its scene's body.
	scene: Cid,
	/// Its [`RequireCfg`].
	requires: Option<SmolStr>,
	/// Its [`RuntimeNeed`].
	need: RuntimeNeed,
	/// Every path it imports but lazily, in order.
	imports: Vec<FwdPath>,
}

impl LoadMember {
	/// The part of the document whose scene record is `record`.
	fn of(record: &EntityBodyRecord) -> Result<Self> {
		Self {
			scene: record.get::<BlobRef>()?.cid,
			requires: record
				.try_get::<RequireCfg>()?
				.map(|require| require.cfg),
			need: record.try_get::<RuntimeNeed>()?.unwrap_or_default(),
			imports: record
				.try_get::<Imports>()?
				.unwrap_or_default()
				.0
				.into_iter()
				.filter(|(_, edge)| edge.kind != ImportKind::Lazy)
				.map(|(path, _)| path)
				.collect(),
		}
		.xok()
	}
}

impl SceneSet {
	/// Every document and file the scene of `record` names: what it imports,
	/// and what a route or layout of it serves ([`SceneHosts`]), which a page
	/// is made of though no document renders it.
	///
	/// ## Errors
	/// Errors when either does not read.
	pub fn named_documents(
		record: &EntityBodyRecord,
	) -> Result<BTreeSet<FwdPath>> {
		let imports = record.try_get::<Imports>()?.unwrap_or_default();
		let served = record.try_get::<SceneHosts>()?.unwrap_or_default().served;
		imports
			.0
			.into_keys()
			.map(Ok)
			.chain(
				served
					.documents
					.into_iter()
					.map(|document| document.fwd_path()),
			)
			.collect()
	}

	/// Check one instance against its target's [`DocumentSchema`], the refusal in the
	/// author's words: a target declaring no field takes nothing, and any
	/// other completes the props, a part a binding fills present. A target
	/// out of reach is not checked.
	///
	/// ## Errors
	/// Errors when a record's props do not read.
	pub fn check_instance(
		&self,
		resolver: SchemaResolver<'_>,
		instance: &BodyInstance,
	) -> Result<Result<(), String>> {
		let target = &instance.document;
		let Some(record) = self.records.get(target) else {
			return Ok(Ok(()));
		};
		match record.try_get::<DocumentSchema>()? {
			None => match &instance.props {
				Some(props) if !props.is_null() => Err(format!(
					"{target} declares no field, so it takes no props"
				)),
				_ => Ok(()),
			},
			Some(props) => async_ext::try_block_on(props.check_instance(
				resolver,
				target,
				instance.props.clone(),
				&instance.bound,
			))?
			.map(|_| ()),
		}
		.xok()
	}

	/// The documents whose bodies [`patch_diagnostics`](Self::patch_diagnostics)
	/// reads for the `patched` documents: each patched document and each
	/// document making an instance of one.
	pub fn patched_readers(&self, patched: &[FwdPath]) -> Vec<FwdPath> {
		self.records
			.keys()
			.filter(|path| {
				patched.iter().any(|edited| {
					*path == edited
						|| self.imports(path).is_ok_and(|imports| {
							imports
								.0
								.get(edited)
								.is_some_and(|edge| edge.instance)
						})
				})
			})
			.cloned()
			.collect()
	}

	/// What a branch's patches leave failing: every instance of a patched
	/// document and every instance one makes, checked against the schemas as
	/// the patches leave them, each failure naming the instance, the field
	/// and the patched document, and an instance cycle the patches make.
	/// `read` holds the body of each of [`patched_readers`](Self::patched_readers)
	/// as the package shows it, patched where it is.
	///
	/// ## Errors
	/// Errors when a record's props or an instance's reference do not read.
	pub fn patch_diagnostics(
		&self,
		parsers: &DocParsers,
		patched: &[FwdPath],
		read: &BTreeMap<FwdPath, SceneBody>,
	) -> Result<Vec<CompileWarning>> {
		let schemas = self.schemas()?;
		let registry = parsers.types().read();
		let resolver = SchemaResolver::new(&schemas, &registry);
		let mut warnings = Vec::new();
		for edited in patched {
			for (user, body) in read {
				for instance in SceneMetaHoist::instances(
					&registry,
					parsers.def_ids(),
					body,
					user,
				)? {
					if user != edited && instance.document != *edited {
						continue;
					}
					if let Err(message) =
						self.check_instance(resolver, &instance)?
					{
						warnings.push(CompileWarning::FailingInstance {
							document: edited.clone(),
							message: format!(
								"{user} at `{}`: {message}, under the patches \
								 to `{edited}`",
								instance.key
							)
							.into(),
						});
					}
				}
			}
		}
		if let Err(err) = self.check_cycles() {
			for edited in patched {
				warnings.push(CompileWarning::FailingInstance {
					document: edited.clone(),
					message: err.to_string().into(),
				});
			}
		}
		warnings.xok()
	}

	/// The scene meta `T` of the document at `path`.
	pub fn meta<T: LexiconDef + DeserializeOwned>(
		&self,
		path: &FwdPath,
	) -> Result<Option<T>> {
		match self.records.get(path) {
			Some(record) => record.try_get::<T>(),
			None => None.xok(),
		}
	}

	/// The paths `path` imports, an empty set for a plain file.
	pub fn imports(&self, path: &FwdPath) -> Result<Imports> {
		self.meta::<Imports>(path).map(Option::unwrap_or_default)
	}

	/// The by-location index of every scene in reach: each document's
	/// [`DocumentSchema`] by its path, one declaring no field recorded as such, so a
	/// reference resolving to neither is missing, and each shape named by its
	/// def id.
	pub fn schemas(&self) -> Result<SchemaRegistry> {
		let mut schemas = SchemaRegistry::default();
		self.schema_defs.register(&mut schemas);
		for (path, record) in &self.records {
			match record.try_get::<DocumentSchema>()? {
				Some(props) => {
					schemas.insert_located(path.clone(), props.schema)
				}
				None => schemas.insert_no_field(path.clone()),
			}
		}
		schemas.xok()
	}

	/// The fields the document at `path` declares, each document they name
	/// read into them ([`inlined`](Self::inlined)). `None` where it declares
	/// no field.
	///
	/// ## Errors
	/// Errors as [`inlined`](Self::inlined) does.
	#[cfg(feature = "compile")]
	pub fn shape_of(
		&self,
		path: &FwdPath,
		offered: &BTreeMap<FwdPath, DefId>,
	) -> Result<Option<ValueSchema>> {
		self.named_schema(path, offered)?
			.map(|schema| self.inlined(schema, path, offered))
			.transpose()
	}

	/// `schema`, written in the document at `path`, with each document it
	/// names read into it, an object named by the def id `offered` gives its
	/// document, else by the document's name.
	///
	/// ## Errors
	/// Errors when a document named declares no field or names itself.
	#[cfg(feature = "compile")]
	pub fn inlined(
		&self,
		schema: ValueSchema,
		path: &FwdPath,
		offered: &BTreeMap<FwdPath, DefId>,
	) -> Result<ValueSchema> {
		schema.resolve_documents(path)?.inline_documents(&|path| {
			self.named_schema(path, offered).ok().flatten()
		})
	}

	/// The fields the document at `path` declares, named by its def id where
	/// it is offered under one.
	#[cfg(feature = "compile")]
	fn named_schema(
		&self,
		path: &FwdPath,
		offered: &BTreeMap<FwdPath, DefId>,
	) -> Result<Option<ValueSchema>> {
		self.meta::<DocumentSchema>(path)?
			.map(|fields| match offered.get(path) {
				Some(def) => fields.schema.with_name(def.as_str()),
				None => fields.schema,
			})
			.xok()
	}

	/// The chain of root schemas from `path` back to itself, for the refusal.
	#[cfg(feature = "compile")]
	pub fn root_cycle(
		&self,
		path: &FwdPath,
		schemas: &SchemaRegistry,
	) -> String {
		let mut chain = vec![path.clone()];
		let mut next = path.clone();
		while let SchemaLookup::Found(schema) =
			schemas.lookup_located(None, &next)
			&& let ValueSchema::Ref(SchemaRef::Document(target)) =
				schema.through_optional()
		{
			let Ok(target) = target.fwd_path() else { break };
			let done = chain.contains(&target);
			chain.push(target.clone());
			if done {
				break;
			}
			next = target;
		}
		format!(
			"the schema of `{path}` names itself: {}",
			chain
				.iter()
				.map(|path| format!("`{path}`"))
				.collect::<Vec<_>>()
				.join(", ")
		)
	}

	/// The fields through which `schema`, the root of the document at `path`,
	/// reaches itself again or a shape it names does, `None` where every way
	/// back passes a list, a map, a nullable field or an enum, which a finite
	/// value ends. Every field holds a value, so a way back through fields
	/// alone never ends. Another document's own is left to that document's
	/// check.
	#[cfg(feature = "compile")]
	pub fn field_cycle(
		resolver: SchemaResolver<'_>,
		schema: &ValueSchema,
		path: &FwdPath,
	) -> Option<Vec<SmolStr>> {
		let mut walk = FieldCycle {
			resolver,
			path,
			fields: Vec::new(),
			within: Vec::new(),
			visited: Vec::new(),
		};
		walk.reaches_itself(schema).then_some(walk.fields)
	}

	/// Whether the document at `path`, declaring `props`, declares the field
	/// its body reads at `read`, the refusal naming it where it does not.
	#[cfg(feature = "compile")]
	pub fn undeclared(
		resolver: SchemaResolver<'_>,
		props: Option<&DocumentSchema>,
		read: &FieldPath,
		path: &FwdPath,
	) -> Option<String> {
		if read.is_empty() {
			return None;
		}
		let refuse = |declared: Vec<SmolStr>| {
			let closest = str_ext::closest(
				&read.to_string(),
				declared.iter().map(SmolStr::as_str),
			)
			.map(|closest| format!(", ie `{closest}`"))
			.unwrap_or_default();
			Some(format!(
				"$prop:{read} reads a field {path} does not declare{closest}"
			))
		};
		let Some(props) = props else {
			return refuse(Vec::new());
		};
		let mut schema = props.schema.clone();
		let mut walked = Vec::<SmolStr>::new();
		for segment in read.iter() {
			schema = match schema.resolve(resolver) {
				Ok(ValueSchema::Optional(inner)) => {
					inner.resolve(resolver).unwrap_or(ValueSchema::Any)
				}
				Ok(schema) => schema,
				Err(_) => return None,
			};
			schema = match (&schema, segment) {
				(ValueSchema::Struct(schema), FieldSegment::ObjectKey(key)) => {
					match schema.fields.iter().find(|field| &field.key == key) {
						Some(field) => field.schema.clone(),
						None => {
							let prefix = walked.join(".");
							return refuse(
								schema
									.fields
									.iter()
									.map(|field| match prefix.is_empty() {
										true => field.key.clone(),
										false => {
											format!("{prefix}.{}", field.key)
												.into()
										}
									})
									.collect(),
							);
						}
					}
				}
				(ValueSchema::List(list), FieldSegment::ArrayIndex(_)) => {
					(*list.item).clone()
				}
				(ValueSchema::Map(MapSchema::Uniform { value }), _) => {
					(**value).clone()
				}
				(ValueSchema::Any | ValueSchema::Map(_), _) => return None,
				_ => return refuse(Vec::new()),
			};
			if let FieldSegment::ObjectKey(key) = segment {
				walked.push(key.clone());
			}
		}
		None
	}

	/// Refuse a cycle through [`Instance`] edges, lazy or not: activation is
	/// eager once a set has loaded, so a cycle would never finish building.
	pub fn check_cycles(&self) -> Result {
		let mut done = BTreeSet::new();
		for path in self.records.keys() {
			self.visit(path, &mut Vec::new(), &mut done)?;
		}
		Ok(())
	}

	fn visit(
		&self,
		path: &FwdPath,
		stack: &mut Vec<FwdPath>,
		done: &mut BTreeSet<FwdPath>,
	) -> Result {
		if done.contains(path) {
			return Ok(());
		}
		if let Some(start) = stack.iter().position(|item| item == path) {
			let cycle = stack[start..]
				.iter()
				.chain([path])
				.map(|path| format!("`{path}`"))
				.collect::<Vec<_>>()
				.join(" instantiates ");
			bevybail!("an instance cycle: {cycle}");
		}
		stack.push(path.clone());
		for (target, edge) in self.imports(path)?.0 {
			if edge.instance {
				self.visit(&target, stack, done)?;
			}
		}
		stack.pop();
		done.insert(path.clone());
		Ok(())
	}

	/// One [`LoadSet`] per document of this package: the document and its
	/// closure through eager and preload edges, stopping at a lazy one, with
	/// the union of every member's [`RequireCfg`] and the eagerest of their
	/// [`RuntimeNeed`]s; an edge into a dependency takes the dependency's set
	/// for what it names whole.
	pub fn load_sets(
		&self,
		documents: &[FwdPath],
	) -> Result<BTreeMap<FwdPath, LoadSet>> {
		// each document's own part, read once however many sets hold it
		let mut members = HashMap::<FwdPath, LoadMember>::default();
		let mut sets = BTreeMap::new();
		for root in documents {
			let mut set = LoadSet::default();
			let mut requires = BTreeSet::new();
			let mut seen = HashSet::new();
			let mut scenes = HashSet::new();
			let mut blobs = HashSet::new();
			let mut queue = vec![root.clone()];
			while let Some(path) = queue.pop() {
				if !seen.insert(path.clone()) {
					continue;
				}
				if let Some(dependency) = self.dependency_sets.get(&path) {
					set.scenes.extend(
						dependency
							.scenes
							.iter()
							.filter(|cid| scenes.insert((*cid).clone()))
							.cloned(),
					);
					set.blobs.extend(
						dependency
							.blobs
							.iter()
							.filter(|cid| blobs.insert((*cid).clone()))
							.cloned(),
					);
					requires.extend(dependency.requires.clone());
					set.need = set.need.union(dependency.need);
					continue;
				}
				let Some(record) = self.records.get(&path) else {
					set.blobs.extend(
						self.files
							.blob(&path)
							.map(|blob| blob.cid.clone())
							.filter(|cid| blobs.insert(cid.clone())),
					);
					continue;
				};
				if !members.contains_key(&path) {
					members.insert(path.clone(), LoadMember::of(record)?);
				}
				let member = &members[&path];
				if scenes.insert(member.scene.clone()) {
					set.scenes.push(member.scene.clone());
				}
				requires.extend(member.requires.clone());
				set.need = set.need.union(member.need);
				// visited in reverse so the stack pops in path order
				queue.extend(member.imports.iter().rev().cloned());
			}
			set.requires =
				RequireCfg::union(requires.iter().map(SmolStr::as_str))?
					.map(|require| require.cfg);
			sets.insert(root.clone(), set);
		}
		sets.xok()
	}

	/// Every [`PackageMeta`] derived over the scenes, `documents` this
	/// package's, with a warning of each patched document it leaves out, whose
	/// source's record `compiled` holds.
	///
	/// Patches refused together are laid over the sources a document at a
	/// time, until no more are taken, one refused keeping what its source
	/// compiles to, so an edit costs
	/// the package neither its compile nor what another edit moves.
	///
	/// ## Errors
	/// Errors where the sources alone are refused.
	pub fn package_meta(
		&mut self,
		types: &AppTypeRegistry,
		documents: &[FwdPath],
		compiled: BTreeMap<FwdPath, EntityBodyRecord>,
	) -> Result<(EntityBodyRecord, Vec<CompileWarning>)> {
		let refused = match self.derive_package_meta(types, documents) {
			Ok(meta) => return (meta, Vec::new()).xok(),
			Err(err) => err,
		};
		if compiled.is_empty() {
			return Err(refused);
		}
		let patched = self.records.clone();
		let edited = compiled.keys().cloned().collect::<Vec<_>>();
		self.records.extend(compiled);
		let mut meta = self.derive_package_meta(types, documents)?;
		let mut waiting = edited;
		let warnings = loop {
			let mut refused = Vec::new();
			let tried = waiting.len();
			for document in core::mem::take(&mut waiting) {
				let Some(record) = patched.get(&document) else {
					continue;
				};
				let source =
					self.records.insert(document.clone(), record.clone());
				match self.derive_package_meta(types, documents) {
					Ok(next) => meta = next,
					Err(err) => {
						refused.push(CompileWarning::UnhoistedPatches {
							document: document.clone(),
							reason: err.to_string().into(),
						});
						self.records.extend(
							source.map(|source| (document.clone(), source)),
						);
						waiting.push(document);
					}
				}
			}
			// one laid since may be what another was refused for
			if waiting.is_empty() || waiting.len() == tried {
				break refused;
			}
		};
		self.records = patched;
		(meta, warnings).xok()
	}

	/// Every [`PackageMeta`] derived over the scenes as they stand, as the
	/// components of a package record.
	fn derive_package_meta(
		&self,
		types: &AppTypeRegistry,
		documents: &[FwdPath],
	) -> Result<EntityBodyRecord> {
		let registry = types.read();
		let mut world = World::new();
		world.insert_resource(types.clone());
		let meta = world.spawn_empty().id();
		self.apply_package_meta(&mut world, &registry, documents, meta)?;
		SceneMetaHoist::record_of(
			&world,
			&registry,
			meta,
			PackageRecord::COLLECTION,
		)
	}

	/// Run every registered [`PackageMeta`] once onto the package's meta
	/// entity in `world`, in type path order, `documents` this package's.
	fn apply_package_meta(
		&self,
		world: &mut World,
		registry: &bevy_reflect::TypeRegistry,
		documents: &[FwdPath],
		meta: Entity,
	) -> Result {
		let mut applies = registry
			.iter_with_data::<ReflectPackageMeta>()
			.map(|(registration, apply)| {
				(registration.type_info().type_path(), apply.clone())
			})
			.collect::<Vec<_>>();
		applies.sort_by_key(|(path, _)| *path);
		for (path, apply) in applies {
			apply
				.apply(&mut PackageMetaContext {
					world,
					files: &self.files,
					documents,
					scenes: &self.records,
					dependencies: &self.dependencies,
					schema_defs: &self.schema_defs,
					meta,
				})
				.map_err(|err| {
					bevyhow!(
						"{}: {err}",
						path.rsplit("::").next().unwrap_or(path)
					)
				})?;
		}
		Ok(())
	}
}

/// The walk of [`SceneSet::field_cycle`].
#[cfg(feature = "compile")]
struct FieldCycle<'a> {
	resolver: SchemaResolver<'a>,
	/// The document whose root is walked.
	path: &'a FwdPath,
	/// The fields to where the walk stands.
	fields: Vec<SmolStr>,
	/// Each reference the walk is within, and how many fields down.
	within: Vec<(SchemaRef, usize)>,
	/// Each reference walked, so none is twice.
	visited: Vec<SchemaRef>,
}

#[cfg(feature = "compile")]
impl FieldCycle<'_> {
	/// Whether `schema` reaches what it is within, `fields` then the way
	/// back.
	fn reaches_itself(&mut self, schema: &ValueSchema) -> bool {
		match schema {
			ValueSchema::Struct(schema) => {
				for field in &schema.fields {
					self.fields.push(field.key.clone());
					if self.reaches_itself(&field.schema) {
						return true;
					}
					self.fields.pop();
				}
				false
			}
			ValueSchema::Ref(reference) => {
				if let SchemaRef::Document(target) = reference
					&& target
						.fwd_path()
						.is_ok_and(|target| target == *self.path)
				{
					return !self.fields.is_empty();
				}
				if let SchemaRef::Def(_) = reference
					&& let Some((_, depth)) =
						self.within.iter().find(|(held, _)| held == reference)
				{
					self.fields.drain(..*depth);
					return true;
				}
				if self.visited.contains(reference) {
					return false;
				}
				let Some(target) = self.resolver.follow(reference) else {
					return false;
				};
				self.visited.push(reference.clone());
				self.within.push((reference.clone(), self.fields.len()));
				let reaches = self.reaches_itself(target);
				self.within.pop();
				reaches
			}
			_ => false,
		}
	}
}
