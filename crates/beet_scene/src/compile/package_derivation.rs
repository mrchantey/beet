//! [`PackageDerivation`]: what a package's record says of all its documents
//! together, derived over the ones it takes.
use super::schema_defs::SchemaDefsRead;
use super::*;
use crate::prelude::*;
use alloc::collections::BTreeMap;
use alloc::collections::BTreeSet;
use alloc::sync::Arc;
use beet_core::prelude::*;

/// What the documents of one package are derived together from.
pub(super) struct PackageDerivation<'a> {
	pub compiler: &'a PackageCompiler,
	/// What stands in for a document that fails.
	pub last: LastCompiled<'a>,
	pub source: &'a PackageSource,
	/// The path of the entry, which nothing stands in for.
	pub entry: &'a FwdPath,
	/// What the entry declares.
	pub declarations: &'a EntityBodyRecord,
	pub dependencies: &'a BTreeMap<PackageName, DependencyPackage>,
	/// The shapes the last compile read.
	pub previous_defs: SchemaDefs,
	/// The branch's patches.
	pub patches: BranchPatches,
}

/// One package derived: its documents, each checked beside the others, and
/// what its record says of them all.
pub(super) struct DerivedPackage {
	/// Every document, or what stands in for it, in path order.
	pub documents: Vec<Arc<CompiledDocument>>,
	/// Each document that failed.
	pub failed: Vec<CompileWarning>,
	/// Each file named before it is derived.
	pub missing: MissingDerivedFiles,
	pub patched: PatchedScenes,
	/// The load set of each document.
	pub load_sets: BTreeMap<FwdPath, LoadSet>,
	pub package_meta: EntityBodyRecord,
	/// What the entry declares, every collection's fields and every shape
	/// named filled.
	pub declarations: EntityBodyRecord,
	/// What the patches and the collections raised.
	pub warnings: Vec<CompileWarning>,
}

