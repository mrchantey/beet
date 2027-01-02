//! [`FormerPackage`]: what a source directory still keeps under a name its
//! package no longer has.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// A name no entry of a source directory has any more, and what is saved
/// under it: an edit and a record are their package's, found by its name, so
/// one named otherwise starts with neither and shows them again once named
/// back.
///
/// Which name became which is never guessed, so a [`PackageCompiler`] starting
/// a package that holds nothing tells its author of each.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormerPackage {
	/// The name.
	pub name: PackageName,
	/// How many edits it keeps.
	pub edits: usize,
	/// How many records it keeps, ie the rows of its collections.
	pub records: usize,
}

impl FormerPackage {
	/// Tell the author of the package `report` compiled, which starts under
	/// its name, [what](Self::of) the folder keeps under others, answering it.
	/// One that does not read is told too, and stops no compile.
	pub(super) async fn tell(
		pds: &Pds,
		root: &BlobStore,
		entry: &FwdPath,
		report: &CompileReport,
	) -> Vec<Self> {
		let former =
			Self::of(pds, root, entry, report)
				.await
				.unwrap_or_else(|err| {
					warn!(
						"what a folder keeps under other names did not read: {err}"
					);
					Vec::new()
				});
		if !former.is_empty() {
			warn!("{}", Self::notice(&report.package.name, &former));
		}
		former
	}

	/// Each name that keeps something in `pds`, the compiled form of the
	/// source directory `root`, and which none of its entries has, where the
	/// package `report` compiled from `entry` keeps nothing under its own.
	/// None of an account's repo, whose other packages are its own affair.
	///
	/// ## Errors
	/// Errors when the repo or the directory does not answer.
	async fn of(
		pds: &Pds,
		root: &BlobStore,
		entry: &FwdPath,
		report: &CompileReport,
	) -> Result<Vec<Self>> {
		if pds.did().as_str() != LinkedRepo::LOCAL_DID {
			return Vec::new().xok();
		}
		let mut named = CompiledEntries::others(root, entry).await?;
		report.push_names(&mut named);
		let mut former = Vec::new();
		for name in pds.packages().await? {
			let name = PackageName::parse(name.as_str())?;
			if !named.contains(&name) {
				former.extend(Self::read(pds, name).await?);
			}
		}
		// asked last, as most directories keep no other name
		if !former.is_empty()
			&& Self::read(pds, report.package.name.clone())
				.await?
				.is_some()
		{
			former.clear();
		}
		former.xok()
	}

	/// What `name` keeps in `pds`, `None` where that is nothing. A space holds
	/// what a runtime writes by itself too, so a record counts where it is a
	/// row of a collection the package declared as it last compiled.
	async fn read(pds: &Pds, name: PackageName) -> Result<Option<Self>> {
		let space = pds.package_space(name.as_str())?;
		let mut declared = HashSet::<Nsid>::default();
		for package in space.list::<PackageRecord>().await? {
			let collections = package.value.body().try_get::<Collections>()?;
			declared.extend(
				collections
					.unwrap_or_default()
					.0
					.into_iter()
					.map(|decl| decl.name),
			);
		}
		let (mut edits, mut records) = (0, 0);
		for found in space.list_refs().await? {
			match found.uri.collection() {
				kind if kind == &PatchRecord::COLLECTION => edits += 1,
				kind if declared.contains(kind) => records += 1,
				_ => {}
			}
		}
		(edits + records > 0)
			.then_some(Self {
				name,
				edits,
				records,
			})
			.xok()
	}

	/// What the author of `package`, which starts with nothing saved, is told
	/// of each of `former`.
	fn notice(package: &PackageName, former: &[Self]) -> String {
		let kept = former
			.iter()
			.map(Self::to_string)
			.collect::<Vec<_>>()
			.join(", ");
		let back = match former {
			[only] => format!("name it `{}` again", only.name),
			_ => "name it as it was".to_string(),
		};
		format!(
			"the package `{package}` starts with nothing saved, where its folder keeps {kept}: if it was renamed, {back} to have them back"
		)
	}
}

/// `3 edits and 1 record under `garden``.
impl core::fmt::Display for FormerPackage {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		let counted = [(self.edits, "edit"), (self.records, "record")]
			.into_iter()
			.filter(|(count, _)| *count > 0)
			.map(|(count, kind)| match count {
				1 => format!("1 {kind}"),
				_ => format!("{count} {kind}s"),
			})
			.collect::<Vec<_>>()
			.join(" and ");
		write!(f, "{counted} under `{}`", self.name)
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	const BEDS: &str = r#"<Collection name="com.example.bed" owner="package" key="tid"><StringField name="crop"/></Collection>"#;

	/// A source directory in memory, and what compiles it.
	struct Folder {
		/// What each package compiled declares.
		collections: &'static str,
		source: BlobStore,
		pds: Pds,
		compiler: PackageCompiler,
	}

	impl Folder {
		/// Compile what comes next as another process would, which starts.
		fn restart(&mut self) {
			self.compiler = PackageCompiler::new(
				DocParsers::of(&ScenePlugin::world()),
				self.pds.clone(),
			);
		}

