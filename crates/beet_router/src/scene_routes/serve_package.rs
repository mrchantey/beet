//! Serving the package a runtime runs from.

use crate::extra::ServeBlobsHandler;
use crate::extra::serve_blobs;
use crate::prelude::*;
use beet_core::prelude::*;

/// Publishes the package the runtime serves, the store a
/// page's `<Wasm package="/package">` boots its tab through, and a terminal pulling the site
/// reads: a source launch's package, the files its record holds as its
/// directory has them with the compiled form the launch wrote beside them
/// ([`LinkedPackage::publishes`](beet_scene::prelude::LinkedPackage::publishes)), or, for a runtime booted from records, the
/// repo they were read from ([`PackageRepo`]), its records and blobs by cid,
/// so the tab boots the same release by record. A secrets document in the
/// package is never served.
///
/// ```bsx
/// <Route path="package" {ServePackage}/>
/// ```
#[template(system)]
pub fn ServePackage(
	/// Mark served files cacheable with this browser TTL, as [`ServeBlobs`].
	#[prop]
	cache: Option<Duration>,
	entity: Entity,
	repos: AncestorQuery<&PackageRepo>,
) -> impl Bundle {
	let repo = repos.get(entity).ok().map(|repo| repo.store().clone());
	let handler = ServeBlobsHandler {
		package: repo.is_none(),
		..default()
	};
	(serve_blobs(cache, handler), OnSpawn::insert_option(repo))
}
