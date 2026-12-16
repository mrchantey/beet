//! [`PackageRepo`]: the repo a runtime booted from records read its package
//! from.
use beet_core::prelude::*;
use beet_net::prelude::*;

/// The repo a runtime booted from records reads its package from: an
/// emulated PDS's store holding records and blobs by cid, the account's
/// public repo a deploy published the release into. Landed on the launch's
/// root ([`entry_build::load_entry`](crate::prelude::entry_build::load_entry)),
/// so `<ServePackage/>` publishes the repo itself, and a page's `<Wasm>` and
/// the origin's `<ServiceWorker>` boot on the same release by record, pinned to
/// the same cid, as the serving process did, never compiling the package's
/// sources in the browser.
#[derive(Debug, Clone, Component)]
pub struct PackageRepo {
	/// The release the launch runs, its `pds` the repo's store.
	uri: PackageUri,
	/// The record's cid the launch pinned, if it pinned one.
	cid: Option<Cid>,
	/// The repo's store, in [`EmulatorPds`]'s layout.
	store: BlobStore,
}

impl PackageRepo {
	/// The repo `uri`'s `pds` names, its record pinned to `cid` where the
	/// launch pinned one.
	///
	/// ## Errors
	/// Errors where `uri` names the did's own PDS rather than an emulated
	/// one's store, or where that store does not build.
	pub fn new(uri: PackageUri, cid: Option<Cid>) -> Result<Self> {
		let Some(pds) = &uri.pds else {
			bevybail!(
				"`{uri}` names the did's own PDS, which publishes its repo itself"
			);
		};
		let store = BlobStoreProvider::from_uri(pds)?.into_blob_store();
		Self { uri, cid, store }.xok()
	}

	/// The repo's store, records and blobs by cid.
	pub fn store(&self) -> &BlobStore { &self.store }

	/// The launch a browser boots this release with, the repo read through
	/// the store published at `url`, ie a page's `/package`, in the stage of
	/// the `server` launch serving it.
	///
	/// ## Errors
	/// Errors where `url` is no http store.
	pub fn launch_at(
		&self,
		url: &Url,
		server: &BootstrapConfig,
	) -> Result<BootstrapConfig> {
		BootstrapConfig {
			package: Some(StoreUri::Atproto(PackageUri {
				pds: Some(Box::new(StoreUri::http(url)?)),
				..self.uri.clone()
			})),
			package_cid: self.cid.clone(),
			..server.served_launch()
		}
		.xok()
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// A tab boots the release the serving process runs, by record and
	/// pinned, its repo read through the page's mount, in the server's stage.
	#[beet_core::test]
	fn a_tab_boots_the_release_by_record() {
		let cid = Cid::new(Cid::DAG_CBOR, b"release");
		let uri = PackageUri::parse(
			"at://did:web:localhost/beet-site@0.0.10?pds=memory://repo",
		)
		.unwrap();
		let launch = PackageRepo::new(uri, Some(cid.clone()))
			.unwrap()
			.launch_at(&Url::coerce("/package"), &BootstrapConfig {
				stage: StageName::PROD,
				..default()
			})
			.unwrap();
		launch.package_cid.xpect_eq(Some(cid));
		launch.stage.xpect_eq(StageName::PROD);
		launch.entry.xpect_none();
		let StoreUri::Atproto(package) = launch.package.unwrap() else {
			panic!("a release is booted by record");
		};
		package.to_string().xpect_contains("beet-site@0.0.10");
		package.pds.unwrap().to_string().xpect_eq("http:package");
		PackageRepo::new(
			PackageUri::parse("at://did:web:localhost/beet-site").unwrap(),
			None,
		)
		.unwrap_err()
		.to_string()
		.xpect_contains("own PDS");
	}
}
