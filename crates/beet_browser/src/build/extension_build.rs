use crate::prelude::*;
use beet_core::prelude::*;
use beet_infra::prelude::*;
use beet_net::prelude::*;
use beet_scene::prelude::*;

/// Builds the extension a package declares ([`BrowserExtension`]) into a
/// folder a browser loads:
///
/// ```text
/// manifest.json            what the browser is told
/// background.js            starts the runtime
/// functions.js             what a page may be asked, by name
/// page.js                  a page's half
/// panel.html, panel.js     the panel, showing what the runtime renders
/// package/                 the package's release, a PDS in files
/// runtime/<name>/browser/  the runtime it runs on
/// ```
///
/// Everything it runs is there, since a store takes no code fetched after.
#[derive(Debug, Default, Clone, SetWith)]
pub struct ExtensionBuild {
	/// How the runtime is built.
	runtime_build: RuntimeBuild,
	/// The runtime to build, for a package declaring several for a browser.
	#[set_with(unwrap_option)]
	runtime: Option<RuntimeName>,
}

impl ExtensionBuild {
	/// The folder of the extension holding its compiled package.
	const PACKAGE: FwdPath = fwd_path!("package");
	/// The file every build writes first, its first line telling an extension's
	/// folder from any other.
	const FUNCTIONS: &'static str = "functions.js";
	/// The feature of a runtime only a test is given.
	const TESTING: &'static str = "web_extension_test";

	/// Build the extension the package in `dir` declares into `out`, whose
	/// build before it is replaced, answering what was built.
	///
	/// ## Errors
	/// Errors where the package declares no extension or no one browser
	/// runtime for it, where `out` holds something else, or where the package
	/// or its runtime does not build.
	pub async fn build(
		&self,
		world: &AsyncWorld,
		dir: &AbsPath,
		out: &AbsPath,
	) -> Result<String> {
		let (parsers, registration, functions) = world
			.with(|world: &mut World| {
				(
					DocParsers::of(world),
					CrateRegistration::primary(world),
					world.get_resource_or_init::<PageFunctions>().clone(),
				)
			})
			.await;
		let source = BlobStore::new(FsStore::new(dir.clone()));
		let entry =
			PackageCompiler::entry_in(&parsers, &source, &default()).await?;
		let (extension, sends, sign_in) =
			Self::declared(&parsers, &source, &entry).await?;
		let runtimes = RuntimeBuild::declared(
			world,
			dir,
			None,
			self.runtime.as_ref(),
			|platform| platform == Platform::Browser,
		)
		.await?;
		let [runtime] = runtimes.0.as_slice() else {
			bevybail!(
				"`{dir}` declares several browser runtimes: name the one its \
				 extension carries"
			);
		};

		if !extension.granted_sites.is_empty()
			&& !runtime.features.iter().any(|name| name == Self::TESTING)
		{
			bevybail!(
				"`granted_sites` is a test's: name what the user may share in \
				 `sites`, which they are each asked for"
			);
		}
		Self::clear(out)?;
		// first, so a build stopped partway is known for one
		fs_ext::write(
			out.join(Self::FUNCTIONS),
			ExtensionScripts::functions(&functions),
		)?;
		let package = Self::release(
			PackageCompiler::new(
				parsers,
				Self::local_pds(BlobStore::new(InMemoryBlobStore::new()))?,
			)
			.with_directory(PdsDirectory::network_or_offline())
			.with_lexicons(default())
			.with_registration(registration),
			&source,
			&entry,
			Self::local_pds(BlobStore::new(FsStore::new(
				out.join(Self::PACKAGE.as_str()),
			)))?,
		)
		.await?;
		let report = self.runtime_build.build(out, &runtimes).await?;

		let main = runtime.folder().join(&fwd_path!("main"));
		for (name, text) in [
			(
				"manifest.json",
				ExtensionManifest::new(
					&package,
					&extension,
					runtime,
					&sends,
					sign_in.as_ref(),
				)
				.to_json_string(),
			),
			(
				"background.js",
				ExtensionScripts::background(
					&main,
					&Self::package_uri(&package)?,
					&ExtensionManifest::hosts(&sends, sign_in.as_ref()),
				),
			),
			("page.js", ExtensionScripts::page()),
			("panel.js", ExtensionScripts::panel()),
			("panel.html", ExtensionScripts::panel_html().into()),
		] {
			fs_ext::write(out.join(name), text)?;
		}
		format!("{out}: {report}").xok()
	}

