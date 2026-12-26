//! [`PackageSurface`]: what a dependent can rely on in a package, read from
//! its records.
use alloc::collections::BTreeMap;
use alloc::collections::BTreeSet;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// What a dependent can name in a package record or a release, and what each
/// name takes: the names it exports, and behind each the media type of a
/// plain file or the props, slots, routes, request params and requirement of a
/// document; and the runtimes it ships.
///
/// Read from records alone, the package's and the scene record of each
/// exported document, so comparing two releases fetches no body. Nothing a
/// dependent cannot name is here: a private document, a body's content, the
/// entry's own urls unless the entry is exported, and a collection, whose
/// records are read through its lexicon and never a requirement on the
/// package.
///
/// Two of them compare as a [`SurfaceDiff`](crate::prelude::SurfaceDiff).
#[derive(Debug, Default, Clone)]
pub struct PackageSurface {
	/// Each exported name and the file behind it.
	pub(super) names: ExportedNames,
	/// Each exported plain file's media type, by its path.
	pub(super) files: BTreeMap<FwdPath, MediaType>,
	/// Each exported document's interface, by its path.
	pub(super) documents: BTreeMap<FwdPath, DocumentSurface>,
	/// The runtimes the package ships.
	pub(super) runtimes: Vec<Runtime>,
	/// The schema of each document of the package a schema here names, and of
	/// each shape one names by its def id.
	pub(super) schemas: SchemaRegistry,
}

/// What an instance of one document takes, and what it needs.
#[derive(Debug, Default, Clone)]
pub(super) struct DocumentSurface {
	/// Its props, `None` where it takes none.
	pub props: Option<DocumentSchema>,
	/// Each slot it offers.
	pub slots: Slots,
	/// Each route it mounts, itself and through the documents it renders.
	pub routes: BTreeSet<SmolStr>,
	/// What it reads of the request rendering it, itself and through the
	/// documents it renders.
	pub inputs: DocumentInputs,
	/// Each condition a runtime meets to load it.
	pub requires: BTreeSet<String>,
	/// Each dependency's document its props or params name, whose schema is
	/// read as any value here, and the version pinned.
	pub dependencies: BTreeMap<DependencyName, Version>,
}

/// A dependency's document, by the account and name of its package and the
/// name it exports it by, so an alias changes nothing.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct DependencyName {
	pub did: Did,
	pub package: SmolStr,
	pub name: FwdPath,
}

impl core::fmt::Display for DependencyName {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		write!(f, "{}/{}", self.package, self.name)
	}
}

impl PackageSurface {
	/// The surface of `body`, a package record's or a release's holding
	/// `files`, the scene records they name read from `repo`; the inner error says why one that
	/// can be reached does not read, ie a component this binary no longer
	/// decodes.
	///
	/// ## Errors
	/// Errors when `repo` cannot be read.
	pub async fn read(
		repo: &Pds,
		body: &EntityBodyRecord,
		files: &FileIndex,
	) -> Result<Result<Self>> {
		// what the package's own record holds
		let mut reader = match SurfaceReader::new(body, files) {
			Ok(reader) => reader,
			Err(err) => return Ok(Err(err)),
		};
		// each exported document, then those its schemas name, until none
		// is left unread
		let mut wanted = reader.exported_documents();
		while !wanted.is_empty() {
			let records =
				async_ext::try_join_all(wanted.into_iter().map(|path| {
					let scene = files
						.scene(&path)
						.map(|scene| repo.scene_ref(&scene.record));
					async move {
						let scene = scene.ok_or_else(|| {
							bevyhow!("`{path}` is no document of the package")
						})?;
						repo.get_record(
							&SceneRecord::COLLECTION,
							scene.uri.rkey(),
						)
						.await
						.map(|entry| (path, scene, entry))
					}
				}))
				.await?;
			wanted = match reader.insert(records) {
				Ok(wanted) => wanted,
				Err(err) => return Ok(Err(err)),
			};
		}
		Ok(reader.finish())
	}
}

/// A surface being read: the package record's part, and each scene record
/// read so far.
struct SurfaceReader<'a> {
	names: ExportedNames,
	files: &'a FileIndex,
	routes: MountedRoutes,
	inputs: RequestInputs,
	dependencies: Dependencies,
	runtimes: ExportRuntimes,
	/// Every shape a schema of the package names by its def id.
	schema_defs: SchemaDefs,
	/// Each document read, exported or named by a schema of one.
	documents: BTreeMap<FwdPath, EntityBodyRecord>,
}

impl<'a> SurfaceReader<'a> {
	fn new(body: &EntityBodyRecord, files: &'a FileIndex) -> Result<Self> {
		Self {
			names: body
				.try_get::<Exports>()?
				.unwrap_or_default()
				.names(files)?,
			files,
			routes: body.try_get()?.unwrap_or_default(),
			inputs: body.try_get()?.unwrap_or_default(),
			dependencies: body.try_get()?.unwrap_or_default(),
			runtimes: body.try_get()?.unwrap_or_default(),
			schema_defs: body.try_get()?.unwrap_or_default(),
			documents: default(),
		}
		.xok()
	}

