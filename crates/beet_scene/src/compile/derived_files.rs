//! [`DerivedFiles`]: the directories a package's derivations claim, as its
//! compile reads them.
use alloc::collections::BTreeSet;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// Each directory the package's derivations claim ([`DerivedDirs`]), with
/// what its manifest lists, `None` until the derivation first runs: what a
/// reference naming no file of the package is checked against.
#[derive(Default)]
pub(super) struct DerivedFiles(Vec<ClaimedDir>);

/// One claim and its listing.
struct ClaimedDir {
	claim: DerivedDir,
	/// What the manifest lists, `None` where there is none yet, or it is no
	/// derived document, which the next derive replaces.
	listed: Option<BTreeSet<FwdPath>>,
}

impl DerivedFiles {
	/// Each of `claims` with its manifest read from `store`.
	pub async fn read(store: &BlobStore, claims: &DerivedDirs) -> Result<Self> {
		let mut read = Vec::new();
		for claim in &claims.0 {
			let listed = match store.exists(&claim.manifest).await? {
				false => None,
				true => match DerivationOutputs::of_document(
					&claim.manifest,
					&store.get(&claim.manifest).await?,
				) {
					Ok(outputs) => Some(outputs.paths().cloned().collect()),
					Err(err) => {
						warn!(
							"`{}` is no derived document, so what `{}` holds is \
							 unchecked until the next derive: {err}",
							claim.manifest, claim.dir
						);
						None
					}
				},
			};
			read.push(ClaimedDir {
				claim: claim.clone(),
				listed,
			});
		}
		Self(read).xok()
	}

	/// Every manifest read and every file it lists, each a file of the
	/// package wherever it exists, whatever the package's ignores say.
	pub fn files(&self) -> Vec<FwdPath> {
		self.0
			.iter()
			.filter_map(|claimed| {
				claimed.listed.as_ref().map(|listed| {
					core::iter::once(claimed.claim.manifest.clone())
						.chain(listed.iter().cloned())
				})
			})
			.flatten()
			.collect()
	}

	/// The part of a namespace's key these claims make: every claim and what
	/// its manifest lists, so a derive that lists another file lowers every
	/// document again.
	pub fn key(&self) -> String {
		let mut key = String::new();
		for claimed in &self.0 {
			key.push_str(&format!(
				"{} {}\n",
				claimed.claim.dir, claimed.claim.manifest
			));
			for path in claimed.listed.iter().flatten() {
				key.push_str(&format!("  {path}\n"));
			}
		}
		key
	}