	/// Compile the package and publish its one release into `folder`, a branch
	/// being what only a runtime that can list its records runs from. A
	/// dependency goes with it, one of another account refused, since the
	/// extension's policy would refuse the read of it.
	async fn release(
		compiler: PackageCompiler,
		source: &BlobStore,
		entry: &FwdPath,
		folder: Pds,
	) -> Result<Package> {
		let compiled = compiler.compile(source, entry).await?;
		let releaser = compiler.releaser().with_public(folder.clone());
		let released = releaser.release(&compiled.package_record).await?;
		let package = releaser.publish(&released.record, false).await?.package;
		let loaded = PackageLoader::new(folder.clone())
			.read(
				&package.name,
				&PackageVariant::Version(package.version.clone()),
			)
			.await?;
		for (name, dependency) in loaded.dependencies()?.0 {
			if let Some(resolved) = dependency.resolved
				&& &resolved.did != folder.did()
			{
				bevybail!(
					"`{name}` is another account's package: an extension \
					 carries what it runs, so name it by a path beside its \
					 address"
				);
			}
		}
		package.xok()
	}

	/// The repo of the account every local package is of, kept in `store`.
	fn local_pds(store: BlobStore) -> Result<Pds> {
		Pds::new(EmulatorPds::new(
			Did::parse(PackageLoader::LOCAL_DID)?,
			store,
		))
		.xok()
	}

	/// The extension the entry at `entry` declares, all its routes send and how
	/// its user signs in.
	async fn declared(
		parsers: &DocParsers,
		source: &BlobStore,
		entry: &FwdPath,
	) -> Result<(BrowserExtension, Vec<Sends>, Option<ExtensionSignIn>)> {
		let document =
			parsers.read(&source.get_media(entry).await?, Some(entry))?;
		let found = SceneMetaHoist::components::<BrowserExtension>(
			&parsers.types().read(),
			parsers.def_ids(),
			document.body(),
		)?;
		let sends = SceneMetaHoist::components::<Sends>(
			&parsers.types().read(),
			parsers.def_ids(),
			document.body(),
		)?
		.into_iter()
		.map(|(_, sends)| sends)
		.collect();
		let sign_in = SceneMetaHoist::components::<ExtensionSignIn>(
			&parsers.types().read(),
			parsers.def_ids(),
			document.body(),
		)?;
		if sign_in.len() > 1 {
			bevybail!("`{entry}` declares several <ExtensionSignIn/>");
		}
		let sign_in = sign_in.into_iter().next().map(|(_, sign_in)| sign_in);
		match found.as_slice() {
			[(_, extension)] => (extension.clone(), sends, sign_in).xok(),
			[] => bevybail!("`{entry}` declares no <BrowserExtension/>"),
			_ => bevybail!("`{entry}` declares several <BrowserExtension/>"),
		}
	}

	/// The uri the background runs the release by, its records read from the
	/// extension's own files.
	fn package_uri(package: &Package) -> Result<StoreUri> {
		StoreUri::parse(&format!(
			"at://{}/{}@{}?pds=http:{}",
			PackageLoader::LOCAL_DID,
			package.name,
			package.version,
			Self::PACKAGE
		))
	}

	/// Empty `out` of the build before, refusing a folder holding anything but
	/// an extension.
	fn clear(out: &AbsPath) -> Result {
		if !fs_ext::exists(out)? {
			return Ok(());
		}
		if !fs_ext::is_dir_empty(out)? {
			let functions = out.join(Self::FUNCTIONS);
			if !fs_ext::exists(&functions)?
				|| !fs_ext::read_to_string(&functions)?
					.starts_with(ExtensionScripts::HEADER)
			{
				bevybail!("`{out}` holds something other than an extension");
			}
		}
		fs_ext::remove(out)?;
		Ok(())
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// A folder is emptied only where a build wrote it, whatever it calls its
	/// own files.
	#[beet_core::test]
	fn clears_only_an_extension() {
		let dir = TempDir::new().unwrap();
		let out = AbsPath::new(dir.path().join("out")).unwrap();
		ExtensionBuild::clear(&out).unwrap();
		let functions = out.join(ExtensionBuild::FUNCTIONS);
		fs_ext::write(&functions, "export const sum = 1;").unwrap();
		ExtensionBuild::clear(&out)
			.unwrap_err()
			.to_string()
			.xpect_contains("something other than an extension");
		fs_ext::exists(&functions).unwrap().xpect_true();
		fs_ext::write(
			&functions,
			ExtensionScripts::functions(&PageFunctions::default()),
		)
		.unwrap();
		ExtensionBuild::clear(&out).unwrap();
		fs_ext::exists(&out).unwrap().xpect_false();
	}
}
