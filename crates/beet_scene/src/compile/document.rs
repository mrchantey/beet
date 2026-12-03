//! One document compiled into a scene: its references resolved, its skeleton
//! spawned in a compile world, and its scene meta hoisted onto the record.
use crate::prelude::*;
use alloc::collections::BTreeMap;
use beet_core::prelude::*;
use bevy_reflect::TypeRegistry;
use core::any::TypeId;

/// One document compiled: the scene body with every reference package
/// absolute and complete, its postcard bytes, the record they key, and what
/// package meta checks of it.
pub(super) struct CompiledDocument {
	/// The document's path in its package.
	pub path: FwdPath,
	/// The document as it was read, for an error's position.
	pub source: DocumentSource,
	/// The scene body's blob, postcard bytes of the resolved body.
	pub blob: Vec<u8>,
	/// The record over that blob, scene meta and all. Its provenance is set
	/// as it is written.
	pub record: EntityBodyRecord,
	/// Every [`Instance`] the document makes, for the props check.
	pub uses: Vec<BodyUse>,
	/// Every `@prop` read outside a `<template>`, whose rows read their item,
	/// by the key of the entity reading it, for the check that the document
	/// declares what its body reads.
	pub reads: Vec<(EntityKey, FieldPath)>,
	/// Every field naming another document's schema, by its entity's key and
	/// name, for the check that the reference resolves.
	pub field_documents: Vec<(EntityKey, SmolStr, FwdPath)>,
}

impl CompiledDocument {
	/// The reference to the body's blob, which keys the record.
	pub fn blob_ref(&self) -> BlobRef {
		self.record
			.get::<BlobRef>()
			.expect("a compiled document's record holds its blob")
	}

	/// The document's metadata, every frontmatter component of its record
	/// keyed by NSID, which its [`SceneRef`] carries so a lister of the
	/// package's documents fetches no scene.
	pub fn metadata(&self, registry: &TypeRegistry) -> Map {
		SceneMetaHoist::frontmatter(registry, &self.record)
	}

	/// Where the entity at `key` was written, its document's path where it
	/// has none.
	pub fn position(&self, key: &EntityKey) -> String {
		self.source
			.position(key)
			.map(|position| position.to_string())
			.unwrap_or_else(|| format!("{} at `{key}`", self.path))
	}
}

/// Every name a document's references may take: this package's files, and
/// each dependency's under the prefix documents name it by.
#[derive(Default)]
pub(super) struct Namespace {
	pub files: Files,
	pub dependencies: BTreeMap<PackageName, Files>,
}

