//! One document compiled into a scene: its references resolved, its skeleton
//! spawned in a compile world, and its scene meta hoisted onto the record.
use super::*;
use crate::prelude::*;
use alloc::collections::BTreeMap;
use alloc::collections::BTreeSet;
use beet_core::prelude::*;
use bevy_reflect::TypeRegistry;
use bytes::Bytes;
use core::any::TypeId;

/// One document compiled: the scene body with every reference package
/// absolute and complete, its postcard bytes, the record they key, and what
/// package meta checks of it.
pub(super) struct CompiledDocument {
	/// The document's path in its package.
	pub path: FwdPath,
	/// Where its entities were written, for an error's position, `None` for
	/// one read from the scene it compiled to, which keeps no source.
	pub positions: Option<DocumentPositions>,
	/// The scene body's blob, postcard bytes of the resolved body: the one
	/// form of the document kept, a later read of its scene decoding it.
	pub blob: Bytes,
	/// The record over that blob, scene meta and all, written as it stands:
	/// a compiled scene carries no [`Provenance`].
	pub record: EntityBodyRecord,
	/// Every [`Instance`] the document makes, for the props check.
	pub instances: Vec<BodyInstance>,
	/// Every `$prop` read outside a `<template>`, whose rows read their item,
	/// by the key of the entity reading it, for the check that the document
	/// declares what its body reads.
	pub reads: Vec<(EntityKey, FieldPath)>,
	/// Every field naming another document's schema, by its entity's key and
	/// name, for the check that the reference resolves.
	pub field_documents: Vec<(EntityKey, SmolStr, FwdPath)>,
	/// The def id of every component and resource the body holds that the
	/// compiling binary registers, for the package's [`TypeSchemas`].
	pub types: BTreeSet<DefId>,
	/// The name of every attribute the body's elements hold, for the features
	/// one needs of a runtime ([`ReflectAttributeFeatures`]).
	pub attributes: BTreeSet<SmolStr>,
	/// Every file of an output folder the body names that is not made
	/// yet, for the package's [`MissingDerivedFiles`].
	pub missing: BTreeSet<FwdPath>,
	/// Every reference the body holds and the file it resolved to: all its
	/// lowering read of the names a reference may take, so it lowers alike
	/// against any namespace answering each the same ([`stands_in`]).
	///
	/// [`stands_in`]: Self::stands_in
	pub references: Vec<(DocPath, FwdPath)>,
	/// Those of its references naming a document a folder's own store may
	/// hold, which it imports nothing by ([`Namespace::is_kept`]).
	pub kept: BTreeSet<FwdPath>,
	/// The heads of the Automerge document it compiled from, none for any
	/// other format.
	pub heads: Vec<ChangeHash>,
	/// Whether a beet script the body holds asks for more than setting a field,
	/// so a runtime it loads into needs the `records` feature
	/// ([`DocumentScripts::needs_records`]).
	pub scripts_need_records: bool,
}

impl CompiledDocument {
	/// The reference to the body's blob, which keys the record.
	pub fn blob_ref(&self) -> BlobRef {
		self.record
			.get::<BlobRef>()
			.expect("a compiled document's record holds its blob")
	}

	/// Whether this document, lowered against another namespace, lowers the
	/// same against `namespace`: each of its references resolves to the file
	/// it did, made or not made as it was. A file added or removed elsewhere
	/// leaves it standing.
	pub fn stands_in(&self, namespace: &Namespace) -> bool {
		self.references.iter().all(|(reference, resolved)| {
			namespace
				.complete(&self.path, reference)
				.is_ok_and(|now| &now == resolved)
				&& namespace.exists(resolved) != self.missing.contains(resolved)
				&& namespace.is_kept(resolved) == self.kept.contains(resolved)
		})
	}

	/// The scene body its blob holds.
	///
	/// ## Errors
	/// Errors when the blob is no scene body.
	pub fn body(&self) -> Result<SceneBody> {
		MediaType::Postcard.deserialize::<SceneBody>(&self.blob)
	}

	/// The document's metadata, every frontmatter component of its record
	/// `parsers` read, keyed by def id, which its [`SceneRef`] carries so a
	/// lister of the package's documents fetches no scene.
	pub fn metadata(&self, parsers: &DocParsers) -> Map {
		SceneMetaHoist::frontmatter(
			&parsers.types().read(),
			parsers.def_ids(),
			&self.record,
		)
	}

	/// Where the entity at `key` was written, its document's path where it
	/// has none.
	pub fn position(&self, key: &EntityKey) -> String {
		self.positions
			.as_ref()
			.and_then(|positions| positions.position(key))
			.map(|position| position.to_string())
			.unwrap_or_else(|| format!("{} at `{key}`", self.path))
	}
}

