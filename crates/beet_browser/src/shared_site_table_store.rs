use beet_core::prelude::*;
use beet_net::prelude::*;

/// Designates the [`TableStore`] declared on this entity as the one tables what
/// is read of shared sites is kept in
/// ([`SharedSites::with_tables`](crate::prelude::SharedSites::with_tables)).
/// Spread on a store's own declaration:
///
/// ```bsx
/// <IndexedDbStore db_name="garden" {(JsonTableStore, SharedSiteTableStore)}/>
/// ```
///
/// They are this browser's, whoever signs in to the extension, and never the
/// [`UserTableStore`]'s, which are whichever account's is signed in and go where
/// that account syncs. So what a site held is found, and removed, by whoever
/// takes it back.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, Default)]
pub struct SharedSiteTableStore;

impl TableDesignation for SharedSiteTableStore {
	const RUNTIME_ONLY: bool = true;
	const TABLES: &'static str = "the tables of its shared sites";
	const EXAMPLE: &'static str = "`<IndexedDbStore db_name=\"garden\" \
	                               {(JsonTableStore, SharedSiteTableStore)}/>`";
}
