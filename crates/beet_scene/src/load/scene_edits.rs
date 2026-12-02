//! [`LinkedPackage::write_scene`] and [`LinkedPackage::discard_edit`]: an
//! edited scene written where its package is read from, kept in front of its
//! source until discarded.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

impl LinkedPackage {
	/// Write `body`, the document at `path` as edited, as that document's
	/// scene into the repo this package was read from, which is the store the
	/// runtime writes to: a source launch's compiled form or a browser's local
	/// store. The edit is the user's version, listed in the package record's
	/// [`Edits`] so every later compile keeps it in front of its source until
	/// it is discarded ([`discard_edit`](Self::discard_edit)).
	///
	/// The scene record keeps the meta of the scene the package record shows
	/// at `path`, its [`Provenance`] naming that scene, the one it was edited
	/// from. The package record is repointed as it now stands, every load set
	/// naming the original naming the edit, written only if no other write
	/// moves it between its read and this write. Answers the edited scene's
	/// body cid.
	///
	/// Every runtime reading the package hears the record change as any store
	/// change, and reloads the uses not already showing the edit.
	///
	/// ## Errors
	/// Errors for a release, which is never rewritten, when `path` is no
	/// document of the package, and when another write moves the package
	/// record between its read and this write ([`RecordConflict`]).
	pub async fn write_scene(
		&self,
		path: &FwdPath,
		body: &SceneBody,
	) -> Result<Cid> {
		let mut record = BranchRecordEdit::read(self).await?;
		let shown = record.scene(path)?;
		let pds = self.loader().pds();

		// the scene, keyed by its content
		let bytes = MediaType::Postcard.serialize(body)?;
		let blob = pds
			.upload_blob(bytes::Bytes::from(bytes), MediaType::Postcard)
			.await?;
		let mut scene = pds
			.get::<SceneRecord>(shown.record.uri.rkey())
			.await?
			.ok_or_else(|| {
				bevyhow!("`{}` holds no scene record", shown.record.uri)
			})?
			.value
			.into_body();
		scene.insert(&blob)?;
		scene.insert(&Provenance::new([ProvenanceSource::Record(
			shown.record.clone(),
		)]))?;
		let written = pds
			.put(&Rkeyed::new(
				Rkey::parse(blob.cid.as_str())?,
				SceneRecord::accept(scene)?,
			))
			.await?;

		// listed as an edit, made from the compiled scene where this is the
		// first, and repointed
		let mut edits = record.edits()?;
		edits.0.entry(path.clone()).or_insert_with(|| Edit {
			edited_from: shown.record.clone(),
			compiled: shown.clone(),
		});
		record.repoint(path, SceneRef {
			record: written,
			..shown
		})?;
		record.set_edits(edits)?;
		record.write().await?;
		debug!("`{path}` written as {} in {}", blob.cid, pds.describe());
		blob.cid.xok()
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
				self.body.remove(&Edits::NSID);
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
			PackageCompiler::local_pds(&upstream),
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
				PackageCompiler::local_pds(&store)
					.package_space(name.as_str())
					.unwrap(),
				&name,
				&PackageVariant::Branch(BranchName::MAIN),
				BlobCache::new(BlobStore::temp()),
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
			.write_scene(&fwd_path!("Card.bsx"), &body)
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
			PackageCompiler::local_pds(&upstream),
		);
		let name = server.compile(&upstream, &main).await.unwrap().package.name;
		let local = BlobStore::temp();
		let fork =
			|| BlobStore::new(StoreFork::new(local.clone(), upstream.clone()));
		let open = async |store: BlobStore| {
			LinkedPackage::open(
				PackageCompiler::local_pds(&store)
					.package_space(name.as_str())
					.unwrap(),
				&name,
				&PackageVariant::Branch(BranchName::MAIN),
				BlobCache::new(BlobStore::temp()),
			)
			.await
			.unwrap()
		};
		let body = parsers.body(&MediaBytes::new_bsx("<i>two</i>")).unwrap();
		let edited =
			open(fork()).await.write_scene(&card, &body).await.unwrap();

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
		PackageCompiler::new(parsers, PackageCompiler::local_pds(&fork()))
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
}