/// Every name a document's references may take: this package's files and
/// its derivations' output folders, each dependency's exported names under the
/// prefix documents name it by, and the names a prelude gives unprefixed.
#[derive(Default)]
pub(super) struct Namespace {
	pub files: FileIndex,
	/// This package's derivations' output folders, with what each has made.
	pub derived: DerivedFiles,
	/// Each dependency's names, by its prefix.
	pub dependencies: BTreeMap<PackageName, DependencyNames>,
	/// Each name a prelude gives unprefixed, and the dependency giving it.
	pub preludes: BTreeMap<FwdPath, PackageName>,
	/// This package's folders with a store of their own, whose documents come
	/// and go as it runs.
	pub backed: BackedFolders,
}

/// What a dependency gives a reference through its prefix.
pub(super) struct DependencyNames {
	/// The names it exports.
	pub names: ExportedNames,
	/// Its files, which tell a private name from a missing one.
	pub files: FileIndex,
	/// Its drafts, which no other package names.
	pub drafts: DraftDocuments,
	/// Whether it is read from a release, which holds no draft.
	pub is_release: bool,
	/// Its exports as declared, which reach a file it has not derived yet.
	pub exports: Exports,
	/// Its derivations' output folders.
	pub derived: DerivedFolders,
}

impl DependencyNames {
	/// Whether `name`, exported by no file, is one its exports give a file of
	/// an output folder not derived yet: taken as written, with its
	/// extension, and a typo there refused only by the dependency's own
	/// compile, which read its manifests.
	fn unmade(&self, name: &FwdPath) -> bool {
		name.as_smol_path().extension().is_some()
			&& self.exports.0.iter().any(|(exported, path)| {
				Export::new(exported.clone(), path.clone())
					.path_of(name)
					.is_some_and(|file| {
						self.derived.holding(&file).next().is_some()
					})
			})
	}
}

impl Namespace {
	/// The namespace of `files`, the output folders `derived` reads and
	/// `dependencies` by their prefixes, with no prelude.
	pub fn new(
		files: FileIndex,
		derived: DerivedFiles,
		dependencies: BTreeMap<PackageName, DependencyNames>,
	) -> Self {
		Self {
			files,
			derived,
			dependencies,
			preludes: default(),
			backed: default(),
		}
	}

	/// Add the prelude `import` declares.
	///
	/// ## Errors
	/// Errors when it imports from no dependency or a name its dependency
	/// does not export, and when it gives a name this package's files, a
	/// dependency's prefix or another prelude already claims: names are
	/// exact, so two answers to one is an ambiguity.
	pub fn import(&mut self, import: &Import) -> Result {
		let Some(DependencyNames { names, .. }) =
			self.dependencies.get(&import.from)
		else {
			bevybail!(
				"the import of `{}` from `{}` names no dependency",
				import.name,
				import.from
			);
		};
		let given = names
			.names()
			.filter(|name| import.gives(name))
			.cloned()
			.collect::<Vec<_>>();
		if given.is_empty() {
			bevybail!(
				"the import of `{}` from `{}` names nothing it exports",
				import.name,
				import.from
			);
		}
		for name in given {
			let claimed = if self.files.0.contains_key(&name) {
				Some("a file of this package".to_string())
			} else if self.dependency_of(&name).is_some() {
				Some("a dependency's prefix".to_string())
			} else {
				self.preludes
					.get(&name)
					.filter(|from| *from != &import.from)
					.map(|from| format!("the prelude of `{from}`"))
			};
			if let Some(claimed) = claimed {
				bevybail!(
					"the import of `{}` from `{}` gives `{name}` unprefixed, \
					 which is already {claimed}: import a narrower name",
					import.name,
					import.from
				);
			}
			self.preludes.insert(name, import.from.clone());
		}
		Ok(())
	}

	/// The file `reference`, written in the document at `document`, names,
	/// package absolute with its extension: through a dependency's prefix a
	/// name it exports, else this package's file or a prelude's name, which
	/// is written through its dependency's prefix. A file of a folder a
	/// derivation writes into resolves whether or not it is made yet
	/// ([`exists`](Self::exists) tells which).
	///
	/// ## Errors
	/// Errors when it names no file, a file a dependency does not export, or
	/// two by leaving off an extension they differ by, when it names a draft
	/// of a dependency, and as [`DerivedFiles::resolve`] does. One into a
	/// folder with a store of its
	/// own never does: its document may be written yet or be gone since, so
	/// whoever reads it finds out.
	pub fn complete(
		&self,
		document: &FwdPath,
		reference: &DocPath,
	) -> Result<FwdPath> {
		let path = self.complete_any(document, reference)?;
		if let Some((key, name)) = self.dependency_of(&path) {
			let dependency = &self.dependencies[&key];
			if dependency
				.names
				.get(&name)
				.is_some_and(|file| dependency.drafts.contains(file))
			{
				bevybail!(
					"`{reference}` is a draft of `{key}`, which is still being \
					 written and which no release of `{key}` holds: name \
					 another of its documents, or remove `draft = true` from it"
				);
			}
		}
		path.xok()
	}

