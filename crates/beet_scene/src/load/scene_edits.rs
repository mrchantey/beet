//! [`LinkedPackage::write_scene`] and [`LinkedPackage::discard_edit`]: an
//! edited scene written where its package is read from, kept in front of its
//! source until discarded.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use bevy::ecs::reflect::AppTypeRegistry;

impl LinkedPackage {
	/// Write `body`, the document at `path` as edited, as that document's
	/// scene into the repo this package was read from, which is the store the
	/// runtime writes to: a source launch's compiled form or a browser's local
	/// store. The edit is the user's version, listed in the package record's
	/// [`Edits`] so every later compile keeps it in front of its source until
	/// it is discarded ([`discard_edit`](Self::discard_edit)).
	///
	/// The scene record's meta is the edited body's own, derived again by the
	/// hoist the compiler runs ([`SceneMetaHoist`]) over `parsers`' types, so an edit to
	/// a field is an edit to the document's [`DocumentSchema`], with its
	/// [`Provenance`] naming the scene it was edited from. An edit passing
	/// through a state the hoist refuses, ie a field added before it is named,
	/// is written too, keeping the meta of the scene it was edited from, the
	/// refusal a diagnostic on its edit. Then what one edit can move of the
	/// package meta runs again over the package's scenes: each load set
	/// reaching the document follows its imports, and every instance of an edited
	/// document and every instance one makes is checked against the schemas as
	/// they now stand. The edit is written whatever the check finds, each
	/// failing instance a diagnostic on its edit ([`Edit::diagnostics`]), logged
	/// here. The package record is written only if no other write moves it
	/// between its read and this write. Answers the edited scene's body cid.
	///
	/// Every runtime reading the package hears the record change as any store
	/// change, and reloads the instances not already showing the edit.
	///
	/// ## Errors
	/// Errors for a release, which is never rewritten, when `path` is no
	/// document of the package, and when another write moves the package
	/// record between its read and this write ([`RecordConflict`]).
	pub async fn write_scene(
		&self,
		parsers: &DocParsers,
		path: &FwdPath,
		body: &SceneBody,
	) -> Result<Cid> {
		let mut record = BranchRecordEdit::read(self).await?;
		let shown = record.scene(path)?;
		let pds = self.loader().pds();

		// the scene, keyed by its content, its meta its own, or the meta it
		// was edited from where the edit's own is refused
		let (mut scene, refused) =
			match SceneMetaHoist::new(parsers.types(), parsers.def_ids())
				.record(body, path)
			{
				Ok(scene) => (scene, None),
				Err(err) if err.downcast_ref::<SceneMetaError>().is_some() => {
					let shown = pds
						.get::<SceneRecord>(shown.record.uri.rkey())
						.await?
						.ok_or_else(|| {
							bevyhow!(
								"`{}` holds no scene record",
								shown.record.uri
							)
						})?
						.value
						.into_body();
					(shown, Some(err))
				}
				Err(err) => return Err(err),
			};
		let meta = SceneMetaHoist::frontmatter(&parsers.types().read(), &scene);
		let bytes = MediaType::Postcard.serialize(body)?;
		let blob = pds
			.upload_blob(bytes::Bytes::from(bytes), MediaType::Postcard)
			.await?;
		scene.insert(&blob)?;
		scene.insert(&Provenance::new([ProvenanceSource::Record(
			shown.record.clone(),
		)]))?;
		let written = pds
			.put(&Rkeyed::new(
				Rkey::parse(blob.cid.as_str())?,
				SceneRecord::accept(scene.clone())?,
			))
			.await?;

		// listed as an edit, made from the compiled scene where this is the
		// first, and repointed
		let mut edits = record.edits()?;
		edits.0.entry(path.clone()).or_insert_with(|| Edit {
			edited_from: shown.record.clone(),
			compiled: shown.clone(),
			diagnostics: default(),
		});
		record.repoint(path, SceneRef {
			record: written,
			meta,
			heads: shown.heads.clone(),
		})?;

		// what one edit moves of the package meta: the load sets, and all a
		// package meta derives, as a compile derives it
		let mut set = record.scene_set(path, scene).await?;
		record.relink_load_sets(&set, path)?;
		let derived =
			record.derive_package_meta(parsers.types(), &mut set, self);
		let scenes = record.body.get::<Scenes>()?;
		let reads = set
			.edit_readers(&edits)
			.into_iter()
			.map(|document| {
				let scenes = &scenes;
				async move {
					let body = self.scene_body(scenes, &document).await?;
					Ok::<_, BevyError>((document, body))
				}
			})
			.collect::<Vec<_>>();
		let read = async_ext::try_join_all_bounded(
			BlobStore::GET_ALL_CONCURRENCY,
			reads,
		)
		.await?
		.into_iter()
		.collect::<alloc::collections::BTreeMap<_, _>>();
		let mut diagnostics =
			set.edit_diagnostics(parsers, &edits, &scenes, &read)?;
		if let Err(err) = derived {
			diagnostics.entry(path.clone()).or_default().push(
				format!(
					"{path}: {err}, so the package keeps the meta it had \
					 before the edit"
				)
				.into(),
			);
		}
		if let Some(refused) = refused {
			diagnostics.entry(path.clone()).or_default().insert(
				0,
				format!(
					"{path}: {refused}, so it keeps the meta of the scene it \
					 was edited from"
				)
				.into(),
			);
		}
		for (edited, edit) in edits.0.iter_mut() {
			edit.diagnostics = diagnostics.remove(edited).unwrap_or_default();
			for diagnostic in &edit.diagnostics {
				warn!("{diagnostic}");
			}
		}
		record.set_edits(edits)?;
		record.write().await?;
		debug!("`{path}` written as {} in {}", blob.cid, pds.describe());
		blob.cid.xok()
	}