impl Namespace {
	/// The file `reference`, written in the document at `document`, names:
	/// package absolute with its extension, through a dependency's prefix
	/// where its first segment is one.
	///
	/// ## Errors
	/// Errors when it names no file, or names two by leaving off an
	/// extension they differ by.
	pub fn complete(
		&self,
		document: &FwdPath,
		reference: &DocPath,
	) -> Result<FwdPath> {
		let path = reference.resolve(document)?;
		let (prefix, files, within) =
			match path.as_str().split_once('/').and_then(|(first, rest)| {
				PackageName::parse(first)
					.ok()
					.and_then(|key| self.dependencies.get_key_value(&key))
					.and_then(|(key, files)| {
						FwdPath::new(rest)
							.ok()
							.map(|within| (Some(key), files, within))
					})
			}) {
				Some(found) => found,
				None => (None, &self.files, path.clone()),
			};
		let prefix_path = prefix
			.map(|prefix| FwdPath::new(prefix.as_str()))
			.transpose()?;
		let prefixed = |path: FwdPath| match &prefix_path {
			Some(prefix) => prefix.join(&path),
			None => path,
		};
		match files.completions(&within).as_slice() {
			[] => {
				bevybail!("`{reference}` names no file of the {}", match prefix
				{
					Some(prefix) => format!("dependency `{prefix}`"),
					None => "package".into(),
				})
			}
			[found] => prefixed(found.clone()).xok(),
			many => bevybail!(
				"`{reference}` is ambiguous, naming {}: write its extension",
				many.iter()
					.map(|path| format!("`{}`", prefixed(path.clone())))
					.collect::<Vec<_>>()
					.join(" and ")
			),
		}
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
		let source = parsers.read(bytes, Some(path))?;
		let mut body = source.body().clone();
		let types = parsers.types().clone();
		let registry = types.read();
		let located =
			|key: &EntityKey, err: BevyError| match source.position(key) {
				Some(position) => bevyhow!("{position}: {err}"),
				None => bevyhow!("{path} at `{key}`: {err}"),
			};

		// resolve every reference, recording each edge and every use
		let mut imports = Imports::default();
		let mut uses = Vec::new();
		let keys = EntityKeys::new(body.entities.keys().cloned());
		for (key, entity) in body.entities.iter_mut() {
			Self::resolve_entity(
				&registry,
				&keys,
				namespace,
				path,
				key,
				entity,
				&mut imports,
				&mut uses,
			)
			.map_err(|err| located(key, err))?;
		}

		// the meta entity, hoisted from the skeleton, its imports the ones
		// resolved above, extensions completed
		let mut record = SceneMetaHoist::new(&types)
			.meta(&body, path)
			.map_err(|err| Self::placed(&source, path, err))?;
		if !imports.0.is_empty() {
			record.insert(&imports)?;
		}
		for use_site in uses.iter_mut() {
			use_site.bound = Self::bound(&registry, &body, &use_site.key)?;
		}
		let reads = Self::reads(&registry, &body)?;
		let field_documents =
			SceneMetaHoist::components::<DocumentField>(&registry, &body)?
				.into_iter()
				.filter_map(|(key, field)| {
					let document = field.document?.fwd_path().ok()?;
					(key, field.name.unwrap_or_else(|| "root".into()), document)
						.xsome()
				})
				.collect();
		let blob = MediaType::Postcard.serialize(&body)?;
		record.insert(&BlobRef::of(&blob, MediaType::Postcard))?;
		Self {
			path: path.clone(),
			source,
			blob,
			record,
			uses,
			reads,
			field_documents,
		}
		.xok()
	}

	/// The scene meta of the document at `path` as written, nothing resolved:
	/// what an entry declares (its [`Package`] and dependencies), read before
	/// any reference can resolve.
	pub fn declarations(
		parsers: &DocParsers,
		path: &FwdPath,
		bytes: &MediaBytes,
	) -> Result<EntityBodyRecord> {
		let source = parsers.read(bytes, Some(path))?;
		SceneMetaHoist::new(parsers.types())
			.meta(source.body(), path)
			.map_err(|err| Self::placed(&source, path, err))
	}

	/// `err` placed where the entity it names was written, when a
	/// [`SceneMetaError`] names one.
	pub fn placed(
		source: &DocumentSource,
		path: &FwdPath,
		err: BevyError,
	) -> BevyError {
		match err
			.downcast_ref::<SceneMetaError>()
			.map(|meta| meta.key.clone())
		{
			Some(key) => match source.position(&key) {
				Some(position) => bevyhow!("{position}: {err}"),
				None => bevyhow!("{path} at `{key}`: {err}"),
			},
			None => err,
		}
	}

	/// The paths of the props a binding fills at the use site `site`: each
	/// binding entity related to it, by the field its [`FieldRef`] writes.
	fn bound(
		registry: &TypeRegistry,
		body: &SceneBody,
		site: &EntityKey,
	) -> Result<Vec<FieldPath>> {
		let prefix = format!("{site}/@");
		SceneMetaHoist::components::<FieldRef>(registry, body)?
			.into_iter()
			.filter(|(key, _)| key.as_str().starts_with(&prefix))
			.map(|(_, field)| field.field_path)
			.collect::<Vec<_>>()
			.xok()
	}