	/// [`complete`](Self::complete), a draft of a dependency as any other.
	fn complete_any(
		&self,
		document: &FwdPath,
		reference: &DocPath,
	) -> Result<FwdPath> {
		let path = reference.resolve(document)?;
		let (first, rest) = match path.as_str().split_once('/') {
			Some((first, rest)) => (first, rest),
			None => (path.as_str(), ""),
		};
		if let Some((key, dependency)) = PackageName::parse(first)
			.ok()
			.and_then(|key| self.dependencies.get_key_value(&key))
		{
			let within = FwdPath::new(rest)?;
			let prefix = FwdPath::new(key.as_str())?;
			return match dependency.names.completions(&within).as_slice() {
				[found] => prefix.join(found).xok(),
				[] if !dependency.files.completions(&within).is_empty() => {
					bevybail!(
						"`{reference}` is private to `{key}`, which does not \
						 export it"
					)
				}
				[] if dependency.unmade(&within) => prefix.join(&within).xok(),
				[] if dependency.is_release => bevybail!(
					"`{reference}` names nothing `{key}` exports, its drafts \
					 left out of its releases"
				),
				[] => bevybail!("`{reference}` names nothing `{key}` exports"),
				many => bevybail!(
					"`{reference}` is ambiguous, naming {}: write its extension",
					many.iter()
						.map(|name| format!("`{}`", prefix.join(name)))
						.collect::<Vec<_>>()
						.join(" and ")
				),
			};
		}
		let mut found = self.files.completions(&path);
		let preludes = self.preludes.range(path.clone()..);
		for name in
			FileIndex::completions_among(preludes.map(|(name, _)| name), &path)
		{
			let from = FwdPath::new(self.preludes[&name].as_str())?;
			found.push(from.join(&name));
		}
		match found.as_slice() {
			[] => match self.derived.resolve(reference, &path) {
				Some(resolved) => resolved,
				None if self.is_kept(&path) => path.xok(),
				None => {
					bevybail!("`{reference}` names no file of the package")
				}
			},
			[found] => found.clone().xok(),
			many => bevybail!(
				"`{reference}` is ambiguous, naming {}: write its extension",
				many.iter()
					.map(|path| format!("`{path}`"))
					.collect::<Vec<_>>()
					.join(" and ")
			),
		}
	}

	/// Whether `path` is one the store of its folder may hold and this
	/// package does not author.
	pub fn is_kept(&self, path: &FwdPath) -> bool {
		!self.files.0.contains_key(path)
			&& self
				.backed
				.0
				.keys()
				.any(|folder| path.strip_prefix(folder).is_some())
	}

	/// Whether the file `path`, as [`complete`](Self::complete) answers it,
	/// exists: false only for a file of an output folder not made yet.
	pub fn exists(&self, path: &FwdPath) -> bool {
		match self.dependency_of(path) {
			Some((key, name)) => self.dependencies[&key].names.contains(&name),
			None => self.files.0.contains_key(path) || self.is_kept(path),
		}
	}

	/// The dependency `path`, as [`complete`](Self::complete) answers it,
	/// names a file of: its prefix and the exported name after it.
	pub fn dependency_of(
		&self,
		path: &FwdPath,
	) -> Option<(PackageName, FwdPath)> {
		let (first, rest) = match path.as_str().split_once('/') {
			Some((first, rest)) => (first, rest),
			None => (path.as_str(), ""),
		};
		let key = PackageName::parse(first).ok()?;
		self.dependencies.contains_key(&key).then_some(())?;
		(key, FwdPath::new(rest).ok()?).xsome()
	}
}