	/// The file `path`, which `reference` names and no file of the package
	/// is, is in a claimed directory: `None` where no derivation claims it.
	/// A file a manifest lists completes its extension as a file does, and
	/// one no manifest lists yet is taken as written.
	///
	/// ## Errors
	/// Errors where every manifest claiming the directory exists and none
	/// lists it, a typo, where it is ambiguous, and where one not listed yet
	/// leaves off its extension, which nothing can complete.
	pub fn resolve(
		&self,
		reference: &DocPath,
		path: &FwdPath,
	) -> Option<Result<FwdPath>> {
		let claims = self
			.0
			.iter()
			.filter(|claimed| claimed.claim.holds(path))
			.collect::<Vec<_>>();
		if claims.is_empty() {
			return None;
		}
		let listed = claims
			.iter()
			.filter_map(|claimed| claimed.listed.as_ref())
			.flatten();
		match Files::completions_among(listed, path).as_slice() {
			[found] => return Some(found.clone().xok()),
			[] => {}
			many => {
				return Some(Err(bevyhow!(
					"`{reference}` is ambiguous, naming {}: write its extension",
					many.iter()
						.map(|path| format!("`{path}`"))
						.collect::<Vec<_>>()
						.join(" and ")
				)));
			}
		}
		let dirs = claims
			.iter()
			.map(|claimed| format!("`{}`", claimed.claim.dir))
			.collect::<Vec<_>>()
			.join(" and ");
		if claims.iter().all(|claimed| claimed.listed.is_some()) {
			return Some(Err(bevyhow!(
				"`{reference}` names no file the derivation into {dirs} made"
			)));
		}
		if path.as_smol_path().extension().is_none() {
			return Some(Err(bevyhow!(
				"`{reference}` names a file the derivation into {dirs} has not \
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

	/// A derivation's stand-in: it claims `dir`, its manifest
	/// `<dir>/manifest.json`, and reads `src` as it derives.
	#[derive(Debug, Default, Clone, PartialEq, Component, Reflect)]
	#[reflect(Component, Default, ClaimsDerivedDir)]
	struct Draws {
		dir: FwdPath,
		#[reflect(default)]
		src: Option<DocPath>,
	}

	impl ClaimsDerivedDir for Draws {
		fn derived_dir(&self) -> Result<DerivedDir> {
			DerivedDir::new(self.dir.clone(), self.dir.join(&MANIFEST_NAME))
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

	/// An entry claiming `out`, ignored as a bucket synced directory is, and
	/// a page naming `src` in it.
	fn entry(src: &str) -> String {
		format!(
			r#"<PackageIgnore paths={{["out/"]}}/>
<Draws dir="out"/>
<img {{Picture{{src:"{src}"}}}}/>"#
		)
	}

	/// Compile `files`' `todos` package, answering its package record.
	async fn compile(files: &[(&str, &str)]) -> Result<PackageRecord> {
		let source = source(files).await;
		compiler(&source)
			.compile(&source, &fwd_path!("todos/main.bsx"))
			.await?;
		PackageLoader::local_pds(&source)
			.package_space("todos")?
			.get::<PackageRecord>(&Rkey::parse("todos:main")?)
			.await?
			.ok_or_else(|| bevyhow!("no package record"))?
			.value
			.xok()
	}

	/// Each document's files not made yet, by path.
	fn missing(record: &PackageRecord) -> Vec<(String, String)> {
		record
			.body()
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
			.body()
			.get::<DerivedDirs>()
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

	/// What the manifest lists is a file of the package however the ignores
	/// leave its directory out, a reference to one checked, its extension
	/// completed.
	#[beet_core::test]
	async fn checks_a_reference_once_derived() {
		let record = compile(&[
			("todos/main.bsx", &entry("out/logo")),
			("todos/out/manifest.json", &manifest(&["out/logo.svg"])),
			("todos/out/logo.svg", "<svg/>"),
			("todos/out/stray.svg", "<svg/>"),
		])
		.await
		.unwrap();
		missing(&record).xpect_empty();
		record
			.body()
			.get::<Files>()
			.unwrap()
			.0
			.into_keys()
			.map(|path| path.to_string())
			.filter(|path| path.starts_with("out/"))
			.collect::<Vec<_>>()
			.xpect_eq(vec![
				"out/logo.svg".to_string(),
				"out/manifest.json".to_string(),
			]);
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
				r#"<Draws dir="out" src="scripts/draw.js"/><p/>"#,
			),
			("todos/scripts/draw.js", "draw"),
		])
		.await
		.unwrap();
		let script = record.body().get::<Files>().unwrap().0
			[&fwd_path!("scripts/draw.js")]
			.cid
			.clone();
		record.body().get::<LoadSets>().unwrap().0[&fwd_path!("main.bsx")]
			.blobs
			.contains(&script)
			.xpect_false();
	}

	/// A dependency's derived file is reached through its export by the
	/// prefix it is named by, before its derive as a warning and after as any
	/// file.
	#[beet_core::test]
	async fn reaches_a_dependencys_derived_file() {
		let widgets = r#"<Package name="widgets" version="0.2.0">
	<Export path="icons/"/>
</Package>
<PackageIgnore paths={["icons/"]}/>
<Draws dir="icons"/>"#;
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
		// a name its exports give no claimed directory is refused as before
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