impl PackageDerivation<'_> {
	/// The package derived over `documents`, no last good version among them
	/// ever why it is refused: where it is, each it is refused with is set
	/// aside, as few as let it stand.
	///
	/// ## Errors
	/// Errors where the package is refused whatever stands in.
	pub async fn settle(
		&self,
		documents: DocumentSet,
	) -> Result<DerivedPackage> {
		let mut taken = documents.clone();
		self.refuse_authors(&mut taken).await?;
		let refused = match self.derive(&taken).await {
			Ok(derived) => return derived.xok(),
			Err(err) => err,
		};
		let standing = taken.standing();
		// one is most often why, and another may be what the package needs
		for path in &standing {
			let aside = BTreeSet::from([path.clone()]);
			if let Ok(derived) = self.derive_without(&documents, &aside).await {
				return derived.xok();
			}
		}
		// several are, so all are set aside, then each let stand that may
		let mut aside = standing.iter().cloned().collect::<BTreeSet<_>>();
		if aside.len() < 2 {
			return Err(refused);
		}
		let Ok(mut derived) = self.derive_without(&documents, &aside).await
		else {
			return Err(refused);
		};
		for path in standing {
			aside.remove(&path);
			match self.derive_without(&documents, &aside).await {
				Ok(next) => derived = next,
				Err(_) => {
					aside.insert(path);
				}
			}
		}
		derived.xok()
	}

	/// The package derived over `documents`, the last good version of none of
	/// `aside` standing.
	async fn derive_without(
		&self,
		documents: &DocumentSet,
		aside: &BTreeSet<FwdPath>,
	) -> Result<DerivedPackage> {
		let mut documents = documents.clone();
		loop {
			self.refuse_authors(&mut documents).await?;
			let standing = documents
				.standing()
				.into_iter()
				.filter(|path| aside.contains(path))
				.collect::<Vec<_>>();
			if standing.is_empty() {
				break;
			}
			// one set aside may be an author, so they are read again
			for path in standing {
				documents.set_aside(&self.last, &path)?;
			}
		}
		self.derive(&documents).await
	}

	/// Fail each of `documents` crediting an author who is no [`Actor`], as
	/// its own failure: a listing, a feed and a page's header each read every
	/// author, so one naming nobody would fail them all.
	///
	/// ## Errors
	/// Errors where the entry credits one, which nothing stands in for.
	async fn refuse_authors(&self, documents: &mut DocumentSet) -> Result {
		loop {
			let mut refused = Vec::new();
			for document in documents.iter() {
				if let Err(err) = self.check_authors(documents, document) {
					refused.push((
						DraftDocuments::declared(
							&document.metadata(self.last.parsers),
						),
						document.path.clone(),
						format!(
							"{}: {err}",
							document.position(&EntityKey::ROOT)
						),
					));
				}
			}
			if refused.is_empty() {
				return OK;
			}
			// one that fails may be an author itself
			for (is_draft, path, reason) in refused {
				if &path == self.entry {
					bevybail!("{reason}");
				}
				documents.fail(&self.last, &path, &reason, is_draft).await?;
			}
		}
	}

	/// Check that each author `document` credits is an [`Actor`] of
	/// `documents` or a dependency's, one kept by a folder's own store or not
	/// derived yet left to whoever reads it.
	fn check_authors(
		&self,
		documents: &DocumentSet,
		document: &CompiledDocument,
	) -> Result {
		let namespace = self.last.namespace;
		let Some(meta) = document.record.try_get::<DocMeta>()? else {
			return OK;
		};
		for author in &meta.authors {
			let author = author.fwd_path()?;
			if namespace.is_kept(&author) || !namespace.exists(&author) {
				continue;
			}
			let is_actor = match namespace.dependency_of(&author) {
				Some((key, name)) => {
					let dependency = &self.dependencies[&key];
					dependency
						.names
						.get(&name)
						.and_then(|file| dependency.package.files().scene(file))
						.is_some_and(|scene| {
							scene.meta.contains_key(Actor::DEF.as_str())
						})
				}
				None => match documents.get(&author) {
					Some(author) => author.record.try_get::<Actor>()?.is_some(),
					None => false,
				},
			};
			if is_actor {
				continue;
			}
			if documents.is_failed(&author) {
				bevybail!(
					"its author `{author}` does not compile, so nothing says \
					 who they are"
				);
			}
			bevybail!(
				"its author `{author}` describes nobody: an actor's document \
				 declares what they are, ie `[Actor]` with `kind = \"person\"`"
			);
		}
		OK
	}

	/// Check `documents` beside each other and derive what the package's
	/// record says of them all, writing nothing.
	async fn derive(&self, documents: &DocumentSet) -> Result<DerivedPackage> {
		let failed = documents.warnings();
		let documents = documents.iter().cloned().collect::<Vec<_>>();
		let parsers = self.last.parsers;
		let types = parsers.types();
		// a file named before it is derived is a warning, as a stale one is
		let missing = MissingDerivedFiles(
			documents
				.iter()
				.filter(|document| !document.missing.is_empty())
				.map(|document| {
					(document.path.clone(), document.missing.clone())
				})
				.collect(),
		);
		let document_paths = documents
			.iter()
			.map(|document| document.path.clone())
			.collect::<Vec<_>>();
		let mut scenes = SceneSet {
			records: documents
				.iter()
				.map(|document| {
					(document.path.clone(), document.record.clone())
				})
				.collect(),
			files: self.source.files.clone(),
			dependency_sets: default(),
			dependencies: default(),
			schema_defs: default(),
		};
		self.compiler
			.dependency_scenes(
				&documents,
				self.last.namespace,
				self.dependencies,
				&mut scenes,
			)
			.await?;
		// every shape named by its def id, read again once patches change
		// what a document names
		scenes.schema_defs = self.schema_defs(&documents, &scenes).await?;
		scenes.check_props(&types.read(), &documents)?;
		scenes.check_cycles()?;

		// the branch's patches laid over the scenes its sources compile to,
		// everything the record derives below derived from them
		let patched = self.patched(&documents)?;
		let mut warnings = patched.warnings.clone();
		if !patched.is_empty() {
			let paths = patched.records.keys().cloned().collect::<Vec<_>>();
			patched.apply_to(&mut scenes);
			scenes.schema_defs = self.schema_defs(&documents, &scenes).await?;
			let mut read = BTreeMap::new();
			for path in scenes.patched_readers(&paths) {
				let body = match patched.bodies.get(&path) {
					Some(body) => body.clone(),
					None => documents
						.iter()
						.find(|document| document.path == path)
						.map(|document| document.body())
						.transpose()?
						.unwrap_or_default(),
				};
				read.insert(path, body);
			}
			warnings.extend(scenes.patch_diagnostics(parsers, &paths, &read)?);
		}
		let load_sets = scenes.load_sets(&document_paths)?;
		let sources = documents
			.iter()
			.filter(|document| patched.records.contains_key(&document.path))
			.map(|document| (document.path.clone(), document.record.clone()))
			.collect();
		let (package_meta, refused) =
			scenes.package_meta(types, &document_paths, sources)?;
		warnings.extend(refused);

		// what the entry declares, filled from what its documents do
		let mut declarations = self.declarations.clone();
		PackageCompiler::gather_typed_tables(
			&scenes,
			self.entry,
			&mut declarations,
		)?;
		if !scenes.schema_defs.0.is_empty() {
			declarations.insert(&scenes.schema_defs)?;
		}
		let collections = PackageCompiler::fill_collection_fields(
			&scenes,
			self.entry,
			&mut declarations,
		)?;
		// each seed's bytes, read once for the check
		let mut seeds = BTreeMap::new();
		for decl in &collections.0 {
			let Some(seed) = &decl.seed else {
				continue;
			};
			let path = seed.resolve(self.entry)?;
			if let Some(blob) = self.source.files.blob(&path) {
				let bytes = self.source.read_file(&path, blob).await?;
				seeds.insert(path, bytes);
			}
		}
		let authorities = PackageCompiler::check_accounts(
			&documents,
			&scenes,
			self.entry,
			&CompileWarnings(failed.clone()),
		)?;
		warnings.extend(
			PackageCompiler::check_collections(
				&documents,
				&collections,
				&scenes,
				self.entry,
				&authorities,
				&seeds,
			)
			.await?,
		);
		DerivedPackage {
			documents,
			failed,
			missing,
			patched,
			load_sets,
			package_meta,
			declarations,
			warnings,
		}
		.xok()
	}

	/// Every shape `scenes` name by its def id.
	async fn schema_defs(
		&self,
		documents: &[Arc<CompiledDocument>],
		scenes: &SceneSet,
	) -> Result<SchemaDefs> {
		SchemaDefsRead {
			parsers: self.last.parsers,
			documents,
			scenes,
			entry: self.entry,
			declarations: self.declarations,
			dependencies: self.dependencies,
			lexicons: &self.compiler.lexicons,
			previous: &self.previous_defs,
		}
		.read()
		.await
	}

	/// The branch's patches laid over `documents`.
	fn patched(
		&self,
		documents: &[Arc<CompiledDocument>],
	) -> Result<PatchedScenes> {
		let mut compiled = BTreeMap::new();
		for document in documents
			.iter()
			.filter(|document| !self.patches.of(&document.path).is_empty())
		{
			compiled.insert(
				document.path.clone(),
				(document.record.clone(), document.body()?),
			);
		}
		// every other document, where a patch enters an instance
		let mut bodies = BTreeMap::new();
		if self.patches.enters_instances() {
			for document in documents
				.iter()
				.filter(|document| !compiled.contains_key(&document.path))
			{
				bodies.insert(document.path.clone(), document.body()?);
			}
		}
		PatchedScenes::resolve(
			self.last.parsers,
			self.last.space,
			&self.patches,
			&compiled,
			&bodies,
		)
	}
}