impl CompiledDocument {
	/// Compile the document at `path` from `bytes`: lower it, resolve every
	/// reference against `namespace`, then hoist its scene meta in a compile
	/// world whose registry is `parsers`' types and to which no plugin was
	/// added.
	pub fn compile(
		parsers: &DocParsers,
		namespace: &Namespace,
		path: &FwdPath,
		bytes: &MediaBytes,
	) -> Result<Self> {
		let (mut body, positions) =
			parsers.read(bytes, Some(path))?.into_parts();
		let types = parsers.types().clone();
		let def_ids = parsers.def_ids();
		let registry = types.read();
		let located =
			|key: &EntityKey, err: BevyError| match positions.position(key) {
				Some(position) => bevyhow!("{position}: {err}"),
				None => bevyhow!("{path} at `{key}`: {err}"),
			};

		// resolve every reference, recording each edge
		let mut imports = Imports::default();
		let mut references = Vec::new();
		let keys = EntityKeys::new(body.entities.keys().cloned());
		let in_templates = SceneMetaHoist::in_templates(&body);
		for (key, entity) in body.entities.iter_mut() {
			Self::resolve_entity(
				&registry,
				def_ids,
				&keys,
				namespace,
				path,
				entity,
				in_templates.contains(key),
				&mut imports,
				&mut references,
			)
			.map_err(|refused| {
				match refused.field.and_then(|(component, field)| {
					positions.field_position(key, &component, &field)
				}) {
					Some(position) => bevyhow!("{position}: {}", refused.error),
					None => located(key, refused.error),
				}
			})?;
		}

		// the meta entity, hoisted from the skeleton, its imports the ones
		// resolved above, extensions completed
		let mut record = SceneMetaHoist::new(&types, def_ids)
			.meta(&body, path)
			.map_err(|err| Self::placed(&positions, path, err))?;
		if !imports.0.is_empty() {
			record.insert(&imports)?;
		}
		Self::refuse_row_records(&registry, def_ids, &body)
			.map_err(|(key, err)| located(&key, err))?;
		DocumentScripts::refuse(&registry, def_ids, &body)
			.map_err(|(key, err)| located(&key, err))?;
		// boxed, so what it grew past its length is given back
		let blob = MediaType::Postcard
			.serialize(&body)?
			.into_boxed_slice()
			.xmap(Bytes::from);
		record.insert(&BlobRef::of(&blob, MediaType::Postcard))?;
		let heads = Self::heads(bytes)?;
		let kept = references
			.iter()
			.map(|(_, resolved)| resolved)
			.filter(|resolved| namespace.is_kept(resolved))
			.cloned()
			.collect();
		Self {
			positions: Some(positions),
			references,
			kept,
			heads,
			..Self::of_body(parsers, namespace, path, &body, blob, record)?
		}
		.xok()
	}

	/// The document at `path` that compiled to `scene`, whose `record` and
	/// `blob` its space holds, as it was then: nothing is lowered or resolved
	/// again, so it stands however its source or the files around it moved.
	///
	/// ## Errors
	/// Errors where either does not read, and where it makes an instance of a
	/// document gone since, or takes one's schema, which nothing can render.
	pub fn of_scene(
		parsers: &DocParsers,
		namespace: &Namespace,
		path: &FwdPath,
		scene: &SceneRef,
		record: EntityBodyRecord,
		blob: Bytes,
	) -> Result<Self> {
		let body = MediaType::Postcard.deserialize::<SceneBody>(&blob)?;
		let document =
			Self::of_body(parsers, namespace, path, &body, blob, record)?;
		for named in document
			.instances
			.iter()
			.map(|instance| &instance.document)
			.chain(document.field_documents.iter().map(|(_, _, named)| named))
		{
			namespace.complete(path, &named.clone().into())?;
			if namespace.is_kept(named) {
				bevybail!("`{named}` is kept by its folder's own store now");
			}
		}
		Self {
			heads: scene.heads.clone(),
			..document
		}
		.xok()
	}

	/// The document at `path` of a `body` whose references are resolved, its
	/// `record` over its `blob`: what the package checks of it, read off
	/// both.
	fn of_body(
		parsers: &DocParsers,
		namespace: &Namespace,
		path: &FwdPath,
		body: &SceneBody,
		blob: Bytes,
		record: EntityBodyRecord,
	) -> Result<Self> {
		let registry = parsers.types().read();
		let def_ids = parsers.def_ids();
		// a file gone since is no output folder's to make
		let missing = record
			.try_get::<Imports>()?
			.unwrap_or_default()
			.0
			.into_keys()
			.filter(|named| {
				!namespace.exists(named)
					&& namespace.complete(path, &named.clone().into()).is_ok()
			})
			.collect();
		let field_documents = SceneMetaHoist::components::<DocumentField>(
			&registry, def_ids, body,
		)?
		.into_iter()
		.filter_map(|(key, field)| {
			let document = field.document?.fwd_path().ok()?;
			(key, field.name.unwrap_or_else(|| "root".into()), document).xsome()
		})
		.collect();
		let attributes =
			SceneMetaHoist::components::<Attribute>(&registry, def_ids, body)?
				.into_iter()
				.map(|(_, name)| SmolStr::new(name.as_str()))
				.collect();
		Self {
			path: path.clone(),
			positions: None,
			blob,
			record,
			instances: SceneMetaHoist::instances(
				&registry, def_ids, body, path,
			)?,
			reads: Self::reads(&registry, def_ids, body)?,
			field_documents,
			types: Self::types(&registry, def_ids, body)?,
			attributes,
			missing,
			references: default(),
			kept: default(),
			heads: default(),
			scripts_need_records: DocumentScripts::needs_records(
				&registry, def_ids, body,
			)?,
		}
		.xok()
	}

