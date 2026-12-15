//! [`SyncTableStore`]: the tables the user's space for a package syncs with.
use crate::prelude::*;
use beet_core::prelude::*;

/// Designates the [`TableStore`] declared on this entity as the tables the user's
/// space for the package syncs with, ie a server's reached through an
/// [`HttpStore`]: [`Records::sync`] merges the device's [`UserTableStore`]
/// with it three ways ([`LayerSync`]), so what one device writes reaches
/// another and an edit each made offline survives. Found per package as
/// [`UserTableStore`] is, and spread on the store's own declaration:
///
/// ```html
/// <HttpStore base="/sync" {(JsonTableStore, SyncTableStore)}/>
/// ```
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, Default)]
pub struct SyncTableStore;

impl TableDesignation for SyncTableStore {
	/// Every package syncs its own users' records, whichever runtime hosts
	/// it.
	const RUNTIME_ONLY: bool = false;
	const TABLES: &'static str = "the tables the user's space syncs with";
	const EXAMPLE: &'static str = "`<HttpStore base=\"/sync\" \
	                               {(JsonTableStore, SyncTableStore)}/>`";
}

/// Resolves the [`SyncTableStore`] an entity's package designates
/// ([`DesignatedTablesQuery`]).
pub type SyncTableStoreQuery<'w, 's> =
	DesignatedTablesQuery<'w, 's, SyncTableStore>;