	/// The scene body `scenes` shows at `path`, fetched through the loader.
	async fn scene_body(
		&self,
		scenes: &Scenes,
		path: &FwdPath,
	) -> Result<SceneBody> {
		let cid = scenes
			.0
			.get(path)
			.ok_or_else(|| bevyhow!("`{path}` is no document of the package"))?
			.body_cid()?;
		let (bytes, _) = self.loader().blob(&cid, path).await?;
		MediaType::Postcard
			.deserialize::<SceneBody>(&bytes)
			.map_err(|err| bevyhow!("`{path}`: {err}"))
	}

	/// Discard the edit kept at `path`, restoring the scene its source
	/// compiles to, the one [`Edits`] records: the package record is
	/// repointed and the edit unlisted, written only if no other write moves
	/// it between its read and this write. Answers the restored scene's body
	/// cid.
	///
	/// ## Errors
	/// Errors for a release, when `path` holds no edit, and when another
	/// write moves the package record between its read and this write
	/// ([`RecordConflict`]).
	pub async fn discard_edit(&self, path: &FwdPath) -> Result<Cid> {
		let mut record = BranchRecordEdit::read(self).await?;
		let mut edits = record.edits()?;
		let Some(edit) = edits.0.remove(path) else {
			bevybail!("`{path}` holds no edit to discard");
		};
		let restored = edit.compiled.body_cid()?;
		record.repoint(path, edit.compiled)?;
		record.set_edits(edits)?;
		record.write().await?;
		debug!(
			"the edit to `{path}` discarded, {restored} restored in {}",
			self.loader().pds().describe()
		);
		restored.xok()
	}

	/// The edits kept in front of this package's sources.
	///
	/// ## Errors
	/// Errors when the package record's edits do not read.
	pub fn edits(&self) -> Result<Edits> {
		self.package()
			.body()
			.try_get::<Edits>()?
			.unwrap_or_default()
			.xok()
	}
}

/// The package record of a branch read for a rewrite: its body changed in
/// place, then written only if nothing moved it since the read.
struct BranchRecordEdit {
	pds: Pds,
	rkey: Rkey,
	/// The cid read, the write's precondition.
	read: Cid,
	body: EntityBodyRecord,
}

impl BranchRecordEdit {
	/// The package record of `linked`'s branch as it now stands, an earlier
	/// write in it.
	async fn read(linked: &LinkedPackage) -> Result<Self> {
		let package = linked.package();
		let name = &package.package().name;
		if !matches!(package.variant(), PackageVariant::Branch(_)) {
			bevybail!(
				"`{}` is a release, which is never rewritten: edit its branch",
				package.record().uri
			);
		}
		let pds = linked.loader().pds().clone();
		let rkey = package.variant().rkey(name);
		let record = pds
			.get::<PackageRecord>(&rkey)
			.await?
			.ok_or_else(|| bevyhow!("`{}` is gone", package.record().uri))?;
		Self {
			pds,
			rkey,
			read: record.cid.clone(),
			body: record.value.into_body(),
		}
		.xok()
	}

	/// The scene the record shows at `path`.
	fn scene(&self, path: &FwdPath) -> Result<SceneRef> {
		self.body
			.get::<Scenes>()?
			.0
			.remove(path)
			.ok_or_else(|| bevyhow!("`{path}` is no document of the package"))
	}

