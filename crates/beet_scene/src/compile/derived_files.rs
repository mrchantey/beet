//! [`DerivedFiles`]: the output folders a package's derivations declare, as its
//! compile reads them.
use super::GitIgnore;
use alloc::collections::BTreeSet;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// Each output folder the package's derivations declare ([`DerivedFolders`]),
/// with what its manifest lists, `None` until the derivation first runs, and
/// the entry's own ignore patterns: what a reference naming no file of the
/// package is checked against.
#[derive(Default)]
pub(super) struct DerivedFiles {
	outputs: Vec<ListedFolder>,
	/// The entry's own [`PackageIgnore::paths`], which leave an output out of
	/// the package where the workspace's `.gitignore` never does.
	left_out: GitIgnore,
}

/// One output folder and what its manifest lists.
struct ListedFolder {
	output: DerivedFolder,
	/// What the manifest lists, `None` where there is none yet, or it is no
	/// derived document, which the next derive replaces.
	listed: Option<BTreeSet<FwdPath>>,
}

impl DerivedFiles {
	/// Each of `outputs` with its manifest read from `store`, `left_out` the
	/// entry's own ignore patterns.
	pub async fn read(
		store: &BlobStore,
		outputs: &DerivedFolders,
		left_out: GitIgnore,
	) -> Result<Self> {
		let mut read = Vec::new();
		for output in &outputs.0 {
			let listed = match store.try_get(&output.manifest).await? {
				None => None,
				Some(bytes) => match DerivationOutputs::of_document(
					&output.manifest,
					&bytes,
				) {
					Ok(outputs) => Some(outputs.paths().cloned().collect()),
					Err(err) => {
						warn!(
							"`{}` is no derived document, so what `{}` holds is \
							 unchecked until the next derive: {err}",
							output.manifest, output.folder
						);
						None
					}
				},
			};
			read.push(ListedFolder {
				output: output.clone(),
				listed,
			});
		}
		Self {
			outputs: read,
			left_out,
		}
		.xok()
	}

	/// Every manifest read and every file it lists, each a file of the
	/// package wherever it exists, however the workspace's `.gitignore` leaves
	/// it out, and none the entry's own patterns leave out.
	pub fn files(&self) -> Vec<FwdPath> {
		self.outputs
			.iter()
			.filter_map(|listed_folder| {
				listed_folder.listed.as_ref().map(|listed| {
					core::iter::once(listed_folder.output.manifest.clone())
						.chain(listed.iter().cloned())
				})
			})
			.flatten()
			.filter(|path| !self.left_out.excludes(path))
			.collect()
	}

	/// The file `path`, which `reference` names and no file of the package
	/// is, is in an output folder: `None` where no derivation writes there. A
	/// file a manifest lists completes its extension as a file does, and one
	/// no manifest lists yet is taken as written.
	///
	/// ## Errors
	/// Errors where the entry's own patterns leave the file out of the
	/// package, where every manifest of an output folder holding it exists and
	/// none lists it, a typo, where it is ambiguous, and where one not listed
	/// yet leaves off its extension, which nothing can complete.
	pub fn resolve(
		&self,
		reference: &DocPath,
		path: &FwdPath,
	) -> Option<Result<FwdPath>> {
		let holding = self
			.outputs
			.iter()
			.filter(|listed_folder| listed_folder.output.holds(path))
			.collect::<Vec<_>>();
		if holding.is_empty() {
			return None;
		}
		let mut found = holding
			.iter()
			.filter_map(|listed_folder| listed_folder.listed.as_ref())
			.flat_map(|listed| {
				FileIndex::completions_among(listed.range(path.clone()..), path)
			})
			.collect::<Vec<_>>();
		found.sort();
		found.dedup();
		let resolved = match found.as_slice() {
			[found] => found.clone(),
			[] => path.clone(),
			many => {
				return Some(Err(bevyhow!(
					"`{reference}` is ambiguous, naming {}: write its extension",
					many.iter()
						.map(|path| format!("`{path}`"))
						.collect::<Vec<_>>()
						.join(" and ")
				)));
			}
		};
		if self.left_out.excludes(&resolved) {
			return Some(Err(bevyhow!(
				"`{reference}` names `{resolved}`, a derived file the package \
				 leaves out: its `PackageIgnore` paths exclude it"
			)));
		}
		if &resolved != path
			|| holding.iter().any(|listed_folder| {
				listed_folder
					.listed
					.as_ref()
					.is_some_and(|listed| listed.contains(path))
			}) {
			return Some(resolved.xok());
		}
		let folders = holding
			.iter()
			.map(|listed_folder| format!("`{}`", listed_folder.output.folder))
			.collect::<Vec<_>>()
			.join(" and ");
		if holding
			.iter()
			.all(|listed_folder| listed_folder.listed.is_some())
		{
			return Some(Err(bevyhow!(
				"`{reference}` names no file the derivation into {folders} made"
			)));
		}
		if path.as_smol_path().extension().is_none() {
			return Some(Err(bevyhow!(
				"`{reference}` names a file the derivation into {folders} has not \
				 made yet, so it writes its extension"
			)));
		}
		Some(path.clone().xok())
	}
}

