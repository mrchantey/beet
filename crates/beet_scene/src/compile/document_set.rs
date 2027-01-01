//! [`DocumentSet`]: the documents of one compile, each that failed stood in
//! for by its last good version ([`LastCompiled`]) or a page saying why.
use super::*;
use crate::prelude::*;
use alloc::collections::BTreeMap;
use alloc::sync::Arc;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// The documents of one compile, by path: each as it was written, or what
/// stands in for one that failed.
///
/// A failed document only steps down, from as written to its last good version
/// to a page saying why, so whatever refuses one settles.
#[derive(Default, Clone)]
pub(super) struct DocumentSet {
	documents: BTreeMap<FwdPath, Arc<CompiledDocument>>,
	failed: BTreeMap<FwdPath, FailedDocument>,
}

/// Why one document of a [`DocumentSet`] failed, and what stands in for it.
#[derive(Clone)]
struct FailedDocument {
	reason: SmolStr,
	stand_in: StandIn,
	/// Whether what stands in for it is a [`draft`](DocMeta::draft), as the
	/// document written says it is, or its last good version was.
	is_draft: bool,
}

impl DocumentSet {
	/// Add a document that compiled.
	pub fn insert(&mut self, document: Arc<CompiledDocument>) {
		self.documents.insert(document.path.clone(), document);
	}

	/// The document at `path`, or what stands in for it.
	pub fn get(&self, path: &FwdPath) -> Option<&Arc<CompiledDocument>> {
		self.documents.get(path)
	}

	/// Every document, in path order.
	pub fn iter(&self) -> impl Iterator<Item = &Arc<CompiledDocument>> {
		self.documents.values()
	}

	/// Whether the document at `path` failed.
	pub fn is_failed(&self, path: &FwdPath) -> bool {
		self.failed.contains_key(path)
	}

	/// The documents a last good version stands in for.
	pub fn standing(&self) -> Vec<FwdPath> {
		self.failed
			.iter()
			.filter(|(_, failed)| failed.stand_in == StandIn::LastGood)
			.map(|(path, _)| path.clone())
			.collect()
	}

	/// Each failed document, as its package record warns of it.
	pub fn warnings(&self) -> Vec<CompileWarning> {
		self.failed
			.iter()
			.map(|(document, failed)| CompileWarning::FailedDocument {
				document: document.clone(),
				reason: failed.reason.clone(),
				stand_in: failed.stand_in.clone(),
			})
			.collect()
	}

	/// The document at `path` failed for `reason`: its last good version
	/// stands in for it, or a page saying why where there is none, or where it
	/// is what failed or was finished where this, `is_draft`, is not. The
	/// author is told what they wrote, never where beet refused it.
	///
	/// ## Errors
	/// Errors where the package's space does not answer.
	pub async fn fail(
		&mut self,
		last: &LastCompiled<'_>,
		path: &FwdPath,
		reason: &str,
		is_draft: bool,
	) -> Result {
		if self.is_failed(path) {
			return self.set_aside(last, path);
		}
		debug!("`{path}` was refused with: {reason}");
		let reason = SmolStr::new(BevyhowError::unlocated(reason));
		let was_draft = last
			.scene(path)
			.is_some_and(|scene| DraftDocuments::declared(&scene.meta));
		// a last good version that was finished would show a page whose
		// author has since taken it back
		let good = match is_draft && !was_draft {
			true => None,
			false => last.document(path).await?,
		};
		let is_draft = is_draft || was_draft;
		let (document, stand_in) = match (good, last.scene(path)) {
			(Some(document), _) => (document, StandIn::LastGood),
			(None, scene) => {
				(last.refusal(path, &reason, is_draft)?, match scene {
					Some(scene) => StandIn::SetAside {
						scene: scene.clone(),
					},
					None => StandIn::Refusal,
				})
			}
		};
		self.insert(document.into());
		self.failed.insert(path.clone(), FailedDocument {
			reason,
			stand_in,
			is_draft,
		});
		OK
	}

	/// Set aside the last good version standing in for the document at
	/// `path`, a page saying why it failed in its place. Does nothing where
	/// none stands.
	///
	/// ## Errors
	/// Errors where the page does not compile.
	pub fn set_aside(
		&mut self,
		last: &LastCompiled<'_>,
		path: &FwdPath,
	) -> Result {
		if let Some(failed) = self.failed.get_mut(path)
			&& failed.stand_in == StandIn::LastGood
			&& let Some(scene) = last.scene(path)
		{
			failed.stand_in = StandIn::SetAside {
				scene: scene.clone(),
			};
			let refusal =
				last.refusal(path, &failed.reason, failed.is_draft)?;
			self.insert(refusal.into());
		}
		OK
	}
}

/// What a branch last compiled, whose scenes stand in for the documents that
/// fail this time, and what this compile reads documents by.
pub(super) struct LastCompiled<'a> {
	/// What reads a document, holding the types its package declares.
	pub parsers: &'a DocParsers,
	/// The names a reference may take now.
	pub namespace: &'a Namespace,
	/// The package's space, holding every scene its record names.
	pub space: &'a Pds,
	/// The files its package record lists.
	pub files: &'a FileIndex,
	/// What it warned of, a document that failed then among it, `None` where
	/// that does not read: a scene is then not known to be a good version
	/// rather than a page saying why, so none stands in.
	pub warnings: Option<CompileWarnings>,
}