		async fn new(collections: &'static str) -> Self {
			let source = BlobStore::temp();
			let pds = PackageLoader::local_pds(&source);
			let world = ScenePlugin::world();
			Self {
				collections,
				compiler: PackageCompiler::new(
					DocParsers::of(&world),
					pds.clone(),
				),
				source,
				pds,
			}
		}

		/// Compile `entry`, a page of the package `name`, answering the names
		/// its author is told of.
		async fn compile(&self, entry: &str, name: &str) -> Vec<FormerPackage> {
			let entry = FwdPath::new(entry).unwrap();
			let collections = self.collections;
			let text =
				format!(r#"<Package name="{name}"/>{collections}<p>Beans</p>"#);
			self.source.insert(&entry, text).await.unwrap();
			self.compiler
				.compile(&self.source, &entry)
				.await
				.unwrap()
				.former
		}

		/// Save an edit of the page `main.bsx` of the package `name`.
		async fn edit(&self, name: &str) {
			let edit = PatchRecord::parse(
				"main.bsx#0/p.0/#text.0/org.beet.core#value",
				PatchOp::Set(Value::str("Peas")),
			)
			.unwrap();
			self.pds
				.package_space(name)
				.unwrap()
				.put(&Rkeyed::new(edit.rkey(), edit))
				.await
				.unwrap();
		}

		/// Save a row of [`BEDS`] for the package `name`.
		async fn row(&self, name: &str, rkey: &str) {
			self.record(name, nsid!("com.example.bed"), rkey).await;
		}

		/// Write a record of `collection` in the space of the package `name`.
		async fn record(&self, name: &str, collection: Nsid, rkey: &str) {
			self.pds
				.package_space(name)
				.unwrap()
				.put_record(
					&collection,
					Rkeyed::new(
						Rkey::parse(rkey).unwrap(),
						AtprotoValue::try_from(value!({ "crop": "Beans" }))
							.unwrap(),
					),
				)
				.await
				.unwrap();
		}
	}

	fn former(name: &str, edits: usize, records: usize) -> FormerPackage {
		FormerPackage {
			name: PackageName::parse(name).unwrap(),
			edits,
			records,
		}
	}

	#[beet_core::test]
	async fn a_renamed_package_is_told_what_it_left() {
		let mut folder = Folder::new(BEDS).await;
		folder.compile("main.bsx", "garden").await.xpect_empty();
		// nothing was saved, so nothing is left, whatever a runtime wrote
		let reading = nsid!("org.beet.net.takedownReading");
		folder.record("garden", reading.clone(), "self").await;
		folder.compile("main.bsx", "orchard").await.xpect_empty();
		folder.compile("main.bsx", "garden").await.xpect_empty();
		folder.edit("garden").await;
		folder.row("garden", "one").await;
		folder.row("garden", "two").await;
		folder.compile("main.bsx", "garden").await.xpect_empty();

		let left = folder.compile("main.bsx", "orchard").await;
		left.xpect_eq(vec![former("garden", 1, 2)]);
		// once, and not at each save
		folder.compile("main.bsx", "orchard").await.xpect_empty();
		// until something is saved under its own name
		folder.record("orchard", reading, "self").await;
		folder.restart();
		folder
			.compile("main.bsx", "orchard")
			.await
			.xpect_eq(vec![former("garden", 1, 2)]);
		// by a launch that finds it compiled too
		folder.restart();
		folder.compiler = folder.compiler.dry();
		folder
			.compile("main.bsx", "orchard")
			.await
			.xpect_eq(vec![former("garden", 1, 2)]);
		folder.row("orchard", "one").await;
		folder.restart();
		folder.compile("main.bsx", "orchard").await.xpect_empty();
		// and named back it has its own, whatever was saved since
		folder.compile("main.bsx", "garden").await.xpect_empty();
	}

	#[beet_core::test]
	async fn each_former_name_is_listed() {
		let folder = Folder::new("").await;
		for name in ["garden", "hill"] {
			folder.compile("main.bsx", name).await;
			folder.edit(name).await;
		}
		folder
			.compile("main.bsx", "orchard")
			.await
			.xpect_eq(vec![former("garden", 1, 0), former("hill", 1, 0)]);
	}

	/// A folder may hold several packages, and a new one beside them was
	/// never another of them.
	#[beet_core::test]
	async fn another_entrys_package_is_no_former_name() {
		let mut folder = Folder::new("").await;
		folder.compile("main.bsx", "garden").await;
		folder.edit("garden").await;
		folder.compile("other.bsx", "hill").await.xpect_empty();
		// until its entry is gone
		folder.source.remove(&fwd_path!("main.bsx")).await.unwrap();
		folder.restart();
		folder
			.compile("other.bsx", "hill")
			.await
			.xpect_eq(vec![former("garden", 1, 0)]);
	}

	#[beet_core::test]
	fn says_how_to_have_it_back() {
		let orchard = PackageName::parse("orchard").unwrap();
		FormerPackage::notice(&orchard, &[former("garden", 1, 2)]).xpect_eq(
			"the package `orchard` starts with nothing saved, where its folder keeps 1 edit and 2 records under `garden`: if it was renamed, name it `garden` again to have them back",
		);
		FormerPackage::notice(&orchard, &[
			former("garden", 3, 0),
			former("hill", 0, 1),
		])
		.xpect_contains("3 edits under `garden`, 1 record under `hill`")
		.xpect_contains("name it as it was");
	}
}