	/// The heads of `bytes` when they are an Automerge document.
	fn heads(bytes: &MediaBytes) -> Result<Vec<ChangeHash>> {
		cfg_if! {
			if #[cfg(feature = "automerge")] {
				match bytes.media_type() {
					MediaType::Automerge => automerge_ext::heads(bytes),
					_ => Vec::new().xok(),
				}
			} else {
				let _ = bytes;
				Vec::new().xok()
			}
		}
	}

	/// The scene meta of the document at `path` as written, nothing resolved:
	/// what an entry declares (its [`Package`] and dependencies), read before
	/// any reference can resolve, beside the document read, which places a
	/// declaration's refusal where it was written.
	pub fn declarations(
		parsers: &DocParsers,
		path: &FwdPath,
		bytes: &MediaBytes,
	) -> Result<(EntityBodyRecord, DocumentSource)> {
		let source = parsers.read(bytes, Some(path))?;
		let record = SceneMetaHoist::new(parsers.types(), parsers.def_ids())
			.meta(source.body(), path)
			.map_err(|err| Self::placed(source.positions(), path, err))?;
		(record, source).xok()
	}

	/// `err` placed where the first `T` of `source` that `matches` was
	/// written, the document's path where none is: a declaration's refusal.
	pub fn place_declaration<T: 'static + Clone>(
		parsers: &DocParsers,
		source: &DocumentSource,
		path: &FwdPath,
		matches: impl Fn(&T) -> bool,
		err: BevyError,
	) -> BevyError {
		let key = SceneMetaHoist::components::<T>(
			&parsers.types().read(),
			parsers.def_ids(),
			source.body(),
		)
		.ok()
		.and_then(|found| {
			found
				.into_iter()
				.find(|(_, component)| matches(component))
				.map(|(key, _)| key)
		});
		match key.and_then(|key| source.position(&key)) {
			Some(position) => bevyhow!("{position}: {err}"),
			None => bevyhow!("{path}: {err}"),
		}
	}

	/// `err` placed where the entity it names was written, when a
	/// [`SceneMetaError`] names one.
	pub fn placed(
		positions: &DocumentPositions,
		path: &FwdPath,
		err: BevyError,
	) -> BevyError {
		match err
			.downcast_ref::<SceneMetaError>()
			.map(|meta| meta.key.clone())
		{
			Some(key) => match positions.position(&key) {
				Some(position) => bevyhow!("{position}: {err}"),
				None => bevyhow!("{path} at `{key}`: {err}"),
			},
			None => err,
		}
	}

	/// Refuse an inline record inside a list's row template, one the row
	/// authors or one a `$record` binding no record reaches would make: rows
	/// clone one template and have no place, so it would be no row's own. A
	/// row of a list bound with `$record` is its item, and a `Record` declared
	/// above the list reaches it.
	fn refuse_row_records(
		registry: &TypeRegistry,
		def_ids: &DefIds,
		body: &SceneBody,
	) -> core::result::Result<(), (EntityKey, BevyError)> {
		let at_root = |err: BevyError| (EntityKey::ROOT, err);
		let in_templates = SceneMetaHoist::in_templates(body);
		let parents = SceneMetaHoist::parents(body);
		let records =
			SceneMetaHoist::components::<Record>(registry, def_ids, body)
				.map_err(at_root)?
				.into_iter()
				.collect::<HashMap<_, _>>();
		let fields =
			SceneMetaHoist::components::<FieldRef>(registry, def_ids, body)
				.map_err(at_root)?;
		// each list by its generator, the record its binding, an attribute
		// of the generator syncing its `items`, reads
		let binds_items = |key: &EntityKey| {
			body.entities[key]
				.get(DefId::of::<ReflectFieldRef>().as_str())
				.is_ok_and(|binding| {
					binding.get_path(&FieldPath::new(["component"]))
						== Some(&Value::str(
							DefId::of::<ReactiveChildren>().as_str(),
						)) && binding.get_path(&FieldPath::new(["field"]))
						== Some(&Value::str(ReactiveChildren::ITEMS))
				})
		};
		let lists = fields
			.iter()
			.filter(|(key, _)| binds_items(key))
			.filter_map(|(key, field)| {
				(parents.get(key)?.clone(), field.record.clone()).xsome()
			})
			.collect::<HashMap<_, _>>();
		let above = |key: &EntityKey| {
			core::iter::successors(parents.get(key), |key| parents.get(*key))
		};
		let authored = records
			.iter()
			.filter(|(key, record)| {
				record.is_inline()
					&& in_templates.contains(*key)
					&& above(key).any(|key| lists.contains_key(key))
			})
			.map(|(key, _)| key);
		let bound = fields
			.iter()
			.filter(|(key, field)| {
				field.record == RecordPath::Ancestor
					&& in_templates.contains(key)
			})
			// a list's binding reads as its generator does, never itself
			.filter_map(|(key, _)| match binds_items(key) {
				true => parents.get(key),
				false => Some(key),
			})
			.filter(|key| {
				above(key)
					.find(|key| {
						records.contains_key(*key) || lists.contains_key(*key)
					})
					.is_some_and(|key| {
						!records.contains_key(key)
							&& lists[key] != RecordPath::Ancestor
							&& !above(key).any(|key| records.contains_key(key))
					})
			});
		match authored.chain(bound).min() {
			Some(key) => Err((
				key.clone(),
				bevyhow!(
					"this is an inline record in a list's row, and rows clone \
					 one template so none has a place: keep the row's state in \
					 the list's record, ie `bx:for=\"items\"`, each row its \
					 item"
				),
			)),
			None => Ok(()),
		}
	}

	/// Every `$prop` read of `body` outside a `<template>`, by the key of the
	/// entity reading it.
	fn reads(
		registry: &TypeRegistry,
		def_ids: &DefIds,
		body: &SceneBody,
	) -> Result<Vec<(EntityKey, FieldPath)>> {
		let in_templates = SceneMetaHoist::in_templates(body);
		let fields =
			SceneMetaHoist::components::<FieldRef>(registry, def_ids, body)?
				.into_iter()
				.filter(|(_, field)| field.record == RecordPath::Props)
				.map(|(key, field)| (key, field.field_path));
		let sources = SceneMetaHoist::components::<SourceFieldRef>(
			registry, def_ids, body,
		)?
		.into_iter()
		.filter(|(_, source)| source.record == RecordPath::Props)
		.map(|(key, source)| (key, source.field_path));
		fields
			.chain(sources)
			.filter(|(key, _)| !in_templates.contains(key))
			.collect::<Vec<_>>()
			.xok()
	}

	/// The def id of every component and resource `body` holds that
	/// `registry` registers as a stored type, a name resolving to a type no
	/// scene holds naming none.
	fn types(
		registry: &TypeRegistry,
		def_ids: &DefIds,
		body: &SceneBody,
	) -> Result<BTreeSet<DefId>> {
		let mut types = BTreeSet::new();
		for (name, _) in body
			.resources
			.iter()
			.chain(body.entities.values().flat_map(|entity| entity.iter()))
		{
			if let Some(registration) = def_ids.resolve_key(registry, name)?
				&& let Some(def) =
					def_ids.try_of(registry, registration.type_id())?
			{
				types.insert(def);
			}
		}
		types.xok()
	}

	/// Resolve every reference one entity's components hold, rewriting each
	/// where it was written.
	#[allow(clippy::too_many_arguments)]
	fn resolve_entity(
		registry: &TypeRegistry,
		def_ids: &DefIds,
		keys: &EntityKeys,
		namespace: &Namespace,
		path: &FwdPath,
		entity: &mut EntityBody,
		in_template: bool,
		imports: &mut Imports,
		references: &mut Vec<(DocPath, FwdPath)>,
	) -> Result<(), RefusedReference> {
		let kind = match (
			entity.key_of::<LoadRoot>().is_some(),
			entity.key_of::<Preload>().is_some(),
		) {
			(true, true) => ImportKind::Preload,
			(true, false) => ImportKind::Lazy,
			_ => ImportKind::Eager,
		};
		for (name, value) in entity.iter_mut() {
			let Some(registration) = def_ids.resolve_key(registry, name)?
			else {
				continue;
			};
			let is_instance =
				registration.type_id() == TypeId::of::<Instance>();
			let holds = registration.data::<ReflectHoldChildren>().is_some();
			let edge = SceneMetaHoist::edge_kind(registration, kind);
			let reflected = keys.deserialize(registration, registry, value)?;
			let field = reflected
				.try_as_reflect()
				.and_then(|reflected| reflected.downcast_ref::<DocumentField>())
				.map(|field| {
					field.name.clone().unwrap_or_else(|| "root".into())
				});
			let mut refused = None;
			let mut found = |reference: &DocPath, text: Option<&mut Value>| {
				let resolved =
					namespace.complete(path, reference).map_err(|err| {
						refused = Some(reference.to_string());
						match &field {
							Some(field) => bevyhow!(
								"the field `{field}` takes the schema of \
							 `{reference}`, which is not in the package"
							),
							None => bevyhow!(
								"`{}`: {err}",
								registration
									.type_info()
									.type_path_table()
									.short_path()
							),
						}
					})?;
				if let Some(text) = text {
					*text = Value::Str(resolved.as_str().into());
				}
				references.push((reference.clone(), resolved.clone()));
				// a store's document is no scene of the package's to import
				if namespace.is_kept(&resolved) {
					if is_instance || field.is_some() {
						bevybail!(
							"`{resolved}` is kept by its folder's own store, \
							 so it is no scene of the package's: name one the \
							 package authors"
						);
					}
					return OK;
				}
				imports.insert(resolved, ImportEdge {
					kind: edge,
					instance: is_instance,
					rendered: is_instance && !in_template,
					held: holds,
				});
				Ok(())
			};
			if let Err(error) = ReferenceWalk::new(&mut found)
				.walk(reflected.as_ref(), Some(value))
			{
				// one before it that resolved is rewritten, so the first of its
				// text is the one refused
				let field = refused
					.and_then(|text| value.path_of(&Value::from(text)))
					.map(|path| (name.clone(), path));
				return Err(RefusedReference { error, field });
			}
		}
		Ok(())
	}
}