	/// Every `@prop` read of `body` outside a `<template>`, by the key of the
	/// entity reading it.
	fn reads(
		registry: &TypeRegistry,
		body: &SceneBody,
	) -> Result<Vec<(EntityKey, FieldPath)>> {
		let held = Self::held(registry, body);
		let fields = SceneMetaHoist::components::<FieldRef>(registry, body)?
			.into_iter()
			.filter(|(_, field)| field.document == DocumentPath::Props)
			.map(|(key, field)| (key, field.field_path));
		let sources =
			SceneMetaHoist::components::<SourceFieldRef>(registry, body)?
				.into_iter()
				.filter(|(_, source)| source.document == DocumentPath::Props)
				.map(|(key, source)| (key, source.field_path));
		fields
			.chain(sources)
			.filter(|(key, _)| !held.contains(key))
			.collect::<Vec<_>>()
			.xok()
	}

	/// The key of every entity under a [`Prefab`], a `<template>` whose rows
	/// scope their own reads.
	fn held(registry: &TypeRegistry, body: &SceneBody) -> HashSet<EntityKey> {
		let parents = body
			.entities
			.iter()
			.filter_map(|(key, entity)| {
				entity
					.iter()
					.find_map(|(name, value)| {
						DynamicTemplate::registration(registry, name)
							.filter(|registration| {
								registration.type_info().is::<ChildOf>()
									|| registration
										.type_info()
										.is::<AttributeOf>()
							})
							.and_then(|_| EntityKey::of_reference(value))
					})
					.map(|parent| (key.clone(), parent))
			})
			.collect::<HashMap<_, _>>();
		let prefabs = body
			.entities
			.iter()
			.filter(|(_, entity)| {
				SceneMetaHoist::holds::<Prefab>(registry, entity)
			})
			.map(|(key, _)| key.clone())
			.collect::<HashSet<_>>();
		body.entities
			.keys()
			.filter(|key| {
				let mut next = parents.get(*key);
				while let Some(parent) = next {
					if prefabs.contains(parent) {
						return true;
					}
					next = parents.get(parent);
				}
				false
			})
			.cloned()
			.collect()
	}

	/// Resolve every reference one entity's components hold, rewriting each
	/// where it was written.
	#[allow(clippy::too_many_arguments)]
	fn resolve_entity(
		registry: &TypeRegistry,
		keys: &EntityKeys,
		namespace: &Namespace,
		path: &FwdPath,
		key: &EntityKey,
		entity: &mut EntityBody,
		imports: &mut Imports,
		uses: &mut Vec<BodyUse>,
	) -> Result {
		let kind = match (
			SceneMetaHoist::holds::<LoadRoot>(registry, entity),
			SceneMetaHoist::holds::<Preload>(registry, entity),
		) {
			(true, true) => ImportKind::Preload,
			(true, false) => ImportKind::Lazy,
			_ => ImportKind::Eager,
		};
		for (name, value) in entity.iter_mut() {
			let Some(registration) =
				DynamicTemplate::registration(registry, name)
			else {
				continue;
			};
			let instance = registration.type_id() == TypeId::of::<Instance>();
			let reflected = keys.deserialize(registration, registry, value)?;
			let field = reflected
				.try_as_reflect()
				.and_then(|reflected| reflected.downcast_ref::<DocumentField>())
				.map(|field| {
					field.name.clone().unwrap_or_else(|| "root".into())
				});
			let mut found = |reference: &DocPath, text: Option<&mut Value>| {
				let resolved =
					namespace.complete(path, reference).map_err(|err| {
						match &field {
							Some(field) => bevyhow!(
								"the field `{field}` takes the schema of \
							 `{reference}`, which is not in the package"
							),
							None => bevyhow!("`{name}`: {err}"),
						}
					})?;
				if let Some(text) = text {
					*text = Value::Str(resolved.as_str().into());
				}
				imports.insert(resolved, ImportEdge {
					kind: match instance {
						true => kind,
						false => ImportKind::Eager,
					},
					instance,
				});
				Ok(())
			};
			ReferenceWalk::new(&mut found)
				.walk(reflected.as_ref(), Some(value))?;
			if instance
				&& let Some(use_site) = reflected
					.try_as_reflect()
					.and_then(|reflected| reflected.downcast_ref::<Instance>())
			{
				uses.push(BodyUse {
					key: key.clone(),
					document: namespace.complete(path, &use_site.document)?,
					props: use_site.props.clone(),
					bound: Vec::new(),
				});
			}
		}
		Ok(())
	}
}
