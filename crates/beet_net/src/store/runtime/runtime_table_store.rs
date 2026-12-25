//! [`RuntimeTableStore`]: the tables a package's runtime keeps its users'
//! records in, a partition for each.
use crate::prelude::*;
use beet_core::prelude::*;

/// Designates the [`TableStore`] declared on this entity as the tables the
/// package's runtime keeps each user's records in, those of every collection
/// `kept="runtime"` ([`RecordsKept::Runtime`]): one partition for each account
/// and package ([`partition_id`](Self::partition_id)), so no account reads
/// another's and no package a row of another's. Only the runtime's own package
/// reaches them. Spread on the store's own declaration, which may be the one
/// the package's own tables are in:
///
/// ```html
/// <DurableObjectStore binding="TABLES" {(PackageTableStore, RuntimeTableStore)}/>
/// <Collection name="org.beet.beetmania.message" kept="runtime" key="tid">
/// 	<StringField name="text"/>
/// </Collection>
/// ```
///
/// An account may keep [`account_bytes`](Self::account_bytes) of records,
/// `{RuntimeTableStore{account_bytes:50000000}}`. One at its limit is refused
/// whatever would take more and may always remove, a device keeping what was
/// refused until there is room for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, Default)]
pub struct RuntimeTableStore {
	/// The most bytes of records one account may keep, those it removed
	/// counting for the little each leaves behind.
	#[reflect(default = "RuntimeTableStore::default_account_bytes")]
	pub account_bytes: u64,
}

impl Default for RuntimeTableStore {
	fn default() -> Self {
		Self {
			account_bytes: Self::ACCOUNT_BYTES,
		}
	}
}

impl TableDesignation for RuntimeTableStore {
	const RUNTIME_ONLY: bool = true;
	const TABLES: &'static str = "the tables its users' records are kept in";
	const EXAMPLE: &'static str = "`<DurableObjectStore binding=\"TABLES\" \
	                               {RuntimeTableStore}/>`";
}

/// Resolves the [`RuntimeTableStore`] a package's runtime designates
/// ([`DesignatedTablesQuery`]).
pub type RuntimeTableStoreQuery<'w, 's> =
	DesignatedTablesQuery<'w, 's, RuntimeTableStore>;

impl RuntimeTableStore {
	/// What an account may keep where its package says nothing, 1 GB.
	pub const ACCOUNT_BYTES: u64 = 1_000_000_000;

	fn default_account_bytes() -> u64 { Self::ACCOUNT_BYTES }

	/// The designation in the package `entity` belongs to, one an action
	/// running inside the tables may read too, as it names no store.
	///
	/// ## Errors
	/// Errors where the package designates none or several.
	pub async fn of(entity: &AsyncEntity) -> Result<Self> {
		entity
			.with_state::<RuntimeTableStoreQuery, _>(|entity, query| {
				query.marker(entity).copied()
			})
			.await?
	}

	/// The partition `did`'s records of `package` are kept in, the package's
	/// beneath the account's: by the key of the account's space for it
	/// ([`UpstreamRecord::space_key`]), so by the did publishing it and never a
	/// name another may take.
	///
	/// ```
	/// # use beet_core::prelude::*;
	/// # use beet_net::prelude::*;
	/// let ada = Did::parse("did:web:ada.example").unwrap();
	/// let package =
	/// 	PackageAddress::parse("@did:web:beetmania.example/notes").unwrap();
	/// let id = RuntimeTableStore::partition_id(&ada, &package).unwrap();
	/// id.as_str().xpect_starts_with("did:web:ada.example/notes~");
	/// RuntimeTableStore::account_of(&id).unwrap().xpect_eq(ada);
	/// ```
	///
	/// ## Errors
	/// Errors where `package` is named by no did.
	pub fn partition_id(
		did: &Did,
		package: &PackageAddress,
	) -> Result<PartitionId> {
		let package = UpstreamRecord::new(package.unpinned()).space_key()?;
		PartitionId::parse(&format!(
			"{}/{package}",
			PartitionId::of_account(did)?
		))
	}

	/// The account whose records the partition `id` holds, read back from
	/// [`partition_id`](Self::partition_id).
	///
	/// ## Errors
	/// Errors where `id` is no such partition.
	pub fn account_of(id: &PartitionId) -> Result<Did> {
		let segments = id.segments().collect::<Vec<_>>();
		match segments.as_slice() {
			[account, _package] => id.account_segment(account),
			_ => bevybail!(
				"the partition `{id}` is no account's of a package: one is \
				 named `<did>/<package>`"
			),
		}
	}
}