/// A reference of a document that was refused.
struct RefusedReference {
	error: BevyError,
	/// The component holding it and where in its value, where its text is
	/// there.
	field: Option<(SmolStr, FieldPath)>,
}

impl From<BevyError> for RefusedReference {
	fn from(error: BevyError) -> Self { Self { error, field: None } }
}

#[cfg(test)]
mod test {
	use super::*;
	use core::any::TypeId;

	#[derive(Component, Reflect, Serialize)]
	#[reflect(Component)]
	struct Stored;

	/// Registered as plain reflect, as `bevy/reflect_auto_register`
	/// registers a template without the data `install_types` adds.
	#[derive(Reflect)]
	struct PlainReflect;

	/// A name resolving to a type registered without its stored data is
	/// skipped rather than refusing the compile for its missing def id.
	#[beet_core::test]
	fn skips_a_type_registered_as_plain_reflect() {
		let mut registry = TypeRegistry::default();
		registry.register::<Stored>();
		registry.register::<PlainReflect>();
		let def_ids = DefIds::default();
		// held by the name a source wrote, as a template's tag is
		let mut resources = EntityBody::default().with_typed(&Stored).unwrap();
		resources.insert("PlainReflect", Value::Null);
		let body = SceneBody {
			resources,
			entities: default(),
		};
		CompiledDocument::types(&registry, &def_ids, &body)
			.unwrap()
			.into_iter()
			.collect::<Vec<_>>()
			.xpect_eq(vec![
				def_ids.of(&registry, TypeId::of::<Stored>()).unwrap(),
			]);
	}