	/// The record's edits.
	fn edits(&self) -> Result<Edits> {
		self.body.try_get::<Edits>()?.unwrap_or_default().xok()
	}

	/// Replace the record's edits, dropping the component once none is left.
	fn set_edits(&mut self, edits: Edits) -> Result {
		match edits.0.is_empty() {
			true => {
				self.body.remove(&Edits::DEF);
			}
			false => self.body.insert(&edits)?,
		}
		Ok(())
	}

	/// Show `scene` at `path`, every load set naming the scene shown before
	/// naming it instead.
	fn repoint(&mut self, path: &FwdPath, scene: SceneRef) -> Result {
		let mut scenes = self.body.get::<Scenes>()?;
		let previous = scenes
			.0
			.insert(path.clone(), scene.clone())
			.ok_or_else(|| bevyhow!("`{path}` is no document of the package"))?
			.body_cid()?;
		let next = scene.body_cid()?;
		let mut load_sets =
			self.body.try_get::<LoadSets>()?.unwrap_or_default();
		for set in load_sets.0.values_mut() {
			for cid in set.scenes.iter_mut().filter(|cid| **cid == previous) {
				*cid = next.clone();
			}
		}
		self.body.insert(&scenes)?;
		self.body.insert(&load_sets)?;
		Ok(())
	}

	/// Every scene record the record shows, `scene` in place of the one at
	/// `path`, with the package's files.
	async fn scene_set(
		&self,
		path: &FwdPath,
		scene: EntityBodyRecord,
	) -> Result<SceneSet> {
		// every other record in parallel, a round trip as a load set's is
		let reads = self
			.body
			.get::<Scenes>()?
			.0
			.into_iter()
			.filter(|(document, _)| document != path)
			.map(|(document, scene_ref)| {
				let pds = self.pds.clone();
				async move {
					let record = pds
						.get::<SceneRecord>(scene_ref.record.uri.rkey())
						.await?
						.ok_or_else(|| {
							bevyhow!(
								"`{}` holds no scene record",
								scene_ref.record.uri
							)
						})?;
					Ok::<_, BevyError>((document, record.value.into_body()))
				}
			})
			.collect::<Vec<_>>();
		let mut records = async_ext::try_join_all_bounded(
			BlobStore::GET_ALL_CONCURRENCY,
			reads,
		)
		.await?
		.into_iter()
		.collect::<alloc::collections::BTreeMap<_, _>>();
		records.insert(path.clone(), scene);
		SceneSet {
			records,
			files: self.body.try_get::<Files>()?.unwrap_or_default(),
			dependency_sets: default(),
			dependencies: default(),
		}
		.xok()
	}

	/// Follow each load set reaching the document at `path` through its
	/// imports as they now stand, keeping what this package's scenes do not
	/// name (a dependency's), which only a compile resolves.
	fn relink_load_sets(&mut self, set: &SceneSet, path: &FwdPath) -> Result {
		let scenes = self.body.get::<Scenes>()?;
		let cid = scenes.0[path].body_cid()?;
		let own = scenes
			.0
			.values()
			.map(SceneRef::body_cid)
			.collect::<Result<Vec<_>>>()?;
		let mut load_sets =
			self.body.try_get::<LoadSets>()?.unwrap_or_default();
		let reaching = load_sets
			.0
			.iter()
			.filter(|(_, load_set)| load_set.scenes.contains(&cid))
			.map(|(root, _)| root.clone())
			.collect::<Vec<_>>();
		let relinked = set.load_sets(&reaching)?;
		for (root, mut next) in relinked.0 {
			if let Some(previous) = load_sets.0.get(&root) {
				let foreign = previous
					.scenes
					.iter()
					.filter(|scene| {
						!own.contains(scene) && !next.scenes.contains(scene)
					})
					.cloned()
					.collect::<Vec<_>>();
				next.scenes.extend(foreign);
			}
			load_sets.0.insert(root, next);
		}
		self.body.insert(&load_sets)?;
		Ok(())
	}