impl LastCompiled<'_> {
	/// The scene the last good version of the document at `path` compiled to.
	fn scene(&self, path: &FwdPath) -> Option<&SceneRef> {
		match self.warnings.as_ref()?.failed_document(path) {
			None | Some((_, StandIn::LastGood)) => self.files.scene(path),
			Some((_, StandIn::SetAside { scene })) => Some(scene),
			Some((_, StandIn::Refusal)) => None,
		}
	}

	/// The last good version of the document at `path` as it compiled, `None`
	/// where there is none, or none this binary and the files beside it can
	/// show.
	///
	/// ## Errors
	/// Errors where the space does not answer.
	async fn document(
		&self,
		path: &FwdPath,
	) -> Result<Option<CompiledDocument>> {
		let Some(scene) = self.scene(path) else {
			return None.xok();
		};
		let (Some(record), Some(blob)) = (
			self.space
				.get_record(&SceneRecord::COLLECTION, &scene.record.rkey())
				.await?,
			self.space.get_blob(&scene.record.body).await?,
		) else {
			return None.xok();
		};
		EntityBodyRecord::try_from(record.value)
			.and_then(|record| {
				CompiledDocument::of_scene(
					self.parsers,
					self.namespace,
					path,
					scene,
					record,
					blob,
				)
			})
			.map_err(|err| {
				warn!("the last good version of `{path}` does not stand: {err}")
			})
			.ok()
			.xok()
	}

	/// The page standing in for the document at `path`, which failed for
	/// `reason`: the refusal where its content would be, so a reader of the
	/// page sees why. It declares no metadata but that it is a draft, since
	/// what else the document says of itself is not known, takes any props and
	/// holds a slot, so whatever makes
	/// an instance of it, or is drawn inside it as a layout, shows the refusal
	/// there rather than failing with it.
	fn refusal(
		&self,
		path: &FwdPath,
		reason: &str,
		is_draft: bool,
	) -> Result<CompiledDocument> {
		let meta = match is_draft {
			true => "+++\n[DocMeta]\ndraft = true\n+++\n\n",
			false => "",
		};
		CompiledDocument::compile(
			self.parsers,
			self.namespace,
			path,
			&MediaBytes::new_string(
				MediaType::Mdx,
				format!(
					"{meta}<AnyField/>\n\n# `{path}` does not compile\n\n\
					 ~~~~text\n{reason}\n~~~~\n\n<slot/>\n"
				),
			),
		)
	}
}

#[cfg(all(test, feature = "bsx"))]
pub(super) mod test {
	use super::super::package_compiler::test::*;
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	/// The package `todos` compiled from `source` with each of `edits` made,
	/// a file with no text removed.
	pub async fn recompile(
		source: &BlobStore,
		edits: &[(&str, Option<&str>)],
	) -> Compiled {
		for (path, text) in edits {
			let path = FwdPath::new(format!("todos/{path}")).unwrap();
			match text {
				Some(text) => source.insert(&path, text.to_string()).await,
				None => source.remove(&path).await,
			}
			.unwrap();
		}
		let report = compile(source).await.unwrap();
		let package =
			package_record(source, report.package_record.uri.rkey().as_str())
				.await;
		Compiled {
			files: files_of(source, &package).await,
			warnings: package
				.body()
				.try_get::<CompileWarnings>()
				.unwrap()
				.unwrap_or_default(),
		}
	}

	/// What one compile left.
	pub struct Compiled {
		files: FileIndex,
		warnings: CompileWarnings,
	}

	impl Compiled {
		/// The scene the document at `path` serves.
		pub fn scene(&self, path: &str) -> SceneKey {
			self.files
				.scene(&FwdPath::new(path).unwrap())
				.unwrap()
				.record
				.clone()
		}

		/// Why the document at `path` failed and what stands in for it.
		pub fn failed(&self, path: &str) -> Option<(SmolStr, StandIn)> {
			self.warnings
				.failed_document(&FwdPath::new(path).unwrap())
				.map(|(reason, stand_in)| (reason.clone(), stand_in.clone()))
		}

		/// What stands in for the document at `path`, which failed.
		pub fn stand_in(&self, path: &str) -> StandIn {
			self.failed(path).unwrap().1
		}

		/// Whether the version set aside of the document at `path` is `scene`.
		pub fn set_aside(&self, path: &str, scene: &SceneKey) -> bool {
			matches!(
				self.stand_in(path),
				StandIn::SetAside { scene: aside } if aside.record == *scene
			)
		}
	}

	/// What no parser reads.
	pub const BROKEN: &str = "<b bx:nope=\"x\"></b>";