	/// A component whose document loads on its own schedule, as a player's
	/// does only where a runtime plays it.
	#[derive(Default, Component, Reflect)]
	#[reflect(Component, Default, LazyReferences)]
	struct Player {
		src: Option<DocPath>,
	}

	/// A reference held by a type marked [`ReflectLazyReferences`] is a lazy
	/// edge, so the referenced document's needs stay out of the holder's
	/// load set.
	#[beet_core::test]
	fn a_lazy_references_type_makes_lazy_edges() {
		let world = (ScenePlugin, RecordPlugin).into_world();
		world
			.resource::<AppTypeRegistry>()
			.write()
			.register::<Player>();
		let parsers = DocParsers::of(&world);
		let files = FileIndex::from_iter([(
			fwd_path!("splash.bsx"),
			BlobRef::of(b"<Entity/>", MediaType::Bsx),
		)]);
		let namespace = Namespace::new(files, default(), default());
		CompiledDocument::compile(
			&parsers,
			&namespace,
			&FwdPath::new("page.bsx").unwrap(),
			&MediaBytes::new_str(
				MediaType::Bsx,
				r#"<Entity {Player{src: "splash.bsx"}}/>"#,
			),
		)
		.unwrap()
		.record
		.get::<Imports>()
		.unwrap()
		.0[&fwd_path!("splash.bsx")]
			.kind
			.xpect_eq(ImportKind::Lazy);
	}