#[cfg(all(test, feature = "bsx", feature = "json"))]
mod test {
	use super::super::package_compiler::test::source;
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	/// A derivation's stand-in: `folder` is its output folder, its manifest
	/// `<folder>/manifest.json`, and reads `src` as it derives.
	#[derive(Debug, Default, Clone, PartialEq, Component, Reflect)]
	#[reflect(Component, Default, DerivedOutput)]
	struct Draws {
		folder: FwdPath,
		#[reflect(default)]
		src: Option<DocPath>,
	}

	impl DerivedOutput for Draws {
		fn derived_folder(&self) -> Result<DerivedFolder> {
			DerivedFolder::new(
				self.folder.clone(),
				self.folder.join(&MANIFEST_NAME),
			)
		}
	}

	/// A file a page shows, its reference checked at compile.
	#[derive(Debug, Clone, PartialEq, Component, Reflect)]
	#[reflect(Component)]
	struct Picture {
		src: DocPath,
	}

	const MANIFEST_NAME: FwdPath = fwd_path!("manifest.json");

	/// A compiler reading the test's types, over `source`'s own PDS.
	fn compiler(source: &BlobStore) -> PackageCompiler {
		let world = ScenePlugin.into_world();
		{
			let mut registry = world.resource::<AppTypeRegistry>().write();
			registry.register::<Draws>();
			registry.register::<Picture>();
		}
		PackageCompiler::new(
			DocParsers::of(&world),
			PackageLoader::local_pds(source),
		)
	}

	/// The manifest a derivation writes, listing `outputs`.
	fn manifest(outputs: &[&str]) -> String {
		let outputs = DerivationOutputs(
			outputs
				.iter()
				.map(|path| DerivationOutput {
					path: FwdPath::new(*path).unwrap(),
					cid: Cid::raw(path.as_bytes()),
				})
				.collect(),
		);
		let body = EntityBody::default()
			.with_typed(&Provenance::new([]))
			.unwrap()
			.with_typed(&outputs)
			.unwrap();
		String::from_utf8(MediaType::Json.serialize(&body).unwrap()).unwrap()
	}

	/// An entry whose output folder is `out`, and a page naming `src` in it.
	fn entry(src: &str) -> String { entry_leaving_out("", src) }

	/// [`entry`] whose own `PackageIgnore` paths are `paths`.
	fn entry_leaving_out(paths: &str, src: &str) -> String {
		format!(
			r#"<PackageIgnore paths=[{paths}]/>
<Draws folder="out"/>
<img {{Picture{{src:"{src}"}}}}/>"#
		)
	}

	/// Compile `files`' `todos` package, answering its package record and
	/// its tree.
	async fn compile(files: &[(&str, &str)]) -> Result<TreeRecord> {
		let source = source(files).await;
		compiler(&source)
			.compile(&source, &fwd_path!("todos/main.bsx"))
			.await?;
		compiled(&source, "todos").await
	}

	/// The package record `name` compiled into its space of `source`, and
	/// its tree.
	async fn compiled(source: &BlobStore, name: &str) -> Result<TreeRecord> {
		FolderStore::new(PackageLoader::local_pds(source).package_space(name)?)
			.read(
				&PackageRecord::COLLECTION,
				&Rkey::parse(&format!("{name}:main"))?,
			)
			.await?
			.ok_or_else(|| bevyhow!("no package record"))
	}

	/// Each document's files not made yet, by path.
	fn missing(record: &TreeRecord) -> Vec<(String, String)> {
		record
			.body
			.try_get::<MissingDerivedFiles>()
			.unwrap()
			.unwrap_or_default()
			.0
			.into_iter()
			.flat_map(|(document, files)| {
				files
					.into_iter()
					.map(move |file| (document.to_string(), file.to_string()))
			})
			.collect()
	}