	/// A last good version is what it compiled to, so a link of its going
	/// nowhere leaves it standing.
	///
	/// REGRESSION: it was compiled again from its source, and lost for good
	/// where a file it names had moved since.
	#[beet_core::test]
	async fn a_last_good_version_stands_whatever_moves() {
		let source = source(&[
			("todos/main.bsx", "<Entity/>"),
			("todos/note.md", "see [the other](./other.md)"),
			("todos/other.md", "# Other"),
		])
		.await;
		let good = recompile(&source, &[]).await.scene("note.md");
		let moved = recompile(&source, &[
			("note.md", Some("+++\ntitle = [\n+++")),
			("other.md", None),
		])
		.await;
		moved.stand_in("note.md").xpect_eq(StandIn::LastGood);
		moved.scene("note.md").xpect_eq(good.clone());
		// and again, from what stood in
		recompile(&source, &[])
			.await
			.scene("note.md")
			.xpect_eq(good);
	}

	/// One nothing can render, a document it makes an instance of being gone,
	/// is set aside and stands once it returns.
	#[beet_core::test]
	async fn one_missing_an_instance_waits_for_it() {
		const CARD: &str = "<p>card</p>";
		let source = source(&[
			("todos/main.bsx", "<Entity/>"),
			("todos/Page.bsx", r#"<Instance document="Card.bsx"/>"#),
			("todos/Card.bsx", CARD),
		])
		.await;
		let good = recompile(&source, &[]).await.scene("Page.bsx");
		recompile(&source, &[("Page.bsx", Some(BROKEN)), ("Card.bsx", None)])
			.await
			.set_aside("Page.bsx", &good)
			.xpect_true();
		let returned = recompile(&source, &[("Card.bsx", Some(CARD))]).await;
		returned.stand_in("Page.bsx").xpect_eq(StandIn::LastGood);
		returned.scene("Page.bsx").xpect_eq(good);
	}

	/// A draft that fails is a draft still, whether or not it can be read and
	/// whatever it was before, so its production answers neither its source
	/// nor the page saying why it failed.
	#[beet_core::test]
	async fn a_failed_draft_is_one_still() {
		const FINISHED: &str = "<article><p>nine</p></article>";
		const DRAFT: &str =
			"<article {DocMeta{draft:true}}><p>nine</p></article>";
		const UNRESOLVED: &str = r#"<article {DocMeta{draft:true}}><Instance document="Gone.bsx"/></article>"#;
		const UNREAD: &str =
			"<article {DocMeta{draft: true}}><p>nine</article>";
		let is_draft = async |versions: &[&str]| {
			let source = source(&[
				("todos/main.bsx", "<Entity/>"),
				("todos/Plans.bsx", versions[0]),
			])
			.await;
			for version in &versions[1..] {
				recompile(&source, &[]).await;
				let edit = [("Plans.bsx", Some(*version))];
				recompile(&source, &edit).await;
			}
			let compiled = recompile(&source, &[]).await;
			compiled.failed("Plans.bsx").xpect_some();
			let plans = fwd_path!("Plans.bsx");
			DraftDocuments::declared(
				&compiled.files.scene(&plans).unwrap().meta,
			)
		};
		for versions in [
			&[UNRESOLVED][..],
			&[UNREAD],
			&[DRAFT, UNREAD],
			&[FINISHED, UNRESOLVED],
			&[DRAFT, "<article><p>nine</article>"],
		] {
			(versions, is_draft(versions).await).xpect_eq((versions, true));
		}
		for versions in [&[BROKEN][..], &[FINISHED, BROKEN]] {
			(versions, is_draft(versions).await).xpect_eq((versions, false));
		}
	}

	/// The page saying why a document failed takes whatever its instances
	/// pass, so what makes one shows the refusal there.
	///
	/// REGRESSION: it declared no field, so an instance passing any props
	/// failed the package.
	#[beet_core::test]
	async fn a_refusal_takes_any_props() {
		let source = source(&[
			(
				"todos/main.bsx",
				r#"<Instance document="Card.bsx" props={title:"x"}/><Instance document="Card.bsx"/>"#,
			),
			("todos/Card.bsx", BROKEN),
		])
		.await;
		recompile(&source, &[])
			.await
			.stand_in("Card.bsx")
			.xpect_eq(StandIn::Refusal);
	}

	/// Warnings another version of beet wrote stop no compile, though nothing
	/// says which scene is a good version, so none stands in.
	#[beet_core::test]
	async fn warnings_that_do_not_read_stop_no_compile() {
		let source = source(&[
			("todos/main.bsx", "<Entity/>"),
			("todos/note.md", "# Note"),
		])
		.await;
		let report = compile(&source).await.unwrap();
		let rkey = report.package_record.uri.rkey();
		let space = PackageLoader::local_pds(&source)
			.package_space("todos")
			.unwrap();
		let mut body =
			package_record(&source, rkey.as_str()).await.body().clone();
		body.insert_value(
			CompileWarnings::DEF,
			AtprotoValue::from_serde(&"another shape").unwrap(),
		);
		space
			.put_record(
				&PackageRecord::COLLECTION,
				Rkeyed::new(rkey.clone(), AtprotoValue::from(body)),
			)
			.await
			.unwrap();
		recompile(&source, &[("note.md", Some("+++\ntitle = [\n+++"))])
			.await
			.stand_in("note.md")
			.xpect_eq(StandIn::Refusal);
	}
}