	/// Frontmatter naming other documents, as a page credits its authors.
	#[derive(
		Default, Component, Reflect, LexiconDef, Serialize, Deserialize,
	)]
	#[reflect(Component, Default, LexiconDef, Frontmatter)]
	struct Credits {
		by: Vec<DocPath>,
	}

	/// `source` compiled as `page.bsx` beside a document at `actors/ada.md`.
	fn compile_credits(source: &str) -> Result<CompiledDocument> {
		let world = (ScenePlugin, RecordPlugin).into_world();
		world
			.resource::<AppTypeRegistry>()
			.write()
			.register::<Credits>();
		CompiledDocument::compile(
			&DocParsers::of(&world),
			&Namespace::new(
				FileIndex::from_iter([(
					fwd_path!("actors/ada.md"),
					BlobRef::of(b"# Ada", MediaType::Markdown),
				)]),
				default(),
				default(),
			),
			&FwdPath::new("page.bsx").unwrap(),
			&MediaBytes::new_str(MediaType::Bsx, source),
		)
	}

	/// Frontmatter names a document without loading it, with no mark of its
	/// own, and a path naming none still fails the compile.
	#[beet_core::test]
	fn frontmatter_makes_lazy_edges() {
		compile_credits(r#"<Entity {Credits{by: ["actors/ada.md"]}}/>"#)
			.unwrap()
			.record
			.get::<Imports>()
			.unwrap()
			.0[&fwd_path!("actors/ada.md")]
			.kind
			.xpect_eq(ImportKind::Lazy);
		compile_credits(r#"<Entity {Credits{by: ["actors/bob.md"]}}/>"#)
			.err()
			.unwrap()
			.to_string()
			.xpect_contains("actors/bob.md");
	}

	/// A document kept by its folder's own store is named by its path,
	/// written yet or not, and imported by nobody. A scene is made of one the
	/// package authors alone.
	#[beet_core::test]
	fn names_a_document_a_store_keeps() {
		let world = (ScenePlugin, RecordPlugin).into_world();
		world
			.resource::<AppTypeRegistry>()
			.write()
			.register::<Credits>();
		let parsers = DocParsers::of(&world);
		let mut namespace = Namespace::new(
			FileIndex::from_iter([(
				fwd_path!("threads/seed.md"),
				BlobRef::of(b"# Seed", MediaType::Markdown),
			)]),
			default(),
			default(),
		);
		let compile = |namespace: &Namespace, source: &str| {
			CompiledDocument::compile(
				&parsers,
				namespace,
				&FwdPath::new("pages/page.bsx").unwrap(),
				&MediaBytes::new_str(MediaType::Bsx, source),
			)
		};
		let page = r#"<Entity {Credits{by: ["../threads/chat", "../threads/seed.md"]}}/>"#;
		compile(&namespace, page)
			.err()
			.unwrap()
			.to_string()
			.xpect_contains("threads/chat");

		namespace.backed =
			BackedFolders([(fwd_path!("threads"), "threads".into())].into());
		let compiled = compile(&namespace, page).unwrap();
		let credits = compiled.record.get::<Credits>().unwrap();
		credits
			.by
			.iter()
			.map(|path| path.to_string())
			.collect::<Vec<_>>()
			.xpect_eq(vec!["threads/chat", "threads/seed.md"]);
		compiled
			.record
			.get::<Imports>()
			.unwrap()
			.0
			.into_keys()
			.collect::<Vec<_>>()
			.xpect_eq(vec![fwd_path!("threads/seed.md")]);
		compiled.missing.is_empty().xpect_true();
		compiled.stands_in(&namespace).xpect_true();
		compile(&namespace, r#"<Instance document="../threads/chat"/>"#)
			.err()
			.unwrap()
			.to_string()
			.xpect_contains("kept by its folder's own store");
	}

	/// A document's frontmatter is its root's alone: the same component on an
	/// entity beneath is that entity's own.
	#[beet_core::test]
	fn frontmatter_is_the_roots() {
		let title = |source: &str| {
			compile_credits(source)
				.unwrap()
				.record
				.try_get::<DocMeta>()
				.unwrap()
				.and_then(|meta| meta.title)
		};
		title(
			r#"<main {DocMeta{title:"Page"}}><p {DocMeta{title:"Aside"}}/></main>"#,
		)
		.xpect_eq(Some("Page".to_string()));
		title(r#"<main><p {DocMeta{title:"Aside"}}/></main>"#).xpect_none();
	}

	/// A plain value sharing a component's short path, as the css
	/// `Transform` does bevy's.
	#[derive(Default, Reflect)]
	#[allow(dead_code)]
	enum Turn {
		#[default]
		None,
		Rotate(f32),
	}

	/// A spread naming a component this binary lacks compiles, its name held,
	/// though a plain value of that name is registered.
	///
	/// REGRESSION: the held `Turn{scale:..}` was read against the plain enum,
	/// panicking in a dynamic struct representing it.
	#[beet_core::test]
	fn holds_a_spread_only_a_plain_value_names() {
		let world = (ScenePlugin, RecordPlugin).into_world();
		world
			.resource::<AppTypeRegistry>()
			.write()
			.register::<Turn>();
		let parsers = DocParsers::of(&world);
		let path = FwdPath::new("turn.bsx").unwrap();
		CompiledDocument::compile(
			&parsers,
			&Namespace::default(),
			&path,
			&MediaBytes::new_str(
				MediaType::Bsx,
				"<Entity {Turn{scale: [0, 0, 1]}}/>",
			),
		)
		.unwrap()
		.path
		.xpect_eq(path);
	}
}
