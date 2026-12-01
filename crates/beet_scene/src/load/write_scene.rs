//! [`LinkedPackage::write_scene`]: an edited scene written where its package
//! is read from.
use crate::prelude::*;
use beet_core::prelude::*;

impl LinkedPackage {
	/// Write `body`, the document at `path` as edited, as that document's
	/// scene into the repo this package was read from, which is the store the
	/// runtime writes to: a source launch's compiled form, where the next
	/// compile replaces it, or a browser's local store, where it shadows the
	/// published original until discarded. The scene record keeps the meta of
	/// the scene the package record shows at `path`, its [`Provenance`]
	/// naming that scene, the one it was edited from, and the package record
	/// of the branch is repointed as it now stands, every load set naming the original naming the edit, written
	/// only if no other write moves it between its read and this write.
	/// Answers the edited scene's body cid.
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
		let package = self.package();
		let name = &package.package().name;
		if !matches!(package.variant(), PackageVariant::Branch(_)) {
			bevybail!(
				"`{}` is a release, which is never rewritten: edit its branch",
				package.record().uri
			);
		}
		let pds = self.loader().pds();
		// the package record as it now stands, an earlier edit's write in it,
		// and the scene it shows at `path`, the one this edit was made from
		let rkey = package.variant().rkey(name);
		let record = pds
			.get::<PackageRecord>(&rkey)
			.await?
			.ok_or_else(|| bevyhow!("`{}` is gone", package.record().uri))?;
		let read = record.cid.clone();
		let mut record_body = record.value.into_body();
		let mut scenes = record_body.get::<Scenes>()?;
		let shown = scenes
			.0
			.get(path)
			.ok_or_else(|| bevyhow!("`{path}` is no document of `{name}`"))?
			.record
			.clone();

		// the scene, keyed by its content
		let bytes = MediaType::Postcard.serialize(body)?;
		let blob = pds
			.upload_blob(bytes::Bytes::from(bytes), MediaType::Postcard)
			.await?;
		let mut scene = pds
			.get::<SceneRecord>(shown.uri.rkey())
			.await?
			.ok_or_else(|| bevyhow!("`{}` holds no scene record", shown.uri))?
			.value
			.into_body();
		scene.insert(&blob)?;
		scene.insert(&Provenance::new([ProvenanceSource::Record(
			shown.clone(),
		)]))?;
		let written = pds
			.put(&Rkeyed::new(
				Rkey::parse(blob.cid.as_str())?,
				SceneRecord::accept(scene)?,
			))
			.await?;

		// repointed, if nothing moves the record before this write
		let shown_cid = Cid::parse(shown.uri.rkey().as_str())?;
		if let Some(scene) = scenes.0.get_mut(path) {
			scene.record = written;
		}
		let mut load_sets =
			record_body.try_get::<LoadSets>()?.unwrap_or_default();
		for set in load_sets.0.values_mut() {
			for cid in set.scenes.iter_mut().filter(|cid| **cid == shown_cid) {
				*cid = blob.cid.clone();
			}
		}
		record_body.insert(&scenes)?;
		record_body.insert(&load_sets)?;
		pds.put_if(
			&Rkeyed::new(rkey, PackageRecord::accept(record_body)?),
			Precondition::Matches(read),
		)
		.await?;
		debug!("`{path}` written as {} in {}", blob.cid, pds.describe());
		blob.cid.xok()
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
}