	#[beet_core::test]
	async fn compiles_before_its_first_derive() {
		let record = compile(&[("todos/main.bsx", &entry("out/logo.svg"))])
			.await
			.unwrap();
		missing(&record).xpect_eq(vec![(
			"main.bsx".to_string(),
			"out/logo.svg".to_string(),
		)]);
		record
			.body
			.get::<DerivedFolders>()
			.unwrap()
			.0
			.into_iter()
			.next()
			.unwrap()
			.manifest
			.xpect_eq(fwd_path!("out/manifest.json"));
	}

	/// A file nothing has listed yet is named whole, since nothing can
	/// complete its extension.
	#[beet_core::test]
	async fn refuses_an_unmade_file_without_its_extension() {
		compile(&[("todos/main.bsx", &entry("out/logo"))])
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("has not made yet, so it writes its extension");
	}

	/// A reference to a file the manifest lists is checked, its extension
	/// completed.
	#[beet_core::test]
	async fn checks_a_reference_once_derived() {
		compile(&[
			("todos/main.bsx", &entry("out/logo")),
			("todos/out/manifest.json", &manifest(&["out/logo.svg"])),
			("todos/out/logo.svg", "<svg/>"),
		])
		.await
		.unwrap()
		.xmap(|record| missing(&record))
		.xpect_empty();
	}

	/// The files of `record`'s package under `out/`.
	fn outputs(record: &TreeRecord) -> Vec<String> {
		record
			.tree
			.files
			.paths()
			.map(|path| path.to_string())
			.filter(|path| path.starts_with("out/"))
			.collect()
	}

	/// What the manifest lists is a file of the package however the
	/// workspace's `.gitignore` leaves its folder out, since that says what
	/// is committed, and nothing else beneath it is.
	#[cfg(all(feature = "std", not(target_arch = "wasm32")))]
	#[beet_core::test]
	async fn lists_an_output_the_workspace_ignores() {
		let dir = TempDir::new_ws().unwrap();
		let package = dir.join("site");
		fs_ext::write(dir.join(".gitignore"), "site/out/\n").unwrap();
		let ignore_file =
			dir.join(".gitignore").into_ws_path().unwrap().to_string();
		for (path, text) in [
			(
				"main.bsx".to_string(),
				format!(
					r#"<PackageIgnore gitignore="{ignore_file}"/><Draws folder="out"/>"#
				),
			),
			("out/manifest.json".into(), manifest(&["out/logo.svg"])),
			("out/logo.svg".into(), "<svg/>".into()),
			("out/stray.svg".into(), "<svg/>".into()),
		] {
			fs_ext::write(package.join(path), text).unwrap();
		}
		let store = BlobStore::new(FsStore::new(package));
		compiler(&store)
			.compile(&store, &fwd_path!("main.bsx"))
			.await
			.unwrap();
		compiled(&store, "site")
			.await
			.unwrap()
			.xmap(|record| outputs(&record))
			.xpect_eq(vec![
				"out/logo.svg".to_string(),
				"out/manifest.json".to_string(),
			]);
	}