#[cfg(all(test, feature = "bsx"))]
mod test {
	use super::super::document_set::test::*;
	use super::super::package_compiler::test::*;
	use beet_core::prelude::*;

	/// A document crediting somebody who is no actor is its own failure, by
	/// name, and every other compiles: its last good version stands where its
	/// authors still are.
	///
	/// REGRESSION: it compiled, then failed the feed, the sitemap and the
	/// search index of its whole site.
	#[beet_core::test]
	async fn an_author_who_is_no_actor_fails_its_document() {
		const ADA: &str =
			"+++\ntitle = \"Ada\"\n\n[Actor]\nkind = \"person\"\n+++";
		const POST: &str = "+++\nauthors = [\"actors/ada.md\"]\n+++\n\nsow";
		let source = source(&[
			("todos/main.bsx", "<Entity/>"),
			("todos/actors/ada.md", ADA),
			("todos/actors/tool.md", "# No actor"),
			("todos/post.md", POST),
			("todos/other.md", POST),
		])
		.await;
		let first = recompile(&source, &[]).await;
		first.failed("post.md").xpect_none();
		let good = first.scene("post.md");
		// credits a document describing nobody
		let wrong = recompile(&source, &[(
			"post.md",
			Some("+++\nauthors = [\"actors/tool.md\"]\n+++\n\nreap"),
		)])
		.await;
		let (reason, stand_in) = wrong.failed("post.md").unwrap();
		reason
			.as_str()
			.xpect_starts_with("post.md:1:1: ")
			.xpect_contains("`actors/tool.md` describes nobody");
		stand_in.xpect_eq(StandIn::LastGood);
		wrong.scene("post.md").xpect_eq(good.clone());
		wrong.failed("other.md").xpect_none();
		// where its author is nobody now, neither is its last good version
		// taken, until they are again
		let gone =
			recompile(&source, &[("actors/ada.md", Some("# Ada"))]).await;
		gone.set_aside("post.md", &good).xpect_true();
		gone.failed("other.md").xpect_some();
		let back = recompile(&source, &[("actors/ada.md", Some(ADA))]).await;
		back.stand_in("post.md").xpect_eq(StandIn::LastGood);
		back.failed("other.md").xpect_none();
	}