	/// Derive every [`PackageMeta`] again over `set`, the scenes as the edit
	/// leaves them, each dependency's document in reach read through
	/// `linked`, replacing what the record held: what a compile derives, so
	/// an edit moves it as a compile would. The record is untouched where a
	/// derivation refuses.
	fn derive_package_meta(
		&mut self,
		types: &AppTypeRegistry,
		set: &mut SceneSet,
		linked: &LinkedPackage,
	) -> Result {
		let documents =
			self.body.get::<Scenes>()?.0.into_keys().collect::<Vec<_>>();
		let targets = set
			.records
			.values()
			.filter_map(|record| record.try_get::<Imports>().ok().flatten())
			.flat_map(|imports| imports.0.into_keys())
			.filter(|target| !set.records.contains_key(target))
			.collect::<alloc::collections::BTreeSet<_>>();
		for target in targets {
			let Ok((owner, local)) =
				linked.locate(&DocPath::from(target.clone()))
			else {
				continue;
			};
			if owner.key() == linked.key() {
				continue;
			}
			let (file, _) = owner.package().scene(&local)?;
			set.dependencies.insert(target, DependencyDocument {
				file,
				package: alloc::sync::Arc::new(owner.package().body().clone()),
			});
		}
		let registry = types.read();
		let mut world = World::new();
		world.insert_resource(types.clone());
		let meta = world.spawn_empty().id();
		set.apply_package_meta(&mut world, &registry, &documents, meta)?;
		let derived = SceneMetaHoist::record_of(
			&world,
			&registry,
			meta,
			PackageRecord::COLLECTION,
		)?;
		for (registration, _) in registry.iter_with_data::<ReflectPackageMeta>()
		{
			if let Some(lexicon) = registration.data::<ReflectLexiconDef>() {
				self.body.remove(lexicon.def());
			}
		}
		for (nsid, value) in derived.components() {
			self.body.insert_value(nsid.clone(), value.clone());
		}
		Ok(())
	}

	/// Write the record, if nothing moved it since the read.
	async fn write(self) -> Result {
		self.pds
			.put_if(
				&Rkeyed::new(self.rkey, PackageRecord::accept(self.body)?),
				Precondition::Matches(self.read),
			)
			.await?;
		Ok(())
	}
}