	/// The entry's own `PackageIgnore` paths say what the package holds, so an
	/// output they leave out is no file of it, and a reference to one is
	/// refused, before the first derive and after.
	#[beet_core::test]
	async fn leaves_out_what_the_entry_excludes() {
		let derived = manifest(&["out/logo.svg", "out/secret.svg"]);
		let files = |src: &str| {
			vec![
				(
					"todos/main.bsx".to_string(),
					entry_leaving_out(r#""out/secret.svg""#, src),
				),
				("todos/out/manifest.json".to_string(), derived.clone()),
				("todos/out/logo.svg".to_string(), "<svg/>".to_string()),
				("todos/out/secret.svg".to_string(), "<svg/>".to_string()),
			]
		};
		let compile_files = async |files: Vec<(String, String)>| {
			let files = files
				.iter()
				.map(|(path, text)| (path.as_str(), text.as_str()))
				.collect::<Vec<_>>();
			compile(&files).await
		};
		compile_files(files("out/logo.svg"))
			.await
			.unwrap()
			.xmap(|record| outputs(&record))
			.xpect_eq(vec![
				"out/logo.svg".to_string(),
				"out/manifest.json".to_string(),
			]);
		compile_files(files("out/secret.svg"))
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("a derived file the package leaves out");
		// before the first derive too
		compile(&[(
			"todos/main.bsx",
			&entry_leaving_out(r#""out/secret.svg""#, "out/secret.svg"),
		)])
		.await
		.unwrap_err()
		.to_string()
		.xpect_contains("a derived file the package leaves out");
	}

	#[beet_core::test]
	async fn refuses_a_typo_once_derived() {
		compile(&[
			("todos/main.bsx", &entry("out/logos.svg")),
			("todos/out/manifest.json", &manifest(&["out/logo.svg"])),
			("todos/out/logo.svg", "<svg/>"),
		])
		.await
		.unwrap_err()
		.to_string()
		.xpect_contains(
			"`out/logos.svg` names no file the derivation into `out` made",
		);
	}

	/// A listed file deleted since is a warning until the next derive.
	#[beet_core::test]
	async fn warns_of_a_listed_file_gone() {
		let record = compile(&[
			("todos/main.bsx", &entry("out/logo.svg")),
			("todos/out/manifest.json", &manifest(&["out/logo.svg"])),
		])
		.await
		.unwrap();
		missing(&record).xpect_eq(vec![(
			"main.bsx".to_string(),
			"out/logo.svg".to_string(),
		)]);
	}

	/// A derivation reads its sources as it derives, so they load with no
	/// document.
	#[beet_core::test]
	async fn leaves_its_sources_out_of_the_load_set() {
		let record = compile(&[
			(
				"todos/main.bsx",
				r#"<Draws folder="out" src="scripts/draw.js"/><p/>"#,
			),
			("todos/scripts/draw.js", "draw"),
		])
		.await
		.unwrap();
		let files = &record.tree.files;
		let script = &files.blob(&fwd_path!("scripts/draw.js")).unwrap().cid;
		files
			.load_set(&fwd_path!("main.bsx"))
			.unwrap()
			.blobs
			.contains(script)
			.xpect_false();
	}

	/// A page naming another package's draft is told it is one, however it
	/// names it, and every other document of that package is named as ever.
	#[beet_core::test]
	async fn refuses_a_dependencys_draft() {
		let compiled = async |named: &str, import: &str| {
			compile(&[
				(
					"todos/main.bsx",
					&format!(
						r#"<Package name="todos" version="0.1.0"><Dependency path="../widgets"/>{import}</Package><Instance document="{named}"/>"#
					),
				),
				(
					"widgets/main.bsx",
					r#"<Package name="widgets" version="0.2.0"><Export path="cards/"/></Package>"#,
				),
				(
					"widgets/cards/Next.bsx",
					"<article {DocMeta{draft:true}}><p>nine plans</p></article>",
				),
				("widgets/cards/Card.bsx", "<p>a card</p>"),
			])
			.await
		};
		compiled("widgets/cards/Card.bsx", "").await.unwrap();
		for (named, import) in [
			("widgets/cards/Next.bsx", ""),
			("widgets/cards/Next", ""),
			("cards/Next", r#"<Import name="." from="widgets"/>"#),
		] {
			compiled(named, import)
				.await
				.unwrap_err()
				.to_string()
				.xpect_contains(&format!("`{named}` is a draft of `widgets`"));
		}
	}

	/// A dependency's derived file is reached through its export by the
	/// prefix it is named by, before its derive as a warning and after as any
	/// file.
	#[beet_core::test]
	async fn reaches_a_dependencys_derived_file() {
		let widgets = r#"<Package name="widgets" version="0.2.0">
	<Export path="icons/"/>
</Package>
<Draws folder="icons"/>"#;
		let todos = r#"<Package name="todos" version="0.1.0"><Dependency path="../widgets"/></Package>
<img {Picture{src:"widgets/icons/star.svg"}}/>"#;
		let record = compile(&[
			("todos/main.bsx", todos),
			("widgets/main.bsx", widgets),
		])
		.await
		.unwrap();
		missing(&record).xpect_eq(vec![(
			"main.bsx".to_string(),
			"widgets/icons/star.svg".to_string(),
		)]);
		let record = compile(&[
			("todos/main.bsx", todos),
			("widgets/main.bsx", widgets),
			(
				"widgets/icons/manifest.json",
				&manifest(&["icons/star.svg"]),
			),
			("widgets/icons/star.svg", "<svg/>"),
		])
		.await
		.unwrap();
		missing(&record).xpect_empty();
		// a name its exports give no output folder is refused as before
		compile(&[
			(
				"todos/main.bsx",
				r#"<Package name="todos" version="0.1.0"><Dependency path="../widgets"/></Package>
<img {Picture{src:"widgets/other/star.svg"}}/>"#,
			),
			("widgets/main.bsx", widgets),
		])
		.await
		.unwrap_err()
		.to_string()
		.xpect_contains("names nothing `widgets` exports");
	}
}