	/// An author whose own document breaks is who they were, and one that
	/// never compiled fails what credits them by saying so.
	#[beet_core::test]
	async fn an_author_who_does_not_compile() {
		const POST: &str = "+++\nauthors = [\"ada.md\"]\n+++";
		const TORN: &str = "+++\ntitle = [\n+++";
		let files = |ada: &'static str| {
			[
				("todos/main.bsx", "<Entity/>"),
				("todos/ada.md", ada),
				("todos/post.md", POST),
			]
		};
		let known = source(&files("+++\n[Actor]\nkind = \"agent\"\n+++")).await;
		recompile(&known, &[]).await;
		let torn = recompile(&known, &[("ada.md", Some(TORN))]).await;
		torn.stand_in("ada.md").xpect_eq(StandIn::LastGood);
		torn.failed("post.md").xpect_none();
		compile_failed(&files(TORN), "post.md")
			.await
			.xpect_contains("`ada.md` does not compile");
	}

	/// A last good version never fails the package it stands in: one its
	/// other documents have moved on from is set aside, alone, and stands
	/// again once they take it.
	///
	/// REGRESSION: the package was refused.
	#[beet_core::test]
	async fn a_last_good_version_never_fails_its_package() {
		const TITLED: &str =
			r#"<Instance document="Card.bsx" props={title:"x"}/>"#;
		const COUNTED: &str =
			r#"<Instance document="Card.bsx" props={count:1}/>"#;
		let source = source(&[
			("todos/main.bsx", "<Entity/>"),
			("todos/Page.bsx", TITLED),
			(
				"todos/Card.bsx",
				r#"<StringField name="title"/><h2>{$prop:title}</h2>"#,
			),
			("todos/note.md", "# Note"),
			("todos/Loop.bsx", r#"<Instance document="Turn.bsx"/>"#),
			("todos/Turn.bsx", "<p>turn</p>"),
		])
		.await;
		let good = recompile(&source, &[]).await;
		let counted = recompile(&source, &[
			("Page.bsx", Some(COUNTED)),
			("Card.bsx", Some(BROKEN)),
			("note.md", Some("+++\ntitle = [\n+++")),
		])
		.await;
		counted
			.set_aside("Card.bsx", &good.scene("Card.bsx"))
			.xpect_true();
		counted.failed("Page.bsx").xpect_none();
		counted.stand_in("note.md").xpect_eq(StandIn::LastGood);
		// two at once, the second an instance cycle
		let turned = recompile(&source, &[
			("Loop.bsx", Some(BROKEN)),
			("Turn.bsx", Some(r#"<Instance document="Loop.bsx"/>"#)),
		])
		.await;
		turned
			.set_aside("Card.bsx", &good.scene("Card.bsx"))
			.xpect_true();
		turned
			.set_aside("Loop.bsx", &good.scene("Loop.bsx"))
			.xpect_true();
		turned.stand_in("note.md").xpect_eq(StandIn::LastGood);
		let back = recompile(&source, &[
			("Page.bsx", Some(TITLED)),
			("Turn.bsx", Some("<p>turn</p>")),
		])
		.await;
		for path in ["Card.bsx", "Loop.bsx", "note.md"] {
			back.stand_in(path).xpect_eq(StandIn::LastGood);
			back.scene(path).xpect_eq(good.scene(path));
		}
	}

	/// A package its own documents refuse is refused, a last good version
	/// among them or not.
	#[beet_core::test]
	async fn a_package_refused_for_itself_stays_refused() {
		let source = source(&[
			("todos/main.bsx", "<Entity/>"),
			("todos/note.md", "# Note"),
			("todos/Plain.bsx", "<p/>"),
		])
		.await;
		recompile(&source, &[]).await;
		for (path, text) in [
			("todos/note.md", "+++\ntitle = [\n+++"),
			(
				"todos/main.bsx",
				r#"<Instance document="Plain.bsx" props={title:"x"}/>"#,
			),
		] {
			source
				.insert(&FwdPath::new(path).unwrap(), text.to_string())
				.await
				.unwrap();
		}
		compile(&source)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("Plain.bsx declares no field");
	}
}