#[cfg(all(test, feature = "compile", feature = "bsx"))]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	/// An edit written through a fork of a published package lands in the
	/// fork's local half, and a fresh fork over the same halves reads the
	/// edited package back in front of the published one, which is
	/// untouched: a browser's edits surviving its reload.
	#[beet_core::test]
	async fn an_edit_through_a_fork_reads_back() {
		let world =
			(AsyncPlugin, DocumentPlugin, SceneStorePlugin).into_world();
		let upstream = BlobStore::temp();
		for (path, text) in [
			("Card.bsx", "<i>one</i>"),
			("main.bsx", r#"<main><Instance document="./Card"/></main>"#),
		] {
			upstream
				.insert(&FwdPath::new(path).unwrap(), text.to_string())
				.await
				.unwrap();
		}
		let compiler = PackageCompiler::new(
			DocParsers::of(&world).clone(),
			PackageLoader::local_pds(&upstream),
		);
		let report = compiler
			.compile(&upstream, &fwd_path!("main.bsx"))
			.await
			.unwrap();
		let name = report.package.name.clone();
		let local = BlobStore::temp();
		let fork =
			|| BlobStore::new(StoreFork::new(local.clone(), upstream.clone()));
		let open = async |store: BlobStore| {
			LinkedPackage::open(
				PackageLoader::new(
					PackageLoader::local_pds(&store)
						.package_space(name.as_str())
						.unwrap(),
				),
				&name,
				&PackageVariant::Branch(BranchName::MAIN),
			)
			.await
			.unwrap()
		};
		let card = DocPath::from(fwd_path!("Card.bsx"));
		let linked = open(fork()).await;
		let original = linked.package().scene(&card).unwrap().1;
		let body = DocParsers::of(&world)
			.body(&MediaBytes::new_bsx("<i>two</i>"))
			.unwrap();
		let edited = linked
			.write_scene(&DocParsers::of(&world), &fwd_path!("Card.bsx"), &body)
			.await
			.unwrap();
		edited.xpect_not_eq(original.clone());
		open(fork())
			.await
			.package()
			.scene(&card)
			.unwrap()
			.1
			.xpect_eq(edited);
		open(upstream.clone())
			.await
			.package()
			.scene(&card)
			.unwrap()
			.1
			.xpect_eq(original);
	}

	/// An edit in a browser's fork is kept across a source change on the
	/// server: the server's compile moves the published package, and the
	/// tab's compile of the fork keeps the edit in front of it, saying the
	/// source moved.
	#[beet_core::test]
	async fn an_edit_through_a_fork_survives_an_upstream_compile() {
		let world =
			(AsyncPlugin, DocumentPlugin, SceneStorePlugin).into_world();
		let parsers = DocParsers::of(&world).clone();
		let upstream = BlobStore::temp();
		for (path, text) in [
			("Card.bsx", "<i>one</i>"),
			("main.bsx", r#"<main><Instance document="./Card"/></main>"#),
		] {
			upstream
				.insert(&FwdPath::new(path).unwrap(), text.to_string())
				.await
				.unwrap();
		}
		let main = fwd_path!("main.bsx");
		let card = fwd_path!("Card.bsx");
		let server = PackageCompiler::new(
			parsers.clone(),
			PackageLoader::local_pds(&upstream),
		);
		let name = server.compile(&upstream, &main).await.unwrap().package.name;
		let local = BlobStore::temp();
		let fork =
			|| BlobStore::new(StoreFork::new(local.clone(), upstream.clone()));
		let open = async |store: BlobStore| {
			LinkedPackage::open(
				PackageLoader::new(
					PackageLoader::local_pds(&store)
						.package_space(name.as_str())
						.unwrap(),
				),
				&name,
				&PackageVariant::Branch(BranchName::MAIN),
			)
			.await
			.unwrap()
		};
		let body = parsers.body(&MediaBytes::new_bsx("<i>two</i>")).unwrap();
		let edited = open(fork())
			.await
			.write_scene(&parsers, &card, &body)
			.await
			.unwrap();

		upstream
			.insert(&card, "<i>three</i>".to_string())
			.await
			.unwrap();
		server.compile(&upstream, &main).await.unwrap();
		let published = open(upstream.clone())
			.await
			.package()
			.scene(&DocPath::from(card.clone()))
			.unwrap()
			.1;
		published.xpect_not_eq(edited.clone());
		PackageCompiler::new(parsers, PackageLoader::local_pds(&fork()))
			.compile(&fork(), &main)
			.await
			.unwrap();
		let tab = open(fork()).await;
		tab.package()
			.scene(&DocPath::from(card.clone()))
			.unwrap()
			.1
			.xpect_eq(edited);
		let edits = tab.edits().unwrap();
		edits.0[&card].source_moved().unwrap().xpect_true();
		edits.0[&card]
			.compiled
			.body_cid()
			.unwrap()
			.xpect_eq(published);
	}

	/// An edit moves what a package meta derives, as a compile would: a page
	/// edited to read the request declares it, with no compile between.
	#[beet_core::test]
	async fn an_edit_moves_the_package_meta() {
		let world = (
			AsyncPlugin,
			DocumentPlugin,
			SceneStorePlugin,
			|app: &mut App| {
				app.register_type::<RequestProps>()
					.register_type::<RequestInstances>()
					.register_type::<RequestInputs>();
			},
		)
			.into_world();
		let parsers = DocParsers::of(&world).clone();
		let store = BlobStore::temp();
		for (path, text) in [
			(
				"Card.bsx",
				r#"<StringField name="title"/><h2>{$prop:title}</h2>"#,
			),
			(
				"page.bsx",
				r#"<Instance document="./Card" props={{title:"Hi"}}/>"#,
			),
			("main.bsx", "<Fragment/>"),
		] {
			store
				.insert(&FwdPath::new(path).unwrap(), text.to_string())
				.await
				.unwrap();
		}
		let name = PackageCompiler::new(
			parsers.clone(),
			PackageLoader::local_pds(&store),
		)
		.compile(&store, &fwd_path!("main.bsx"))
		.await
		.unwrap()
		.package
		.name;
		let open = async || {
			LinkedPackage::open(
				PackageLoader::new(
					PackageLoader::local_pds(&store)
						.package_space(name.as_str())
						.unwrap(),
				),
				&name,
				&PackageVariant::Branch(BranchName::MAIN),
			)
			.await
			.unwrap()
		};
		let inputs = |linked: &LinkedPackage| {
			linked.package().body().try_get::<RequestInputs>().unwrap()
		};
		inputs(&open().await).xpect_none();
		let body = parsers
			.body(&MediaBytes::new_bsx(
				// an editor's body holds its references completed
				r#"<Instance document="Card.bsx" props={{title:"Hi"}} {RequestProps}/>"#,
			))
			.unwrap();
		open()
			.await
			.write_scene(&parsers, &fwd_path!("page.bsx"), &body)
			.await
			.unwrap();
		inputs(&open().await)
			.unwrap()
			.get(&fwd_path!("page.bsx"))
			.unwrap()
			.fields
			.iter()
			.map(|field| field.key.as_str().to_string())
			.collect::<Vec<_>>()
			.xpect_eq(vec!["title".to_string()]);
	}
}