	/// The path of each document exported, once.
	fn exported_documents(&self) -> BTreeSet<FwdPath> {
		self.names
			.iter()
			.map(|(_, path)| path)
			.filter(|path| self.files.scene(path).is_some())
			.cloned()
			.collect()
	}

	/// Hold each scene record read, answering the documents of the package
	/// they name and none has read yet.
	///
	/// ## Errors
	/// Errors when one is missing, is no longer the record named or does not
	/// decode.
	fn insert(
		&mut self,
		records: Vec<(FwdPath, StrongRef, Option<RecordEntry>)>,
	) -> Result<BTreeSet<FwdPath>> {
		let mut named = BTreeSet::new();
		for (path, scene, entry) in records {
			let entry = entry.ok_or_else(|| {
				bevyhow!("the scene of `{path}`, {}, is gone", scene.uri)
			})?;
			if entry.cid != scene.cid {
				bevybail!(
					"the scene of `{path}`, {}, was named by {} but is now {}",
					scene.uri,
					scene.cid,
					entry.cid
				);
			}
			let record = EntityBodyRecord::try_from(entry.value)?;
			if let Some(props) = record.try_get::<DocumentSchema>()? {
				named.extend(Self::documents_of(&props.schema)?);
			}
			if let Some(inputs) = self.inputs.get(&path) {
				for field in &inputs.fields {
					named.extend(Self::documents_of(&field.schema)?);
				}
			}
			self.documents.insert(path, record);
		}
		named
			.into_iter()
			.filter(|path| {
				self.files.scene(path).is_some()
					&& !self.documents.contains_key(path)
			})
			.collect::<BTreeSet<_>>()
			.xok()
	}

	/// The path of each document `schema` names, package absolute.
	fn documents_of(schema: &ValueSchema) -> Result<Vec<FwdPath>> {
		schema
			.documents()
			.into_iter()
			.map(DocPath::fwd_path)
			.collect::<Result<Vec<_>>>()
	}

	fn finish(self) -> Result<PackageSurface> {
		let mut schemas = SchemaRegistry::default();
		self.schema_defs.register(&mut schemas);
		for (path, record) in &self.documents {
			if let Some(props) = record.try_get::<DocumentSchema>()? {
				schemas.insert_located(path.clone(), props.schema);
			}
		}
		let mut files = BTreeMap::new();
		let mut documents = BTreeMap::new();
		for (_, path) in self.names.iter() {
			if self.files.scene(path).is_some() {
				documents.insert(path.clone(), self.document(path, &schemas)?);
			} else if let Some(blob) = self.files.blob(path) {
				files.insert(path.clone(), blob.mime_type.clone());
			}
		}
		PackageSurface {
			names: self.names,
			files,
			documents,
			runtimes: self.runtimes.0,
			schemas,
		}
		.xok()
	}

	/// The interface of the exported document at `path`.
	fn document(
		&self,
		path: &FwdPath,
		schemas: &SchemaRegistry,
	) -> Result<DocumentSurface> {
		let record = &self.documents[path];
		let props = record.try_get::<DocumentSchema>()?;
		let inputs = self.inputs.get(path).cloned().unwrap_or_default();
		let dependencies = self.dependencies_of(
			props
				.iter()
				.map(|props| &props.schema)
				.chain(inputs.fields.iter().map(|field| &field.schema)),
			schemas,
		)?;
		DocumentSurface {
			props,
			slots: record.try_get()?.unwrap_or_default(),
			routes: self.routes.0.get(path).cloned().unwrap_or_default(),
			inputs,
			requires: match self
				.files
				.load_set(path)
				.and_then(|set| set.requires.as_ref())
			{
				Some(condition) => {
					RequireCfg::new(condition.clone()).members()?
				}
				None => default(),
			},
			dependencies,
		}
		.xok()
	}

	/// Each dependency's document `roots` name, through the documents of the
	/// package they name.
	fn dependencies_of<'b>(
		&self,
		roots: impl Iterator<Item = &'b ValueSchema>,
		schemas: &SchemaRegistry,
	) -> Result<BTreeMap<DependencyName, Version>> {
		let mut found = BTreeMap::new();
		let mut seen = BTreeSet::new();
		let mut left = roots
			.map(Self::documents_of)
			.collect::<Result<Vec<_>>>()?
			.concat();
		while let Some(path) = left.pop() {
			if !seen.insert(path.clone()) {
				continue;
			}
			if let Some(schema) = schemas.located(&path) {
				left.extend(Self::documents_of(schema)?);
				continue;
			}
			// `<dependency>/<name>`, the prefix this package names it by
			let Some((prefix, name)) = path.as_str().split_once('/') else {
				continue;
			};
			let Some(pin) = self
				.dependencies
				.0
				.iter()
				.find(|(key, _)| key.as_str() == prefix)
				.and_then(|(_, dependency)| dependency.resolved.as_ref())
			else {
				continue;
			};
			let rkey = pin.record.uri.rkey().as_str();
			found.insert(
				DependencyName {
					did: pin.did.clone(),
					package: rkey
						.split_once(':')
						.map_or(rkey, |(package, _)| package)
						.into(),
					name: FwdPath::new(name)?,
				},
				pin.version.clone(),
			);
		}
		found.xok()
	}
}
