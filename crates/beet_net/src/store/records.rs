//! [`Records`]: the one way a record is read and written, through the
//! layers it may live in.
use super::row_takedowns::*;
use crate::prelude::*;
use crate::store::begun_record::BegunRecord;
use beet_core::prelude::*;
use bevy::ecs::system::SystemParam;

/// The one way a record is read and written: the [`Layer`]s an entity's
/// records live in, resolved for it ([`Records::of`], [`RecordsQuery`]),
/// taking a [`RecordId`] and completing every read from the default its
/// declaration gives.
///
/// Five layers, later ones winning: the release, whose scenes give each
/// record its default; the package's records, one shared copy kept in the
/// [`PackageTableStore`] its package designates; the user's home
/// ([`HomeTableStore`]), records applying in every package, read by resolve
/// for the component types they lay over; the user's space for the package, kept on
/// this device in the [`UserTableStore`] its package designates; and the
/// session ([`SessionTableStore`]), nearest the entity asking.
///
/// A write lands in one layer, by whose the record is ([`Owner`]): the
/// package's in its tables, the user's in their space, or in the session where one
/// scopes the entity asking, so it lives and dies with the session. The
/// first write to the user's space creates it, writing beside it the
/// [`UpstreamRecord`] naming the package it follows, so a visit that writes
/// nothing creates nothing. Neither table store is opted into: a package
/// designating neither keeps every record in memory, and one designating
/// either keeps its users' in memory where none is theirs, or in the
/// surface a tree was built for ([`SurfaceUserTables`]). One of many people
/// connected ([`ConnectedUser`]) never writes what is designated, only their
/// own surface's or their account's, while a package
/// record with no tables to live in is refused by name, as shared state
/// kept by one process would be lost to every other.
///
/// A table is a collection's name and a row's key its record key, so a
/// record table's checks hold, and an inline record is a [`PatchRecord`]
/// keyed by the digest of its scoped address, its body `{ target, set }`:
/// what the user set over the default its scene declares. A layer's other
/// patches are what resolve lays over a scene ([`patches`](Self::patches)).
///
/// A read answers a value or a [`RecordFailure`], never folding one into the
/// other: `None` is a layer that answered it holds nothing, and a layer that
/// did not answer, refused, or answered bytes that are no value fails by
/// [kind](RecordFailureKind). A named record whose collection's fields are
/// given ([`Records::with_fields`]) is validated as it is read, after laying
/// it over their defaults: a stored key they no longer declare is hidden and
/// a value they refuse fails the whole record `invalid`, while a read never
/// rewrites what is stored. An inline record has no schema to evolve against
/// and is never invalid.
///
/// A seeded collection ([`CollectionDecl::seed`]) reads its seed's records
/// through while a layer holds none of its own and no mark that it was
/// seeded, so nothing is written by a read; the first write copies every
/// seed record it does not itself write and the mark ([`SeededMark`]) in the
/// same apply, and from then on the seed is never read there again.
///
/// A collection of the user's another package or app defined
/// ([`with_permissions`](Self::with_permissions), `<Collection from="home">`
/// or `from="public"`) lives in their home or their public repo
/// ([`PublicTableStore`]) and nowhere else, laid over nothing. The package
/// requesting it ([`with_package_address`](Self::with_package_address)) reads the home's
/// and writes either only as the [`AuthorizationRecord`] the home holds for
/// it allows, read on every such read and write and covering every
/// [`Permission`] its entry requests of the collection, so a release
/// requesting more is refused until the user authorizes that too: a read
/// refused is [`RecordFailureKind::Unauthorized`], a write the
/// [`PermissionRefusal`]. A public repo is read by anyone, with no
/// permission, and written where the user granted it at their own server as
/// they signed in ([`with_public_granted`](Self::with_public_granted)).
///
/// ```html
/// <LocalStorageStore store_name="user" {(JsonTableStore, UserTableStore)}/>
/// <Router>..</Router>
/// ```
#[derive(Debug, Clone)]
pub struct Records {
	/// The package's records.
	package: LayerStore,
	/// The user's records and patches, the user's space for the package on this device.
	user: LayerStore,
	/// The session scoping the entity asking, which the user's writes land in.
	session: Option<TableStore>,
	/// Where a runtime keeps the user's records, `None` where the package's own
	/// designation or their account does.
	place: Option<SavePlace>,
	/// The user's home on this device.
	home: Option<TableStore>,
	/// The user's public repo, where a collection `from="public"` lives.
	public: Option<LayerStore>,
	/// What the user granted of their public repo as they signed in
	/// ([`AccountPublicTables::granted`]).
	public_granted: Option<PublicGrant>,
	/// The package asking, by account and name, which the user's
	/// authorizations are keyed by.
	package_address: Option<PackageAddress>,
	/// The package the user's space follows, written with its first record.
	upstream: Option<UpstreamRecord>,
	/// The tables the user's space syncs with ([`SyncTableStore`]), or why there
	/// are none.
	sync: Result<TableStore, SmolStr>,
	/// Each named collection's owner and seed, as its declaration says.
	collections: HashMap<Nsid, Declared>,
	/// The package's server, where a visitor sends the verbs its changes to
	/// the package's records make, `None` where this process writes them.
	package_client: Option<RecordsClient>,
	/// The package's runtime as the account signed in reaches it, which keeps
	/// the user's records of each collection `kept="runtime"`, or why it is
	/// not reached.
	runtime: Result<AccountRuntime, SmolStr>,
	/// The runtime's own tables where this process is that runtime and its user
	/// connected to it, or why they are not reached.
	runtime_tables: Result<ConnectedRuntime, SmolStr>,
	/// What brings those together with this device's, told of each write.
	nudge: Option<RuntimeNudge>,
	/// Who changes the package's records, the package's own process unless
	/// its server serves a caller ([`with_caller`](Self::with_caller)).
	caller: Caller,
	/// What the caller is in the package's space.
	access: CallerAccess,
	/// The package's space, which takes accounts out of its records, `None`
	/// where its server is who reads them.
	space: Option<SpaceMembers>,
}

/// Where a runtime keeps a user's records where neither their package nor their
/// account does: of a package designating no [`UserTableStore`], and of a
/// [`ConnectedUser`] signed out, whatever it designates. It tells them as they
/// save.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SavePlace {
	/// The [`DeviceTables`] of the package, there on their next visit.
	Device,
	/// The [`SurfaceUserTables`] of the surface, gone as it closes unless its
	/// user signs in first, which takes them to their account.
	Surface,
	/// The same, gone as it closes signed in or not: a record of a collection
	/// `kept="runtime"` whose server designates no [`RuntimeTableStore`].
	SurfaceAlone,
}

/// The [`RuntimeTableStore`] of the server a [`ConnectedUser`] is connected to.
#[derive(Debug, Clone)]
enum ConnectedRuntime {
	/// Theirs once they sign in.
	SignedOut,
	/// Their partition of its tables.
	SignedIn(ConnectedPartition),
}

/// One of the five layers a runtime reads through, in the order they lay
/// over each other, later winning.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Layer {
	/// The release: its scenes and the defaults they declare.
	Release,
	/// The package's records, one shared copy.
	Package,
	/// The user's home, records applying in every package.
	Home,
	/// The user's space for the package, their patches and records.
	User,
	/// The session, gone when it ends.
	Session,
}

/// A record of a collection as its list read it ([`Records::list_read`]).
#[derive(Debug, Clone, PartialEq)]
pub struct RowRead {
	/// Its row as stored, a key its fields no longer declare among it
	/// ([`Records::stored`]).
	pub stored: Value,
	/// What it reads as, over its fields' defaults ([`Records::complete`]).
	pub value: Value,
	/// Whether the session holds a write of it ([`Records::is_drafted`]).
	pub is_drafted: bool,
}

/// Where a record stands across the layers: what a lister
/// shows beside it, and what discarding it would restore.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordState {
	/// No layer holds it: its default alone, for a named record nothing.
	Absent,
	/// Only the layers below the user's hold it, the release's default or the
	/// package's seed, so it reads as its author shipped it.
	Upstream,
	/// Only the user's layers hold it, nothing below.
	Local,
	/// The user's layers hold it over what a layer below holds, and it differs.
	Changed,
}

/// One patch a layer holds: which layer, the row's key and version, and the
/// record.
#[derive(Debug, Clone, PartialEq, Get)]
pub struct LayerPatch {
	/// The layer holding it.
	#[get(copy)]
	layer: Layer,
	/// Its record key, the digest of its target.
	rkey: Rkey,
	/// The version read, its row's content id.
	cid: Cid,
	/// The record.
	patch: PatchRecord,
}

/// Every row of the layers' patch tables, as [`Records::read_patches`]
/// reads them.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct PatchRead {
	/// Each row read as a patch, in layer then key order.
	pub patches: Vec<LayerPatch>,
	/// Each row that reads as no patch, laid over no scene.
	pub unreadable: Vec<UnreadablePatch>,
	/// Each layer whose patch table could not be listed, ie a visitor's
	/// origin out of reach, read as holding none so the rest still lay.
	pub unlisted: Vec<UnlistedLayer>,
}

/// A layer whose patch table could not be listed, read as holding no
/// patch.
#[derive(Debug, Clone, PartialEq, Get)]
pub struct UnlistedLayer {
	/// The layer.
	layer: Layer,
	/// Why it could not be listed.
	message: SmolStr,
}

impl core::fmt::Display for UnlistedLayer {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		write!(
			f,
			"the {:?} layer's patches could not be listed: {}",
			self.layer, self.message
		)
	}
}

/// A row of a layer's patch table that reads as no patch, corrupt or
/// written by a release that knows more: laid over no scene, and never
/// failing the rest of its layer.
#[derive(Debug, Clone, PartialEq, Get)]
pub struct UnreadablePatch {
	/// The layer holding it.
	#[get(copy)]
	layer: Layer,
	/// Its key as stored.
	key: TableKey,
	/// The version read, its row's content id.
	cid: Cid,
	/// Why it reads as no patch.
	message: SmolStr,
}

/// What [`Records`] knows of one declared collection.
#[derive(Debug, Clone)]
struct Declared {
	owner: Owner,
	/// The whole declaration where given, the grants a change of a
	/// package's record is checked against.
	decl: Option<CollectionDecl>,
	seed: Option<Seed>,
	/// The fields its records are validated against, where given.
	fields: Option<ValueSchema>,
	/// Where a collection of the user's another defined lives, and the
	/// permissions the package requests of it.
	requested: Option<Requested>,
}

/// A collection of the user's the package reaches by permission: where it
/// lives and the permissions its entry requests.
#[derive(Debug, Clone)]
struct Requested {
	from: CollectionSource,
	permissions: Vec<Permission>,
}

impl Requested {
	/// Every action the entry requests, sorted, `read` among a public
	/// collection's.
	fn actions(&self) -> Vec<PermissionAction> {
		let mut actions = self
			.permissions
			.iter()
			.flat_map(Permission::actions)
			.collect::<Vec<_>>();
		if self.from == CollectionSource::Public {
			actions.push(PermissionAction::Read);
		}
		actions.sort();
		actions.dedup();
		actions
	}
}

/// A collection's first records, read from its seed file: read through
/// until a layer's first write copies them.
#[derive(Debug, Clone, PartialEq)]
pub struct Seed {
	/// Each record by key, in key order.
	records: Vec<(Rkey, Value)>,
	/// The seed file's content id, the mark's proof of what was copied.
	cid: SmolStr,
}

impl Seed {
	/// The seed `value` holds, a map of record key to record, from the file
	/// whose content id is `cid`.
	///
	/// ## Errors
	/// Errors when `value` is no map, or a key no record key.
	pub fn new(cid: impl Into<SmolStr>, value: Value) -> Result<Self> {
		let Value::Map(map) = value else {
			bevybail!("a seed is a map of record key to record");
		};
		let mut records = map
			.into_iter()
			.map(|(key, record)| Rkey::parse(&key).map(|key| (key, record)))
			.collect::<Result<Vec<_>>>()?;
		records.sort_by(|(a, _), (b, _)| a.cmp(b));
		Self {
			records,
			cid: cid.into(),
		}
		.xok()
	}

	/// Each record by key.
	pub fn records(&self) -> &[(Rkey, Value)] { &self.records }
}

/// Where one [`Owner`]'s records live.
#[derive(Debug, Clone)]
enum LayerStore {
	/// In this table store.
	Store(TableStore),
	/// On their entities alone, nothing designating a store for them.
	Memory,
	/// Nowhere, for this reason.
	Refused(SmolStr),
	/// Nowhere, for this reason, which a read answers as holding nothing.
	Unkept(SmolStr),
}

impl Records {
	/// Why the user's space syncs with nothing, where its package designates no
	/// [`SyncTableStore`].
	const NO_SYNC: &'static str = "the user's space syncs with nothing: nothing \
	                               designates a `SyncTableStore`";

	/// Why the user's records a runtime keeps go no further than this device,
	/// where nobody is signed in or the runtime names no records service.
	const NO_RUNTIME: &'static str = "the user's records are kept on this \
	                                  device alone: no account is signed in \
	                                  that the package's runtime knows";

	/// Why somebody connected to a server reaches none of what a runtime
	/// keeps for them.
	const NO_CONNECTED_RUNTIME: &'static str = "what a package's runtime \
	                                            keeps for a user is reached \
	                                            from a device of their own, \
	                                            never over a connection to a \
	                                            server";
	/// Why a record a runtime keeps is refused in its user's own space, where
	/// this process is not that runtime.
	const NO_RUNTIME_TABLES: &'static str = "nothing syncs it with one from \
	                                         here: open this in a browser to \
	                                         change it";

	/// The records `subject` reads and writes, `None` where nothing
	/// designates a table store for any of its layers.
	pub async fn of(subject: &AsyncEntity) -> Result<Option<Self>> {
		Self::of_user(subject.id(), subject).await
	}

	/// The records of `holder` as the user of `subject` reads and writes them,
	/// `None` as [`of`](Self::of) has it ([`RecordsQuery::of_user`]).
	pub async fn of_user(
		holder: Entity,
		subject: &AsyncEntity,
	) -> Result<Option<Self>> {
		subject
			.with_state::<RecordsQuery, _>(move |subject, query| {
				query.of_user(holder, subject)
			})
			.await
	}

	/// Records whose users' are kept in `store`, the package's refused.
	pub fn user(store: TableStore) -> Self {
		Self {
			user: LayerStore::Store(store),
			package: LayerStore::Refused(
				"nothing designates a `PackageTableStore` for the package's records"
					.into(),
			),
			session: None,
			place: None,
			home: None,
			public: None,
			public_granted: None,
			package_address: None,
			upstream: None,
			sync: Err(Self::NO_SYNC.into()),
			collections: default(),
			package_client: None,
			runtime: Err(Self::NO_RUNTIME.into()),
			runtime_tables: Err(Self::NO_RUNTIME_TABLES.into()),
			nudge: None,
			caller: Caller::Package,
			access: default(),
			space: None,
		}
	}

	/// These records with the user's of each collection `kept="runtime"`
	/// kept with their account's `runtime`.
	pub fn with_runtime(mut self, runtime: impl Into<AccountRuntime>) -> Self {
		self.runtime = Ok(runtime.into());
		self
	}

	/// These records with the user's space syncing with `store`.
	pub fn with_sync(mut self, store: TableStore) -> Self {
		self.sync = Ok(store);
		self
	}

	/// These records with the package's kept in `store`.
	pub fn with_package(mut self, store: TableStore) -> Self {
		self.package = LayerStore::Store(store);
		self.package_client = None;
		self
	}

	/// These records reaching the package's through its server, `client`,
	/// as a visitor does: read through its route and changed by the verbs
	/// each change makes.
	pub fn with_package_client(mut self, client: RecordsClient) -> Self {
		self.package = LayerStore::Store(TableStore::new(client.clone()));
		self.package_client = Some(client);
		self
	}

	/// Whether the package's own records are reached through its server, a
	/// visitor's, rather than in its tables here.
	pub fn is_through_origin(&self) -> bool { self.package_client.is_some() }

	/// These records changing the package's for `caller`, `access` what it
	/// is in the package's space: what its server does for each request,
	/// checking each change against the collection's grants for them.
	pub fn with_caller(mut self, caller: Caller, access: CallerAccess) -> Self {
		self.caller = caller;
		self.access = access;
		self
	}

	/// These records of the package kept in `space`, without those an account
	/// taken down there created, its members and roles holding what a grant
	/// gives them.
	pub fn with_space(mut self, space: SpaceMembers) -> Self {
		self.space = Some(space);
		self
	}

	/// These records with every collection of `collections` declared, its
	/// fields and grants given, a collection of the user's another defined
	/// reached by the permissions the package requests of it.
	pub fn with_collections(mut self, collections: &Collections) -> Self {
		for decl in &collections.0 {
			self = match decl.from {
				Some(from) => self.with_permissions(
					decl.name.clone(),
					from,
					decl.permissions.clone(),
				),
				None => self.with_collection(decl.name.clone(), decl.owner),
			};
			if let Some(declared) = self.collections.get_mut(&decl.name) {
				declared.fields = decl.fields.clone();
				declared.decl = Some(decl.clone());
			}
		}
		if collections.0.iter().any(CollectionDecl::is_runtime_kept)
			&& let LayerStore::Store(space) = &self.user
			&& let Ok(ConnectedRuntime::SignedIn(partition)) =
				&self.runtime_tables
		{
			self.user = LayerStore::Store(SpaceRuntimeTables::over(
				space.clone(),
				partition.keeper(collections),
			));
		}
		self
	}

	/// The tables the user's records are kept in for good, `None` where they
	/// are kept only by the runtime's own choice ([`SavePlace`]).
	pub fn account_tables(&self) -> Option<&TableStore> {
		self.user_store().filter(|_| self.place.is_none())
	}

	/// These records under a session kept in `store`, which every write of
	/// the user's lands in.
	pub fn with_session(mut self, store: TableStore) -> Self {
		self.session = Some(store);
		self
	}

	/// These records with no session over the user's space, so a write lands there,
	/// ie discarding a patch an author adopted from it.
	pub fn without_session(mut self) -> Self {
		self.session = None;
		self
	}

	/// These records reading the user's home from `store`.
	pub fn with_home(mut self, store: TableStore) -> Self {
		self.home = Some(store);
		self
	}

	/// These records reading the user's public repo from `store`.
	pub fn with_public(mut self, store: TableStore) -> Self {
		self.public = Some(LayerStore::Store(store));
		self
	}

	/// These records with `granted` of the user's public repo, authorized
	/// where the user signed in rather than in their home.
	pub fn with_public_granted(mut self, granted: PublicGrant) -> Self {
		self.public_granted = Some(granted);
		self
	}

	/// These records requested by `package`, whose authorization the
	/// user's home holds, its requirement and branch dropped since an
	/// authorization follows a package across its releases.
	pub fn with_package_address(mut self, package: &PackageAddress) -> Self {
		self.package_address = Some(package.unpinned());
		self
	}

	/// These records creating the user's space as following `upstream` on its
	/// first write.
	pub fn with_upstream(mut self, upstream: UpstreamRecord) -> Self {
		self.upstream = Some(upstream);
		self
	}

	/// These records with the named `collection` declared `owner`'s.
	pub fn with_collection(mut self, collection: Nsid, owner: Owner) -> Self {
		self.collections.insert(collection, Declared {
			owner,
			decl: None,
			seed: None,
			fields: None,
			requested: None,
		});
		self
	}

	/// These records with the named `collection`, the user's and defined by
	/// another, living in `from` and reached by the `permissions` the
	/// package requests.
	pub fn with_permissions(
		mut self,
		collection: Nsid,
		from: CollectionSource,
		permissions: Vec<Permission>,
	) -> Self {
		self.collections.insert(collection, Declared {
			owner: Owner::User,
			decl: None,
			seed: None,
			fields: None,
			requested: Some(Requested { from, permissions }),
		});
		self
	}

	/// These records with the declared `collection`'s records validated
	/// against `fields` as they are read and written.
	///
	/// ## Errors
	/// Errors when nothing declares the collection.
	pub fn with_fields(
		mut self,
		collection: &Nsid,
		fields: ValueSchema,
	) -> Result<Self> {
		self.declared_mut(collection)?.fields = Some(fields);
		self.xok()
	}

	/// These records with the declared `collection` seeded by `seed`.
	///
	/// ## Errors
	/// Errors when nothing declares the collection.
	pub fn with_seed(mut self, collection: &Nsid, seed: Seed) -> Result<Self> {
		self.declared_mut(collection)?.seed = Some(seed);
		self.xok()
	}

	fn declared_mut(&mut self, collection: &Nsid) -> Result<&mut Declared> {
		self.collections.get_mut(collection).ok_or_else(|| {
			bevyhow!("`{collection}` is given, and nothing declares it")
		})
	}

	/// The fields the named record `id` is validated against, `None` for an
	/// inline record or a collection given none.
	fn fields(&self, id: &RecordId) -> Option<&ValueSchema> {
		match id {
			RecordId::Inline { .. } => None,
			RecordId::Named { collection, .. } => self
				.collections
				.get(collection)
				.and_then(|declared| declared.fields.as_ref()),
		}
	}

	/// Whether `other` writes the user's records into this very store.
	pub fn same_user(&self, other: &Self) -> bool {
		match (self.user_writes(), other.user_writes()) {
			(Some(a), Some(b)) => a.same(b),
			_ => false,
		}
	}

	/// Whether `other` writes the record `id` to the very place these do, the
	/// package's tables for one of its own, so a write of it through either is
	/// one of the same record. One kept in memory is its entity's alone, while
	/// one with nowhere to live is refused by either alike.
	pub fn same_place(&self, id: &RecordId, other: &Self) -> bool {
		match (self.kept_in(id), other.kept_in(id)) {
			(Some(a), Some(b)) => a.same(b),
			(None, None) => !self.in_memory(id) && !other.in_memory(id),
			_ => false,
		}
	}

	/// The store a write of `id` lands in, `None` where it has none.
	fn kept_in(&self, id: &RecordId) -> Option<&TableStore> {
		let kept = match self.requested(id) {
			Some((_, requested)) => match requested.from {
				CollectionSource::Home => return self.home.as_ref(),
				CollectionSource::Public => self.public.as_ref()?,
			},
			None if self.owner(id).ok()? == Owner::Package => &self.package,
			None => return self.user_writes(),
		};
		match kept {
			LayerStore::Store(store) => Some(store),
			_ => None,
		}
	}

	/// The store a write of the user's lands in: the session where one
	/// scopes these records, else the user's space.
	fn user_writes(&self) -> Option<&TableStore> {
		match (&self.session, &self.user) {
			(Some(session), _) => Some(session),
			(None, LayerStore::Store(store)) => Some(store),
			_ => None,
		}
	}

	/// Who owns `id`: an inline record is its user's, a named one what its
	/// collection declares.
	pub fn owner(&self, id: &RecordId) -> Result<Owner> {
		match id {
			RecordId::Inline { .. } => Owner::User.xok(),
			RecordId::Named { collection, .. } => self
				.collections
				.get(collection)
				.map(|declared| declared.owner)
				.ok_or_else(|| {
					bevyhow!(
						"the record `{id}` is of `{collection}`, a collection \
						 nothing declares"
					)
				}),
		}
	}

	/// Whether `id` lives on its entity alone, nothing designating a store
	/// for its owner's records and no session scoping it.
	pub fn in_memory(&self, id: &RecordId) -> bool {
		self.requested(id).is_none()
			&& self.owner(id).is_ok_and(|owner| {
				matches!(self.store_of(owner), LayerStore::Memory)
					&& !(owner == Owner::User && self.session.is_some())
			})
	}

	/// The layer a write of `id` lands in, the user's home for a collection of
	/// the user's there another defined.
	///
	/// ## Errors
	/// Errors when nothing declares its collection, or it lives in the user's public
	/// repo, which is no layer.
	pub fn layer(&self, id: &RecordId) -> Result<Layer> {
		if let Some((collection, requested)) = self.requested(id) {
			return match requested.from {
				CollectionSource::Home => Layer::Home.xok(),
				CollectionSource::Public => bevybail!(
					"`{collection}` lives in the user's public repo, which is no layer"
				),
			};
		}
		match (self.owner(id)?, &self.session) {
			(Owner::Package, _) => Layer::Package,
			(Owner::User, Some(_)) => Layer::Session,
			(Owner::User, None) => Layer::User,
		}
		.xok()
	}

	/// The value stored for `id`, `None` where its layers answered they hold
	/// nothing: for an inline record what was set over its default, for a
	/// named one the record itself, neither completed nor validated. A
	/// user's record reads the user's space, then the session over it.
	pub async fn stored(
		&self,
		id: &RecordId,
	) -> Result<Option<Value>, RecordFailure> {
		if let Some((_, requested)) = self.requested(id) {
			return self.stored_requested(id, requested, false).await;
		}
		let mut value = self.stored_below(id).await?;
		if let Some(session) = self.session_of(id)?
			&& let Some(over) = self.read_row(session, id).await?
		{
			match &mut value {
				Some(value) => value.merge(over),
				None => value = Some(over),
			}
		}
		value.xok()
	}

	/// What the owner's own layer stores for `id`, its seed read through
	/// where it is still unseeded, a package's own as anyone reads it, so
	/// without what its moderators took down.
	async fn stored_below(
		&self,
		id: &RecordId,
	) -> Result<Option<Value>, RecordFailure> {
		let (table, key) = Self::table_key(id);
		self.check_unnamed(&table, Some(&key))
			.map_err(|err| self.unanswered(id, err.into()))?;
		if let Some(granted) = self.granted(id, &table).await? {
			return granted
				.read(&key)
				.await
				.map_err(|err| self.unanswered(id, err))?
				.map(|record| record.value)
				.xok();
		}
		if let Some(moderated) = self.moderated(id, &table).await?
			&& moderated.is_taken_down(&key).await.map_err(|err| {
				self.failure(id, RecordFailureKind::Unreadable, err)
			})? {
			return Ok(None);
		}
		let store = match self.store_of(self.resolved_owner(id)?) {
			LayerStore::Store(store) => store,
			// kept on its entity, in a session or not at all, never in a
			// store below
			LayerStore::Memory | LayerStore::Unkept(_) => return Ok(None),
			_ => self.store(id)?,
		};
		if let Some(value) = self.read_row(store, id).await? {
			return value.xsome().xok();
		}
		self.reading_seed(store, &table)
			.await
			.map_err(|err| self.unanswered(id, err))?
			.and_then(|seed| {
				seed.records
					.iter()
					.find(|(seeded, _)| *seeded == key)
					.map(|(_, record)| record.clone())
			})
			.xok()
	}

	/// The package's own `collection`, that of `id`, as the caller's grants
	/// let it be read here, `None` where there is nothing to check, the
	/// package's own process reading all of it and anyone a collection granted
	/// to them, or a server asked checks for itself.
	async fn granted(
		&self,
		id: &RecordId,
		collection: &Nsid,
	) -> Result<Option<RecordWriter>, RecordFailure> {
		let is_anyones = self
			.collections
			.get(collection)
			.and_then(|declared| declared.decl.as_ref())
			.is_some_and(|decl| decl.grants.read.contains(&Grantee::Anyone));
		match is_anyones || self.caller == Caller::Package {
			true => None.xok(),
			false => self.kept_here(id, collection).await,
		}
	}

	/// Refuse a read of the package's own `collection`, its record `key` or the
	/// whole of it, that would be asked of its server as nobody where its
	/// grants let nobody unnamed read it: the server's own answer, without
	/// asking. A page just signed out of reads what it still shows once more,
	/// before it lets go of it.
	///
	/// The grants are those of the package as opened here, so one opened
	/// before its package let everyone read shows them once opened again.
	///
	/// ## Errors
	/// Errors with the [`GrantRefusal`] naming who reads it.
	fn check_unnamed(
		&self,
		collection: &Nsid,
		key: Option<&Rkey>,
	) -> Result<(), GrantRefusal> {
		let decl = self
			.collections
			.get(collection)
			.and_then(|declared| declared.decl.as_ref())
			.filter(|decl| decl.is_package_kept());
		match (&self.package_client, decl) {
			(Some(client), Some(decl))
				if client.reader(collection) == Caller::Anonymous =>
			{
				decl.grants.check_read(collection, key, &GrantContext {
					caller: &Caller::Anonymous,
					author: None,
					access: &CallerAccess::None,
				})
			}
			_ => Ok(()),
		}
	}

	/// What the package's server, reached through `client`, last answered
	/// beside the record `key` of `collection`, asked now where it has not
	/// been and may be.
	async fn known_through(
		&self,
		client: &RecordsClient,
		collection: &Nsid,
		key: Option<&Rkey>,
	) -> Result<KnownRecord> {
		self.check_unnamed(collection, key)?;
		client.known(collection, key).await
	}

	/// The writer of the package's own `collection`, that of `id`, where
	/// something of it may be taken down and this process, not a server
	/// asked, is who leaves that out.
	async fn moderated(
		&self,
		id: &RecordId,
		collection: &Nsid,
	) -> Result<Option<RecordWriter>, RecordFailure> {
		self.kept_here(id, collection)
			.await?
			.filter(RecordWriter::is_moderated)
			.xok()
	}

	/// The writer of `collection`, that of `id`, where the package keeps it
	/// itself, in tables this process holds.
	async fn kept_here(
		&self,
		id: &RecordId,
		collection: &Nsid,
	) -> Result<Option<RecordWriter>, RecordFailure> {
		if self.package_client.is_some()
			|| !self
				.collections
				.get(collection)
				.and_then(|declared| declared.decl.as_ref())
				.is_some_and(CollectionDecl::is_package_kept)
			|| !matches!(self.package, LayerStore::Store(_))
		{
			return Ok(None);
		}
		self.package_writer(collection)
			.await
			.map_err(|err| self.unanswered(id, err))?
			.xsome()
			.xok()
	}

	/// What the caller is in the package's space, asked where `collection`, or
	/// the one labeling its rows, grants its members or a role a verb: whoever
	/// labels what was taken down reads it. Said already where a server serves
	/// a request ([`with_caller`](Self::with_caller)), and nothing where no
	/// space is given ([`with_space`](Self::with_space)).
	async fn caller_access(&self, collection: &Nsid) -> Result<CallerAccess> {
		let needs_access = || {
			self.collections
				.values()
				.filter_map(|declared| declared.decl.as_ref())
				.any(|decl| {
					(decl.name == *collection
						|| decl.labels.as_ref() == Some(collection))
						&& decl.grants.needs_access()
				})
		};
		match (&self.access, self.caller.did(), &self.space) {
			(CallerAccess::None, Some(did), Some(space)) if needs_access() => {
				space.access(did).await
			}
			(access, ..) => access.clone().xok(),
		}
	}

	/// What was taken out of the package's own `collection`.
	async fn takedowns(&self, collection: &Nsid) -> Result<RowTakedowns> {
		RowTakedowns {
			labels: self
				.collections
				.values()
				.filter_map(|declared| declared.decl.as_ref())
				.find(|decl| decl.labels.as_ref() == Some(collection))
				.cloned(),
			accounts: match &self.space {
				Some(space) => space.takedowns().await?,
				None => default(),
			},
		}
		.xok()
	}

	/// The session `id` is read from and written to, a user's record alone.
	fn session_of(
		&self,
		id: &RecordId,
	) -> Result<Option<&TableStore>, RecordFailure> {
		match self.resolved_owner(id)? {
			Owner::User if self.requested(id).is_some() => None,
			Owner::User => self.session.as_ref(),
			Owner::Package => None,
		}
		.xok()
	}

	/// Who owns `id`, failing it `unresolved` where nothing declares its
	/// collection.
	fn resolved_owner(&self, id: &RecordId) -> Result<Owner, RecordFailure> {
		self.owner(id).map_err(|err| {
			RecordFailure::new(
				id.clone(),
				Owner::default(),
				RecordFailureKind::Unresolved,
				err,
			)
		})
	}

	/// The row `store` holds for `id` as written, its wire form.
	async fn raw_row(
		&self,
		store: &TableStore,
		id: &RecordId,
	) -> Result<Option<Value>, RecordFailure> {
		let (table, key) = Self::table_key(id);
		store
			.get(table.as_str(), key)
			.await
			.map_err(|err| self.unanswered(id, err))?
			.map(|row| row.into_row().into_json_form())
			.xok()
	}

	/// The value `store` holds as the row of `id`, neither completed nor
	/// validated.
	async fn read_row(
		&self,
		store: &TableStore,
		id: &RecordId,
	) -> Result<Option<Value>, RecordFailure> {
		let Some(row) = self.raw_row(store, id).await? else {
			return Ok(None);
		};
		Self::decode(id, row)
			.map_err(|err| {
				self.failure(id, RecordFailureKind::Unreadable, err)
			})?
			.xsome()
			.xok()
	}

	/// The row stored for `id` as written, its wire form, `None` where its
	/// layer answered it holds nothing: what an export answers.
	pub async fn row(
		&self,
		id: &RecordId,
	) -> Result<Option<Value>, RecordFailure> {
		match self.requested(id) {
			Some((_, requested)) => {
				self.stored_requested(id, requested, true).await
			}
			None => {
				let (table, key) = Self::table_key(id);
				self.check_unnamed(&table, Some(&key))
					.map_err(|err| self.unanswered(id, err.into()))?;
				self.raw_row(self.store(id)?, id).await
			}
		}
	}

	/// The value a row of `id` holds, its `$type` dropped.
	fn decode(id: &RecordId, row: Value) -> Result<Value> {
		let value = AtprotoValue::from_wire(row)?.decode();
		match id.target() {
			Some(_) => Self::inline_set(PatchRecord::read(
				&Self::table_key(id).1,
				value,
			)?)?,
			None => Self::without_type(value),
		}
		.xok()
	}

	/// `value` less its `$type` and the creator its single writer keeps
	/// beside a package's record ([`StoredRecord::AUTHOR`]).
	fn without_type(mut value: Value) -> Value {
		if let Value::Map(map) = &mut value {
			map.remove("$type");
			map.remove(StoredRecord::AUTHOR);
		}
		value
	}

	/// The record `id`, `default` completed by what is stored over it, so a
	/// record nothing wrote answers the default its declaration gives and a
	/// read writes nothing.
	pub async fn get(
		&self,
		id: &RecordId,
		default: Value,
	) -> Result<Value, RecordFailure> {
		let stored = self.stored(id).await?;
		self.complete(id, default, stored).await
	}

	/// `stored` laid over `default` as the record `id` reads: a named record
	/// whose fields are given with the keys they no longer declare hidden, and
	/// refused `invalid` where they refuse what is left, naming the field.
	pub async fn complete(
		&self,
		id: &RecordId,
		default: Value,
		stored: Option<Value>,
	) -> Result<Value, RecordFailure> {
		let mut value = default;
		if let Some(stored) = stored {
			value.merge(stored);
		}
		self.hide_undeclared(id, &mut value);
		if let Some(fields) = self.fields(id) {
			self.validate(id, fields, &mut value).await?;
		}
		value.xok()
	}

	/// Refuse `value` `invalid` where `fields` refuse it, a key they do not
	/// declare no refusal.
	async fn validate(
		&self,
		id: &RecordId,
		fields: &ValueSchema,
		value: &mut Value,
	) -> Result<(), RecordFailure> {
		let found = fields
			.validate_stored_in(SchemaResolver::default(), value)
			.await;
		match found.refused.is_empty() {
			true => Ok(()),
			false => Err(self.failure(
				id,
				RecordFailureKind::Invalid,
				found
					.refused
					.iter()
					.map(ToString::to_string)
					.collect::<Vec<_>>()
					.join("; "),
			)),
		}
	}

	/// Drop each key of `value` that the fields of the record `id` do not
	/// declare, so a removed field's key is read by nothing.
	pub fn hide_undeclared(&self, id: &RecordId, value: &mut Value) {
		if let Some(fields) = self.fields(id) {
			Self::hide_undeclared_by(fields, value);
		}
	}

	/// [`hide_undeclared`](Self::hide_undeclared)'s, through nested groups.
	fn hide_undeclared_by(fields: &ValueSchema, value: &mut Value) {
		let (ValueSchema::Struct(schema), Value::Map(map)) = (fields, value)
		else {
			return;
		};
		if !schema.allow_additional {
			map.0.retain(|key, _| {
				schema.fields.iter().any(|field| field.key == *key)
			});
		}
		for field in &schema.fields {
			if let Some(child) = map.0.get_mut(field.key.as_str()) {
				Self::hide_undeclared_by(&field.schema, child);
			}
		}
	}

	/// The failure of `id` as `kind`, its layer its owner's.
	fn failure(
		&self,
		id: &RecordId,
		kind: RecordFailureKind,
		message: impl core::fmt::Display,
	) -> RecordFailure {
		RecordFailure::new(
			id.clone(),
			self.owner(id).unwrap_or_default(),
			kind,
			message,
		)
	}

	/// The failure of `id` whose layer raised `err`: refused by a grant the
	/// caller does not hold, else not answered, who holds it going unread
	/// ([`GrantRefusalKind::Unread`]) being no answer either.
	fn unanswered(&self, id: &RecordId, err: BevyError) -> RecordFailure {
		let kind = match GrantRefusal::is_settled(&err) {
			true => RecordFailureKind::Refused,
			false => RecordFailureKind::Unreachable,
		};
		self.failure(id, kind, err)
	}

	/// Where `id` stands across the layers ([`RecordState`]): an inline
	/// record's default is the release's, a named record's upstream its
	/// seed, and the user's what the user's space or the session holds.
	pub async fn state(
		&self,
		id: &RecordId,
	) -> Result<RecordState, RecordFailure> {
		if self.requested(id).is_some() {
			return match self.stored(id).await? {
				Some(_) => RecordState::Local,
				None => RecordState::Absent,
			}
			.xok();
		}
		let upstream = match id {
			RecordId::Inline { .. } => Some(Value::Null),
			RecordId::Named { .. } => self.seeded(id),
		};
		let mut local = None;
		for store in self.local_stores(id)? {
			if let Some(value) = self.read_row(store, id).await? {
				local = Some(value);
			}
		}
		match (upstream, local) {
			(None, None) => RecordState::Absent,
			(Some(_), None) => RecordState::Upstream,
			(None, Some(_)) => RecordState::Local,
			// a seed record copied by the first write and left alone
			(Some(upstream), Some(local)) if upstream == local => {
				RecordState::Upstream
			}
			(Some(_), Some(_)) => RecordState::Changed,
		}
		.xok()
	}

	/// The stores of the user's own layers `id` may be held in, the user's space then the
	/// session.
	fn local_stores(
		&self,
		id: &RecordId,
	) -> Result<Vec<&TableStore>, RecordFailure> {
		let mut stores = Vec::new();
		match self.resolved_owner(id)? {
			Owner::Package => {}
			Owner::User => {
				if let LayerStore::Store(store) = &self.user {
					stores.push(store);
				}
				stores.extend(self.session.as_ref());
			}
		}
		stores.xok()
	}

	/// Write `value` as the record `id`, for an inline record what the user
	/// set over its default, a named one whose fields are given refused
	/// `invalid` before the store sees it where they refuse it. A key the
	/// fields do not declare is written as it is, so one a newer release
	/// declares survives a write by an older one.
	pub async fn put(&self, id: &RecordId, value: Value) -> Result {
		self.put_over(id, value, None).await
	}

	/// Put back the record `id`, removed a moment ago, as it was stored: an
	/// undo is no new record, so `value` is held to none of its fields, which
	/// may have changed since it was written. The package's own is let back by
	/// its [`RecordWriter`], for whoever may create there.
	///
	/// ## Errors
	/// Errors with a `409` where a record is held there, never written over, and as
	/// [`apply`](Self::apply) does.
	pub async fn restore(&self, id: &RecordId, value: Value) -> Result {
		if self.stored(id).await?.is_some() {
			return Err(HttpError::new(
				StatusCode::CONFLICT,
				format!("`{id}` is held already, so nothing is put back there"),
			)
			.into());
		}
		let version = self.user_version(id).await?;
		self.apply_over(vec![LayerWrite::Put(id.clone(), value)], version)
			.await
	}

	/// [`put`](Self::put) over the row `precondition` holds of, where it is
	/// given ([`user_version`](Self::user_version)).
	async fn put_over(
		&self,
		id: &RecordId,
		value: Value,
		precondition: Option<Precondition>,
	) -> Result {
		if let Some(fields) = self.fields(id) {
			self.validate(id, fields, &mut value.clone()).await?;
		}
		self.apply_over(vec![LayerWrite::Put(id.clone(), value)], precondition)
			.await
	}

	/// Write `next` as the record `id` for whoever last read it as `read`
	/// ([`RecordRead`]): a sync or another tab may have changed it
	/// since, so what is written of a record of the user's is what they
	/// changed, laid over what is there now, a declared collection's by its
	/// fields ([`RecordOp::merge`]) and any other field by field
	/// ([`Map::merge_three_way`]), what they added to the end of a list added
	/// to the one there now. Of a package's, which others change too, it
	/// is the verbs that change `read` into `next` ([`RecordOp::diff`]), so a
	/// page left open undoes no field it left alone. A draft's is written
	/// whole.
	///
	/// ## Errors
	/// Errors as [`put`](Self::put) and [`remove`](Self::remove) do, and with
	/// [`RemovedMeanwhile`] where a package's record was held when it was read
	/// and is no longer, so an edit brings back for nobody what another person
	/// removed.
	pub async fn change_from(
		&self,
		id: &RecordId,
		read: impl Into<RecordRead>,
		next: Option<Value>,
	) -> Result {
		let RecordRead {
			value: read,
			is_held,
		} = read.into();
		let read = read.as_ref();
		if let (Layer::Package, Some(decl), Some(_)) =
			(self.layer(id)?, self.decl(id), read)
		{
			match (self.stored(id).await?.is_some(), is_held) {
				(true, _) => {
					return self
						.change(id, RecordOp::diff(decl, read, next.as_ref())?)
						.await;
				}
				(false, true) if next.is_some() => {
					return Err(RemovedMeanwhile(id.clone()).into());
				}
				// one shown by its defaults alone is created by its first
				// write
				(false, _) => {}
			}
		}
		ConflictRetry::default()
			.run(|| async {
				let version = self.user_version(id).await?;
				let held = match &version {
					Some(Precondition::Matches(_)) => self.stored(id).await?,
					// one setting nothing is kept as none, so what another tab
					// unset stays so
					Some(_) if id.is_inline() && read.is_some() => {
						Value::Map(default()).xsome()
					}
					_ => None,
				};
				let value = match held {
					Some(held) if Some(&held) != read => {
						self.merged(id, read, next.as_ref(), held)?
					}
					_ => next.clone(),
				};
				match value {
					Some(value) => self.put_over(id, value, version).await,
					None => self.remove(id).await,
				}
			})
			.await
	}

	/// `shown`, an edit of the record `id` made over its `default` while it was
	/// being read, made over `read` instead: each counter moved from what is
	/// there and each other field set over it. `None` where nothing declares
	/// its collection here, or they do not merge.
	pub fn rebased(
		&self,
		id: &RecordId,
		default: &Value,
		shown: &Value,
		read: &Value,
	) -> Option<Value> {
		self.decl(id).and_then(|decl| {
			RecordOp::merge(decl, Some(default), shown, read, true).ok()
		})
	}

	/// `held`, what is stored of `id`, with what was changed between `read`
	/// and `next` laid over it, `None` where nothing is left: an inline record
	/// holds what is set over its default, so one setting nothing is none.
	fn merged(
		&self,
		id: &RecordId,
		read: Option<&Value>,
		next: Option<&Value>,
		held: Value,
	) -> Result<Option<Value>> {
		if let (Some(decl), Some(next)) = (self.decl(id), next) {
			return RecordOp::merge(decl, read, next, &held, true).map(Some);
		}
		let unset = Map::default();
		let (next, Value::Map(held)) = (
			match next {
				None if id.is_inline() => &unset,
				Some(Value::Map(next)) => next,
				next => return next.cloned().xok(),
			},
			&held,
		) else {
			return next.cloned().xok();
		};
		let read = read.and_then(|read| read.as_map().ok());
		let mut merged = Map::merge_three_way(read, next, held, true);
		// what was added to a list stays an addition to the one there now
		for (key, next) in next.iter() {
			let read = read.and_then(|read| read.0.get(key));
			if let Some(list) = held
				.0
				.get(key)
				.and_then(|held| Self::appended(read, next, held))
			{
				merged.insert(key.clone(), list);
			}
		}
		(!merged.is_empty() || !id.is_inline())
			.then_some(Value::Map(merged))
			.xok()
	}

	/// The list `held` with what `next` added to the end of `read`, `None`
	/// where it is no list or did anything else to it. One neither had read
	/// began the same for both, so what they still share is what it began as.
	///
	/// For a write alone, made once: a sync merges what it may have merged
	/// before, which would add it twice.
	fn appended(
		read: Option<&Value>,
		next: &Value,
		held: &Value,
	) -> Option<Value> {
		let (Value::List(next), Value::List(held)) = (next, held) else {
			return None;
		};
		let added = match read {
			Some(Value::List(read)) => next.strip_prefix(read.as_slice())?,
			Some(_) => return None,
			None => {
				let shared = next
					.iter()
					.zip(held)
					.take_while(|(next, held)| next == held)
					.count();
				&next[shared..]
			}
		};
		held.iter()
			.chain(added)
			.cloned()
			.collect::<Vec<_>>()
			.xmap(Value::List)
			.xsome()
	}

	/// What a write of `id` made from what is read now rests on, where it
	/// lands in the user's own space on this device, their home or their
	/// public repo, which a sync or another tab writes too. `None` anywhere
	/// else.
	async fn user_version(
		&self,
		id: &RecordId,
	) -> Result<Option<Precondition>> {
		let store = match self.requested(id) {
			Some(_) if self.is_signed_out(&Self::table_key(id).0) => {
				return Ok(None);
			}
			Some((_, requested)) => self.source_store(requested.from)?,
			None if self.layer(id)? != Layer::User => return Ok(None),
			None => match self.user_store() {
				Some(store) => store,
				None => return Ok(None),
			},
		};
		let (table, key) = Self::table_key(id);
		store
			.get(table.as_str(), key)
			.await?
			.as_ref()
			.map(StoredRow::cid)
			.xmap(Precondition::over)
			.xsome()
			.xok()
	}

	/// Remove the record `id` from the layer its writes land in, its reads
	/// answering what the layers below hold again. Nothing is left behind
	/// to say it was removed, so a record only a layer below holds, a
	/// release's default, a seed's record copied into the user's space before a
	/// session, cannot be removed from above it.
	///
	/// ## Errors
	/// Errors when only a layer below the one written holds `id`, and as
	/// [`apply`](Self::apply) does.
	pub async fn remove(&self, id: &RecordId) -> Result {
		if self.requested(id).is_some() {
			return self.apply(vec![LayerWrite::Remove(id.clone())]).await;
		}
		let layer = self.layer(id)?;
		// held where the write lands, a seed read through there included,
		// and bytes that read as no value held all the same, so a reset
		// removes them
		let held = match layer {
			Layer::Session => {
				self.raw_row(self.write_store(id)?, id).await?.is_some()
			}
			_ => match self.stored_below(id).await {
				Ok(stored) => stored.is_some(),
				Err(failure)
					if failure.kind == RecordFailureKind::Unreadable =>
				{
					true
				}
				Err(failure) => return Err(failure.into()),
			},
		};
		if !held {
			if self.stored(id).await?.is_some() {
				bevybail!(
					"the record `{id}` is held only below the {layer:?} layer \
					 written, which nothing written there removes"
				);
			}
			return OK;
		}
		self.apply(vec![LayerWrite::Remove(id.clone())]).await
	}

	/// Write a session's value of `id` to its owner's layer and drop it from
	/// the session: an explicit save, the one way a session value stays.
	///
	/// ## Errors
	/// Errors when no session scopes these records, and as
	/// [`apply`](Self::apply) does.
	pub async fn save(&self, id: &RecordId) -> Result {
		let Some(session) = self.session_of(id)? else {
			bevybail!("the record `{id}` is in no session to save from");
		};
		let Some(value) = self.read_row(session, id).await? else {
			return OK;
		};
		let below = Self {
			session: None,
			..self.clone()
		};
		let mut saved = below.stored(id).await?.unwrap_or(Value::Null);
		saved.merge(value);
		below.put(id, saved).await?;
		session
			.apply(vec![Self::table_write(LayerWrite::Remove(id.clone()))?])
			.await
	}

	/// Move the named record `from` to `to`, a key of the same collection:
	/// its value put under `to` and `from` removed in one apply of its
	/// owner's layer, so the two land together or not at all, and a
	/// session's unsaved value of it moved with it in a second, the session
	/// being a layer of its own.
	///
	/// ## Errors
	/// Errors when either is no named record or they name two collections,
	/// when `to` is held already, a rename never overwriting, when nothing
	/// holds `from`, and as [`apply`](Self::apply) does.
	pub async fn rename(&self, from: &RecordId, to: &RecordId) -> Result {
		let (
			RecordId::Named {
				collection: from_collection,
				..
			},
			RecordId::Named {
				collection: to_collection,
				..
			},
		) = (from, to)
		else {
			bevybail!(
				"`{from}` is renamed `{to}`, and only a named record has a key \
				 to rename"
			);
		};
		if from_collection != to_collection {
			bevybail!(
				"`{from}` is renamed `{to}`, a record of another collection"
			);
		}
		if from == to {
			return OK;
		}
		if self.stored(to).await?.is_some() {
			bevybail!("`{to}` is held already, and a rename never overwrites");
		}
		let below = Self {
			session: None,
			..self.clone()
		};
		let held = below.stored_below(from).await?;
		let drafted = match self.session_of(from)? {
			Some(session) => self.read_row(session, from).await?,
			None => None,
		};
		if held.is_none() && drafted.is_none() {
			bevybail!("nothing holds `{from}` to rename");
		}
		if let Some(value) = held {
			below
				.apply(vec![
					LayerWrite::Put(to.clone(), value),
					LayerWrite::Remove(from.clone()),
				])
				.await?;
		}
		if let Some(value) = drafted {
			self.apply(vec![
				LayerWrite::Put(to.clone(), value),
				LayerWrite::Remove(from.clone()),
			])
			.await?;
		}
		OK
	}

	/// The record its collection's seed gives `id`, `None` for one seeded no
	/// such record.
	fn seeded(&self, id: &RecordId) -> Option<Value> {
		let RecordId::Named { collection, .. } = id else {
			return None;
		};
		let (_, key) = Self::table_key(id);
		self.collections
			.get(collection)?
			.seed
			.as_ref()?
			.records
			.iter()
			.find(|(seeded, _)| *seeded == key)
			.map(|(_, record)| record.clone())
	}

	/// Put `id` back as upstream holds it, every edit its user made of it,
	/// saved and unsaved, gone: an inline record's patch removed, a seeded
	/// one written as its seed.
	///
	/// ## Errors
	/// Errors when `id` is a record its user created, which upstream does
	/// not hold, and as [`apply`](Self::apply) does.
	pub async fn revert(&self, id: &RecordId) -> Result {
		let seeded = self.seeded(id);
		if matches!(id, RecordId::Named { .. }) && seeded.is_none() {
			bevybail!(
				"the record `{id}` is its user's own, which is deleted \
				 rather than reverted"
			);
		}
		self.discard(id).await?;
		let below = self.clone().without_session();
		match seeded {
			Some(seeded) => below.put(id, seeded).await,
			None => below.remove(id).await,
		}
	}

	/// Drop the session's unsaved value of `id`, where one scopes it, so it
	/// reads what its owner's layer holds again: one record's discard.
	///
	/// ## Errors
	/// Errors as [`apply`](Self::apply) does.
	pub async fn discard(&self, id: &RecordId) -> Result {
		let Some(session) = self.session_of(id)? else {
			return OK;
		};
		if self.raw_row(session, id).await?.is_none() {
			return OK;
		}
		session
			.apply(vec![Self::table_write(LayerWrite::Remove(id.clone()))?])
			.await
	}

	/// Whether the session holds `id`, a write of it not yet saved to its
	/// owner's layer: what a draft marks unsaved.
	pub async fn is_drafted(
		&self,
		id: &RecordId,
	) -> Result<bool, RecordFailure> {
		match self.session_of(id)? {
			Some(session) => self.raw_row(session, id).await?.is_some().xok(),
			None => false.xok(),
		}
	}

	/// Every record the session holds, inline and of each collection
	/// declared the user's, by its name: what a draft saves or discards. Empty
	/// where no session scopes these records.
	///
	/// ## Errors
	/// Errors when the session's tables cannot be scanned, or hold a row
	/// that names no record.
	pub async fn drafted(&self) -> Result<Vec<RecordId>> {
		let Some(session) = &self.session else {
			return Vec::new().xok();
		};
		let mut ids = Self::inline_ids(session).await?;
		for collection in self
			.collections
			.iter()
			.filter(|(_, declared)| declared.owner == Owner::User)
			.map(|(collection, _)| collection.clone())
			.collect::<Vec<_>>()
		{
			ids.extend(
				self.scan(session, &collection)
					.await?
					.into_iter()
					.map(|(key, _)| RecordId::named(collection.clone(), key)),
			);
		}
		ids.xok()
	}

	/// Every record of `collection` by key, the session's over the user's space's,
	/// each read as [`get`](Self::get) reads it, over its fields' defaults
	/// where they are given, so one row that fails is that row's failure and
	/// never the list's, and one of the package's own that its moderators
	/// took down is left out.
	pub async fn list(
		&self,
		collection: &Nsid,
	) -> Result<Vec<(Rkey, Result<Value, RecordFailure>)>, RecordFailure> {
		self.list_read(collection)
			.await?
			.into_iter()
			.map(|(key, read)| (key, read.map(|read| read.value)))
			.collect::<Vec<_>>()
			.xok()
	}

	/// Every record of `collection` as [`list`](Self::list) answers them,
	/// each beside its row as stored, so what shows a list reads no record of
	/// it again.
	pub async fn list_read(
		&self,
		collection: &Nsid,
	) -> Result<Vec<(Rkey, Result<RowRead, RecordFailure>)>, RecordFailure> {
		let all = RecordId::named(collection.clone(), Rkey::SELF);
		if self.is_signed_out(collection) {
			return Vec::new().xok();
		}
		if let Some((_, requested)) = self.requested(&all) {
			let store = self
				.requested_store(&all, requested, PermissionAction::Read)
				.await?;
			let rows = self.scan(store, collection).await?;
			return self.completed(collection, rows).await;
		}
		self.check_unnamed(collection, None)
			.map_err(|err| self.unanswered(&all, err.into()))?;
		if let Some(granted) = self.granted(&all, collection).await? {
			let rows = granted
				.list()
				.await
				.map_err(|err| self.unanswered(&all, err))?
				.into_iter()
				.map(|record| (record.key, Ok(record.value)))
				.collect();
			return self.completed(collection, rows).await;
		}
		let mut rows = match self.store_of(self.resolved_owner(&all)?) {
			// nothing keeps the user's here, a server's page ie, so none is
			// known, as a read of one answers
			LayerStore::Memory | LayerStore::Unkept(_) => Vec::new(),
			_ => {
				let store = self.store(&all)?;
				let mut rows = self.scan(store, collection).await?;
				if rows.is_empty()
					&& let Some(seed) = self
						.reading_seed(store, collection)
						.await
						.map_err(|err| self.unanswered(&all, err))?
				{
					rows = seed
						.records
						.iter()
						.map(|(key, record)| (key.clone(), Ok(record.clone())))
						.collect();
				}
				if !rows.is_empty()
					&& let Some(moderated) =
						self.moderated(&all, collection).await?
				{
					let down = moderated
						.taken_down()
						.await
						.map_err(|err| self.unanswered(&all, err))?;
					rows.retain(|(key, _)| !down.contains(key));
				}
				rows
			}
		};
		let mut drafted = HashSet::<Rkey>::default();
		if let Some(session) = self.session_of(&all)? {
			for (key, over) in self.scan(session, collection).await? {
				drafted.insert(key.clone());
				match rows.iter_mut().find(|(held, _)| *held == key) {
					Some((_, held)) => match over {
						Ok(over) => {
							if let Ok(value) = held {
								value.merge(over);
							}
						}
						Err(failure) => *held = Err(failure),
					},
					None => rows.push((key, over)),
				}
			}
			rows.sort_by(|(a, _), (b, _)| a.cmp(b));
		}
		let mut listed = self.completed(collection, rows).await?;
		for (key, read) in &mut listed {
			if let Ok(read) = read {
				read.is_drafted = drafted.contains(key);
			}
		}
		listed.xok()
	}

	/// Each of `rows` completed over its collection's defaults, as
	/// [`list`](Self::list) answers them.
	async fn completed(
		&self,
		collection: &Nsid,
		rows: Vec<(Rkey, Result<Value, RecordFailure>)>,
	) -> Result<Vec<(Rkey, Result<RowRead, RecordFailure>)>, RecordFailure> {
		let all = RecordId::named(collection.clone(), Rkey::SELF);
		let default = self
			.fields(&all)
			.map(ValueSchema::default_value)
			.unwrap_or_default();
		let mut listed = Vec::with_capacity(rows.len());
		for (key, value) in rows {
			let id = RecordId::named(collection.clone(), key.clone());
			let read = match value {
				Ok(stored) => self
					.complete(&id, default.clone(), Some(stored.clone()))
					.await
					.map(|value| RowRead {
						stored,
						value,
						is_drafted: false,
					}),
				Err(failure) => Err(failure),
			};
			listed.push((key, read));
		}
		listed.xok()
	}

	/// Every record `store` holds of `collection` by key, a row that does
	/// not decode that row's failure.
	async fn scan(
		&self,
		store: &TableStore,
		collection: &Nsid,
	) -> Result<Vec<(Rkey, Result<Value, RecordFailure>)>, RecordFailure> {
		let all = RecordId::named(collection.clone(), Rkey::SELF);
		let unreachable = |err| self.unanswered(&all, err);
		let mut records = Vec::new();
		let mut scan = Scan::default();
		loop {
			let page = store
				.scan(collection.as_str(), scan.clone())
				.await
				.map_err(unreachable)?;
			for row in page.rows {
				let (key, _, row) = row.into_parts();
				let key = Rkey::parse(key.as_str()).map_err(|err| {
					self.failure(&all, RecordFailureKind::Unreadable, err)
				})?;
				let id = RecordId::named(collection.clone(), key.clone());
				let value =
					Self::decode(&id, row.into_json_form()).map_err(|err| {
						self.failure(&id, RecordFailureKind::Unreadable, err)
					});
				records.push((key, value));
			}
			match page.cursor {
				Some(cursor) => scan.cursor = Some(cursor),
				None => return records.xok(),
			}
		}
	}

	/// Every patch the layers above the release hold, in layer order: the
	/// package's tables, the user's space and the session, each in key order, a row
	/// that reads as no patch skipped ([`read_patches`](Self::read_patches)).
	///
	/// ## Errors
	/// Errors when a layer cannot be listed.
	pub async fn patches(&self) -> Result<Vec<LayerPatch>> {
		let read = self.read_patches().await;
		if let Some(unlisted) = read.unlisted.first() {
			bevybail!("{unlisted}");
		}
		read.patches.xok()
	}

	/// Every row of the layers' patch tables, as [`patches`](Self::patches)
	/// orders them, each read as a patch or listed as unreadable, so one
	/// corrupt row never fails the rest of its layer. An author's patch,
	/// held on a branch, is the package's space's and never read here. A
	/// layer that cannot be listed is [`unlisted`](PatchRead::unlisted),
	/// never failing the others.
	pub async fn read_patches(&self) -> PatchRead {
		let mut read = PatchRead::default();
		let layers = [
			(Layer::Package, self.package_store()),
			(Layer::User, self.user_store()),
			(Layer::Session, self.session.as_ref()),
		];
		for (layer, store) in layers {
			let Some(store) = store else {
				continue;
			};
			// a layer listed whole or not at all, never half laid
			match Self::list_patch_rows(layer, store).await {
				Ok(listed) => {
					read.patches.extend(listed.patches);
					read.unreadable.extend(listed.unreadable);
				}
				Err(err) => read.unlisted.push(UnlistedLayer {
					layer,
					message: err.to_string().into(),
				}),
			}
		}
		read
	}

	/// Every row of `store`'s patch table, `layer`'s, each read as a patch
	/// or listed as unreadable.
	async fn list_patch_rows(
		layer: Layer,
		store: &TableStore,
	) -> Result<PatchRead> {
		let mut read = PatchRead::default();
		let mut scan = Scan::default();
		loop {
			let page = store
				.scan(PatchRecord::COLLECTION.as_str(), scan.clone())
				.await?;
			for row in page.rows {
				let (key, cid, row) = row.into_parts();
				match Self::read_patch(&key, row) {
					Ok((_, patch)) if patch.branch().is_some() => {}
					Ok((rkey, patch)) => read.patches.push(LayerPatch {
						layer,
						rkey,
						cid,
						patch,
					}),
					Err(err) => read.unreadable.push(UnreadablePatch {
						layer,
						key,
						cid,
						message: err.to_string().into(),
					}),
				}
			}
			match page.cursor {
				Some(cursor) => scan.cursor = Some(cursor),
				None => return read.xok(),
			}
		}
	}

	/// The patch a row of the patch table at `key` holds.
	fn read_patch(key: &TableKey, row: Row) -> Result<(Rkey, PatchRecord)> {
		let rkey = Rkey::parse(key.as_str())?;
		let value = AtprotoValue::from_wire(row.into_json_form())?.decode();
		let patch = PatchRecord::read(&rkey, value)?;
		(rkey, patch).xok()
	}

	/// The collection of the user's `id` is a record of and the permissions
	/// the package requests of it, where another package or app defined it.
	fn requested(&self, id: &RecordId) -> Option<(&Nsid, &Requested)> {
		match id {
			RecordId::Named { collection, .. } => self
				.collections
				.get_key_value(collection)
				.and_then(|(collection, declared)| {
					declared
						.requested
						.as_ref()
						.map(|requested| (collection, requested))
				}),
			RecordId::Inline { .. } => None,
		}
	}

	/// Whether `collection` lives in the public repo of a user nobody is
	/// signed in as here, ie a page as its server renders it, so it holds
	/// nothing to read and takes no write.
	pub fn is_signed_out(&self, collection: &Nsid) -> bool {
		self.public.is_none()
			&& self
				.requested(&RecordId::named(collection.clone(), Rkey::SELF))
				.is_some_and(|(_, requested)| {
					requested.from == CollectionSource::Public
				})
	}

	/// What the user's home or public repo holds for `id`, refused where the
	/// package may not read it: the row as written where `raw`, else its
	/// value. Nothing where nobody [is signed in](Self::is_signed_out).
	async fn stored_requested(
		&self,
		id: &RecordId,
		requested: &Requested,
		raw: bool,
	) -> Result<Option<Value>, RecordFailure> {
		if self.is_signed_out(&Self::table_key(id).0) {
			return Ok(None);
		}
		let store = self
			.requested_store(id, requested, PermissionAction::Read)
			.await?;
		match raw {
			true => self.raw_row(store, id).await,
			false => self.read_row(store, id).await,
		}
	}

	/// The store the user's collection `requested` lives in, once the
	/// package may take `action` on its record `id`.
	async fn requested_store(
		&self,
		id: &RecordId,
		requested: &Requested,
		action: PermissionAction,
	) -> Result<&TableStore, RecordFailure> {
		let collection = Self::table_key(id).0;
		match self
			.permission_refusal(&collection, requested, action)
			.await
		{
			Ok(None) => {}
			Ok(Some(refusal)) => {
				return Err(self.failure(
					id,
					RecordFailureKind::Unauthorized,
					refusal,
				));
			}
			Err(err) => {
				return Err(self.unanswered(id, err));
			}
		}
		self.source_store(requested.from)
			.map_err(|err| self.failure(id, RecordFailureKind::Refused, err))
	}

	/// The user's home or public repo, refused by name where nothing
	/// designates it.
	fn source_store(&self, from: CollectionSource) -> Result<&TableStore> {
		match from {
			CollectionSource::Home => self.home.as_ref().ok_or_else(|| {
				bevyhow!(
					"nothing designates a `HomeTableStore` for the user's home"
				)
			}),
			CollectionSource::Public => match &self.public {
				Some(LayerStore::Store(store)) => store.xok(),
				Some(
					LayerStore::Refused(reason) | LayerStore::Unkept(reason),
				) => bevybail!("{reason}"),
				Some(LayerStore::Memory) | None => bevybail!(
					"nobody is signed in, and nothing designates a \
					 `PublicTableStore`, so there is no public repo to write"
				),
			},
		}
	}

	/// Why the package may not take `action` on `collection`, `None` where
	/// it may: its entry must request the action and the user's
	/// authorization cover every permission it requests, and a read of a
	/// public repo needs neither.
	async fn permission_refusal(
		&self,
		collection: &Nsid,
		requested: &Requested,
		action: PermissionAction,
	) -> Result<Option<PermissionRefusal>> {
		if requested.from == CollectionSource::Public
			&& action == PermissionAction::Read
		{
			return Ok(None);
		}
		let refusal = PermissionRefusal {
			package: self.package_address.clone(),
			collection: collection.clone(),
			from: requested.from,
			action,
			requested: requested.actions(),
		};
		if refusal.unrequested() {
			return Ok(Some(refusal));
		}
		if requested.from == CollectionSource::Public
			&& self.public_granted.as_ref().is_some_and(|granted| {
				granted.covers(
					self.package_address.as_ref(),
					&requested.permissions,
				)
			}) {
			return Ok(None);
		}
		let authorized =
			self.authorization().await?.is_some_and(|authorization| {
				authorization.covers(&requested.permissions)
			});
		Ok((!authorized).then_some(refusal))
	}

	/// The authorization the user's home holds for the package requesting,
	/// `None` where it holds none, or no home or package is named.
	///
	/// ## Errors
	/// Errors when the home does not answer, or the authorization does not
	/// read.
	pub async fn authorization(&self) -> Result<Option<AuthorizationRecord>> {
		let (Some(home), Some(package)) = (&self.home, &self.package_address)
		else {
			return Ok(None);
		};
		Authorizations::new(home.clone()).get(package).await
	}

	/// The record the user's home holds of `collection` at `self`, which lays over
	/// every component of the type whose collection it is, `None` where no
	/// home is read or it holds none.
	pub async fn home(&self, collection: &Nsid) -> Result<Option<Value>> {
		let Some(home) = &self.home else {
			return Ok(None);
		};
		self.read_row(home, &RecordId::named(collection.clone(), Rkey::SELF))
			.await?
			.xok()
	}

	/// Write `value` as the user's home record of `collection` at `self`, laid
	/// over every component of the type whose collection it is in every
	/// package this runtime opens.
	///
	/// ## Errors
	/// Errors when no home is read, and as the write does.
	pub async fn put_home(&self, collection: &Nsid, value: Value) -> Result {
		self.change_home(collection, |_| Some(value.clone())).await
	}

	/// [`put_home`](Self::put_home) of what `change` makes of the record held,
	/// `None` removing it, so every component of its type shows what its
	/// package lays again. Asked again of what is there where a sync or
	/// another tab wrote it meanwhile.
	///
	/// ## Errors
	/// Errors when no home is read, and as the write does.
	pub async fn change_home(
		&self,
		collection: &Nsid,
		change: impl Fn(Option<Value>) -> Option<Value>,
	) -> Result {
		let id = RecordId::named(collection.clone(), Rkey::SELF);
		let home = self.home_store()?;
		ConflictRetry::default()
			.run(|| async {
				let row = home.get(collection.as_str(), Rkey::SELF).await?;
				let over = Precondition::over(row.as_ref().map(StoredRow::cid));
				let held = self.home(collection).await?;
				let write = match change(held.clone()) {
					changed if changed == held => return OK,
					Some(value) => LayerWrite::Put(id.clone(), value),
					None => LayerWrite::Remove(id.clone()),
				};
				home.apply(vec![Self::table_write(write)?.over(over)]).await
			})
			.await
	}

	/// The tables of the user's home, refused where none is read.
	fn home_store(&self) -> Result<&TableStore> {
		self.home.as_ref().ok_or_else(|| {
			bevyhow!(
				"no home keeps a record for every package: the runtime \
				 designates none, ie `<IndexedDbStore db_name=\"home\" \
				 {{(JsonTableStore, HomeTableStore)}}/>`"
			)
		})
	}

	/// The patch at `target` in the layer the user's writes land in, the user's space or the
	/// session, `None` where it holds none there.
	pub async fn patch_at(
		&self,
		target: &SceneAddress,
	) -> Result<Option<PatchRecord>> {
		let layer = self.write_layer(&LayerWrite::Unpatch(target.clone()))?;
		self.patches()
			.await?
			.into_iter()
			.find(|held| {
				held.layer() == layer && held.patch().target() == target
			})
			.map(|held| held.patch().clone())
			.xok()
	}

	/// The store of each layer read, beside its layer, release aside.
	pub fn stores(&self) -> Vec<(Layer, &TableStore)> {
		[
			(Layer::Package, self.package_store()),
			(Layer::Home, self.home.as_ref()),
			(Layer::User, self.user_store()),
			(Layer::Session, self.session.as_ref()),
		]
		.into_iter()
		.filter_map(|(layer, store)| store.map(|store| (layer, store)))
		.collect()
	}

	/// The package's tables, where it has any.
	fn package_store(&self) -> Option<&TableStore> {
		match &self.package {
			LayerStore::Store(store) => Some(store),
			_ => None,
		}
	}

	/// Where a write of `id` is kept by the runtime's own choice, `None`
	/// where the package chose, where it is the package's own record, and in
	/// a session layer, which is no save.
	pub fn save_place(&self, id: &RecordId) -> Option<SavePlace> {
		match self.owner(id) {
			Ok(Owner::User) => match self.patch_place() {
				Some(SavePlace::Surface)
					if self.is_runtime_kept(id)
						&& self.runtime_tables.is_err() =>
				{
					Some(SavePlace::SurfaceAlone)
				}
				place => place,
			},
			_ => None,
		}
	}

	/// Where a patch of the user's is kept, as [`save_place`](Self::save_place)
	/// says of a record.
	pub fn patch_place(&self) -> Option<SavePlace> {
		self.place.filter(|_| self.session.is_none())
	}

	/// The user's space's tables, where they are kept.
	fn user_store(&self) -> Option<&TableStore> {
		match &self.user {
			LayerStore::Store(store) => Some(store),
			_ => None,
		}
	}

	/// The seed of `collection` where `store` still reads it through:
	/// declared, the layer holding no record of the collection and no mark.
	async fn reading_seed(
		&self,
		store: &TableStore,
		collection: &Nsid,
	) -> Result<Option<&Seed>> {
		let Some(seed) = self
			.collections
			.get(collection)
			.and_then(|declared| declared.seed.as_ref())
		else {
			return Ok(None);
		};
		match Self::is_seeded(store, collection).await? {
			true => Ok(None),
			false => Ok(Some(seed)),
		}
	}

	/// Whether `store` holds a record of `collection` or its seed's mark, so
	/// the seed is never read there.
	async fn is_seeded(store: &TableStore, collection: &Nsid) -> Result<bool> {
		Ok(Self::is_marked(store, collection).await?
			|| Self::holds_any(store, collection).await?)
	}

	/// Whether `store` holds the mark of `collection`'s seed.
	pub(crate) async fn is_marked(
		store: &TableStore,
		collection: &Nsid,
	) -> Result<bool> {
		store
			.get(SeededMark::COLLECTION.as_str(), Self::mark_key(collection)?)
			.await?
			.is_some()
			.xok()
	}

	/// Whether `store` holds any record of `collection`.
	async fn holds_any(store: &TableStore, collection: &Nsid) -> Result<bool> {
		let first = store
			.scan(collection.as_str(), Scan {
				limit: Some(1),
				..default()
			})
			.await?;
		Ok(!first.rows.is_empty())
	}

	/// The row `mark` is of `collection`, in the marks' own table.
	pub(crate) fn mark_row(
		collection: &Nsid,
		mark: &SeededMark,
	) -> Result<StoredRow> {
		AtprotoValue::try_from(Value::from_serde(mark)?)?
			.into_record(&SeededMark::COLLECTION)?
			.into_wire()
			.xmap(Row::from_value)?
			.xmap(|row| StoredRow::new(Self::mark_key(collection)?, row))
	}

	/// The key of `collection`'s mark, its name, an NSID being a legal
	/// record key.
	fn mark_key(collection: &Nsid) -> Result<Rkey> {
		Rkey::parse(collection.as_str())
	}

	/// Every inline record stored in the user's space, by its name.
	pub async fn list_inline(&self) -> Result<Vec<RecordId>> {
		let store = match &self.user {
			LayerStore::Store(store) => store,
			LayerStore::Memory => bevybail!(
				"no inline record is stored: nothing designates a \
				 `UserTableStore`"
			),
			LayerStore::Refused(reason) | LayerStore::Unkept(reason) => {
				bevybail!("no inline record has a store to live in: {reason}")
			}
		};
		Self::inline_ids(store).await
	}

	/// Every inline record `store` holds, by its name, the patches on a
	/// scene left out.
	async fn inline_ids(store: &TableStore) -> Result<Vec<RecordId>> {
		let mut ids = Vec::new();
		let mut scan = Scan::default();
		loop {
			let page = store
				.scan(PatchRecord::COLLECTION.as_str(), scan.clone())
				.await?;
			for row in page.rows {
				let target = row
					.into_row()
					.field("target")
					.and_then(|target| target.as_str().ok())
					.map(SmolStr::from)
					.ok_or_else(|| {
						bevyhow!("an `org.beet.patch` row names no target")
					})?;
				// a patch on a scene is no record
				if let Ok(id) = RecordId::parse(&target) {
					ids.push(id);
				}
			}
			match page.cursor {
				Some(cursor) => scan.cursor = Some(cursor),
				None => return ids.xok(),
			}
		}
	}

	/// Apply every write or none, all in one layer: writes spanning two are
	/// refused, since no store applies across another. The first write to
	/// the user's space writes the [`UpstreamRecord`] it follows beside it. Every
	/// write here is announced ([`RecordsChannel`]).
	pub async fn apply(&self, writes: Vec<LayerWrite>) -> Result {
		self.apply_over(writes, None).await
	}

	/// [`apply`](Self::apply), the first write over the row `precondition`
	/// holds of, where it is given.
	async fn apply_over(
		&self,
		writes: Vec<LayerWrite>,
		mut precondition: Option<Precondition>,
	) -> Result {
		let Some(first) = writes.first() else {
			return OK;
		};
		if let Some(from) = self.write_source(first) {
			return self.apply_requested(from, writes, precondition).await;
		}
		let layer = self.write_layer(first)?;
		if layer == Layer::Package {
			return self.apply_package(writes).await;
		}
		let is_over = precondition.is_some();
		let mut table_writes = Vec::with_capacity(writes.len());
		for write in writes {
			if self.write_layer(&write)? != layer {
				bevybail!(
					"one apply writes one layer, and {write} is not written to \
					 the {layer:?} layer as the first write is"
				);
			}
			let write = Self::table_write(write)?;
			table_writes.push(match precondition.take() {
				Some(precondition) => write.over(precondition),
				None => write,
			});
		}
		let is_edited = match is_over {
			// whoever read what it rests on reads again
			true => self.apply_layer(layer, table_writes).await?,
			// a seed copied over what landed meanwhile would undo it
			false => {
				ConflictRetry::default()
					.run(|| self.apply_layer(layer, table_writes.clone()))
					.await?
			}
		};
		if is_edited {
			self.nudge_runtime();
		}
		OK
	}

	/// Apply `table_writes` to `layer`, never the package's, with what lands
	/// beside them: the seed of each collection first written, the edit each
	/// write is to the runtime and what each record was begun from. Answers
	/// whether the runtime keeps any of them.
	async fn apply_layer(
		&self,
		layer: Layer,
		mut table_writes: Vec<TableWrite>,
	) -> Result<bool> {
		let store = self.layer_store(layer)?;
		let mut begun = Vec::new();
		if layer != Layer::Session {
			let written = table_writes
				.iter()
				.map(|write| {
					(
						write.table().name.clone(),
						SmolStr::from(write.key().as_str()),
					)
				})
				.collect::<Vec<_>>();
			let (seeded, begins) = self.seed_writes(store, &written).await?;
			begun = begins;
			if layer == Layer::User && !store.is_records_only() {
				begun.extend(Self::remade(store, &table_writes).await?);
			}
			table_writes.extend(seeded);
		}
		let mut is_edited = false;
		if layer == Layer::User {
			let edits = RuntimeSync::edits(
				store,
				&self.runtime_collections(),
				&table_writes,
			)?;
			if !store.keeps_runtime_records()
				&& let Some(write) = table_writes.iter().find(|write| {
					RuntimeSync::is_kept(
						&self.runtime_collections(),
						&write.table().name,
						write.key(),
					)
				}) {
				bevybail!(
					"`{}` is kept by its package's runtime, never in the \
					 user's own space, and {}",
					write.table().name,
					self.runtime_tables
						.as_ref()
						.err()
						.map_or(Self::NO_RUNTIME_TABLES, SmolStr::as_str)
				);
			}
			// the user's space is created by a record it keeps
			if edits.len() < table_writes.len() {
				table_writes.extend(self.space_writes(store).await?);
			}
			if !store.is_records_only() {
				is_edited = !edits.is_empty();
				table_writes.extend(edits);
			}
			// each device is given the seed alike, so what one changed of it
			// is told from what it was given
			for record in begun.into_iter().filter(|_| !store.is_records_only())
			{
				table_writes
					.push(store.table().put_write(record, Precondition::Any)?);
			}
		}
		store.apply(table_writes).await?;
		// the user's own tables tell their writes themselves, and a session's
		// are no other runtime's
		if layer == Layer::Package {
			RecordsChannel::announce();
		}
		is_edited.xok()
	}

	/// What each record `writes` put back in `store` was begun from, marked
	/// put back: one the user was given, removed and now makes again.
	async fn remade(
		store: &TableStore,
		writes: &[TableWrite],
	) -> Result<Vec<BegunRecord>> {
		let begun = store.table::<BegunRecord>();
		let mut remade = Vec::new();
		for write in writes {
			let (table, key) = (write.table().name.as_str(), write.key());
			if matches!(write, TableWrite::Put { .. })
				&& let Some(begun) =
					begun.get(BegunRecord::key_of(table, key)).await?
				&& !begun.is_user_made
				&& store.get(table, key.clone()).await?.is_none()
			{
				remade.push(BegunRecord {
					is_user_made: true,
					..begun
				});
			}
		}
		remade.xok()
	}

	/// Make `ops` on the record `id` as one change: a package's record's
	/// sent to its single writer, which checks each against the
	/// collection's grants for the caller and makes them on the record it
	/// holds, so concurrent increments all count; the user's own made here
	/// on what it reads, which no grant governs.
	///
	/// ## Errors
	/// Errors with the [`GrantRefusal`] of a verb the caller holds no grant
	/// for, refusing every op; where a create finds the record; and as
	/// [`put`](Self::put) and [`remove`](Self::remove) do.
	pub async fn change(&self, id: &RecordId, ops: Vec<RecordOp>) -> Result {
		if ops.is_empty() {
			return OK;
		}
		if let (Layer::Package, Some(_), RecordId::Named { collection, key }) =
			(self.layer(id)?, self.decl(id), id)
		{
			return self
				.change_package(collection, key, ops, Some(uuid_ext::now_v7()))
				.await
				.map(drop);
		}
		ConflictRetry::default()
			.run(|| self.change_user(id, &ops))
			.await
	}

	/// [`change`](Self::change) of the user's own record, over the version it
	/// read.
	async fn change_user(&self, id: &RecordId, ops: &[RecordOp]) -> Result {
		let version = self.user_version(id).await?;
		let grants = self
			.decl(id)
			.map(|decl| decl.grants.clone())
			.unwrap_or_default();
		let default = || {
			self.fields(id)
				.map(ValueSchema::default_value)
				.unwrap_or(Value::Map(default()))
		};
		let mut next = self.stored(id).await?.map(|stored| {
			let mut value = default();
			value.merge(stored);
			value
		});
		for op in ops {
			next = match (op, next) {
				(RecordOp::Create { .. }, Some(_)) => {
					bevybail!("`{id}` exists, so it is created by no one")
				}
				(RecordOp::Create { value }, None) => {
					let mut made = default();
					made.merge(value.clone());
					Some(made)
				}
				(RecordOp::Delete, _) => None,
				(op, held) => {
					let mut value = held.unwrap_or_else(default);
					op.make_on(&mut value, &grants)?;
					Some(value)
				}
			};
		}
		match next {
			Some(value) => self.put_over(id, value, version).await,
			None => self.remove(id).await,
		}
	}

	/// The declaration of `id`'s collection, where these records were given
	/// it ([`with_collections`](Self::with_collections)).
	fn decl(&self, id: &RecordId) -> Option<&CollectionDecl> {
		match id {
			RecordId::Inline { .. } => None,
			RecordId::Named { collection, .. } => self
				.collections
				.get(collection)
				.and_then(|declared| declared.decl.as_ref()),
		}
	}

	/// Apply `writes` to the package's records, each change as the verbs it
	/// makes ([`RecordOp::diff`]). A collection declaring no grants takes
	/// the package's own writes alone, written as they are.
	///
	/// ## Errors
	/// Errors on more than one write, which no two verbs land together, and
	/// as [`change_package`](Self::change_package) does.
	async fn apply_package(&self, mut writes: Vec<LayerWrite>) -> Result {
		if writes.len() > 1 {
			bevybail!(
				"one apply changes one of the package's records, each change \
				 the verbs its server checks, and this applies {}",
				writes.len()
			);
		}
		let (id, next) = match writes.remove(0) {
			LayerWrite::Put(id, value) => (id, Some(value)),
			LayerWrite::Remove(id) => (id, None),
			write => bevybail!("{write} is never the package's"),
		};
		let RecordId::Named { collection, key } = &id else {
			bevybail!("the inline record `{id}` is never the package's");
		};
		if self.decl(&id).is_some() {
			return self
				.make_package(
					collection,
					key,
					PackageChange::To(next),
					Some(uuid_ext::now_v7()),
				)
				.await
				.map(drop);
		}
		if self.caller != Caller::Package {
			bevybail!(
				"`{collection}` declares no grants, so only the package \
				 changes its records"
			);
		}
		let store = self.layer_store(Layer::Package)?;
		let write = Self::table_write(match next {
			Some(value) => LayerWrite::Put(id.clone(), value),
			None => LayerWrite::Remove(id.clone()),
		})?;
		let written = Self::written(collection, key);
		ConflictRetry::default()
			.run(|| async {
				let mut writes = vec![write.clone()];
				writes.extend(self.seed_writes(store, &written).await?.0);
				store.apply(writes).await
			})
			.await?;
		RecordsChannel::announce();
		OK
	}

	/// The one row `collection`'s `key` is, as [`seed_writes`](Self::seed_writes)
	/// takes it.
	fn written(collection: &Nsid, key: &Rkey) -> [(SmolStr, SmolStr); 1] {
		[(
			SmolStr::from(collection.as_str()),
			SmolStr::from(key.as_str()),
		)]
	}

	/// The single writer of the package's own `collection` in this process,
	/// for these records' caller: its seed read through while the package's
	/// tables hold none of it.
	///
	/// ## Errors
	/// Errors where these records reach the package's through its server,
	/// which writes them, where no declaration of the collection is given,
	/// and where no store keeps the package's records.
	pub async fn package_writer(
		&self,
		collection: &Nsid,
	) -> Result<RecordWriter> {
		if self.package_client.is_some() {
			bevybail!(
				"these records reach the package's through its server, \
				 which alone writes `{collection}`"
			);
		}
		let Some(decl) = self
			.collections
			.get(collection)
			.and_then(|declared| declared.decl.as_ref())
		else {
			bevybail!("no declaration of `{collection}` is given here");
		};
		let store = self.layer_store(Layer::Package)?;
		let seed = self
			.reading_seed(store, collection)
			.await?
			.map(|seed| seed.records.clone())
			.unwrap_or_default();
		RecordWriter::new(store.clone(), decl.clone(), self.caller.clone())
			.with_access(self.caller_access(collection).await?)
			.with_takedowns(self.takedowns(collection).await?)
			.with_seed(seed)
			.xok()
	}

	/// Whether the user these records are shown to holds `verb` on the
	/// record `key` of `collection`, or on one yet to be made where `None`,
	/// a field's verb on `field` or on any where that names none: what a
	/// page shows a control by ([`HeldVerb`]), never what decides the
	/// change, which the package's server checks again.
	///
	/// A user holds every verb on a record of their own. On the package's a
	/// visitor's runtime asks by what the server last answered, the record's
	/// creator and its user's roles ([`RecordsClient::known`]), the
	/// package's own process for whoever is connected to it, and for no user
	/// it knows as anyone. One refused the record holds what somebody nothing
	/// is known of does.
	///
	/// ## Errors
	/// Errors where the collection is not declared here, or the package's
	/// server does not answer.
	pub async fn user_holds(
		&self,
		collection: &Nsid,
		key: Option<&Rkey>,
		verb: RecordVerb,
		field: Option<&str>,
	) -> Result<bool> {
		let Some(declared) = self.collections.get(collection) else {
			bevybail!("no declaration of `{collection}` is given here");
		};
		let Some(decl) =
			declared.decl.as_ref().filter(|decl| decl.is_package_kept())
		else {
			return Ok(true);
		};
		let (user, known, access) = match &self.package_client {
			Some(client) => {
				let known =
					match self.known_through(client, collection, key).await {
						Err(err) if GrantRefusal::is_settled(&err) => default(),
						known => known?,
					};
				let access = known.member.clone().map(CallerAccess::from);
				(client.caller(collection), known, access.unwrap_or_default())
			}
			None => {
				let access = self.caller_access(collection).await?;
				match (&self.caller, key) {
					(Caller::Package, _) => default(),
					(caller, None) => (caller.clone(), default(), access),
					(caller, Some(key)) => (
						caller.clone(),
						self.known(collection, key).await?,
						access,
					),
				}
			}
		};
		decl.grants
			.holds(verb, field, &GrantContext {
				caller: &user,
				author: known.author.as_ref(),
				access: &access,
			})
			.xok()
	}

	/// What is known of the package's own record `key` of `collection` beside
	/// its value, its creator and its labels: as a visitor's server last
	/// answered it, else as it is held here.
	///
	/// ## Errors
	/// Errors where the collection is not declared here, or the package's
	/// server answers no record.
	pub async fn known(
		&self,
		collection: &Nsid,
		key: &Rkey,
	) -> Result<KnownRecord> {
		match &self.package_client {
			Some(client) => {
				self.known_through(client, collection, Some(key)).await
			}
			None => self
				.package_writer(collection)
				.await?
				.labeled(key)
				.await?
				.map(|record| KnownRecord {
					author: record.author,
					labels: record.labels,
					member: None,
				})
				.unwrap_or_default()
				.xok(),
		}
	}

	/// Make `ops` on the package's record `key` of `collection` as one
	/// change named by `token`, so the same change sent again changes it
	/// once, answering the record made, `None` once deleted or where the
	/// package's server says the user may not read it: sent to the
	/// package's server where these records reach the package's through
	/// it, else made here as its single writer ([`package_writer`](Self::package_writer)),
	/// the seed copied with a collection's first change.
	///
	/// ## Errors
	/// Errors with the [`GrantRefusal`] of a verb the caller holds no grant
	/// for, and as the store or the server does.
	pub async fn change_package(
		&self,
		collection: &Nsid,
		key: &Rkey,
		ops: Vec<RecordOp>,
		token: Option<Uuid>,
	) -> Result<Option<StoredRecord>> {
		self.make_package(collection, key, PackageChange::Ops(ops), token)
			.await
	}

	/// Make `change` on the package's record `key` of `collection`, as
	/// [`change_package`](Self::change_package) does.
	async fn make_package(
		&self,
		collection: &Nsid,
		key: &Rkey,
		change: PackageChange,
		token: Option<Uuid>,
	) -> Result<Option<StoredRecord>> {
		let made = match &self.package_client {
			Some(client) => {
				let ops = match change {
					PackageChange::Ops(ops) => ops,
					PackageChange::To(next) => {
						let Some(decl) = self
							.collections
							.get(collection)
							.and_then(|declared| declared.decl.as_ref())
						else {
							bevybail!(
								"no declaration of `{collection}` is given here"
							);
						};
						self.check_unnamed(collection, Some(key))?;
						let held = client
							.get(collection, key)
							.await?
							.map(|record| record.value);
						RecordOp::diff(decl, held.as_ref(), next.as_ref())?
					}
				};
				match ops.is_empty() {
					true => {
						self.check_unnamed(collection, Some(key))?;
						return client.get(collection, key).await;
					}
					false => {
						client.change(collection, key, &ops, token).await?
					}
				}
			}
			None => {
				let writer = self.package_writer(collection).await?;
				let store = self.layer_store(Layer::Package)?;
				let written = Self::written(collection, key);
				let seeded = || async {
					self.seed_writes(store, &written)
						.await
						.map(|(also, _)| also)
				};
				let ops = match change {
					PackageChange::Ops(ops) => ops,
					PackageChange::To(next) => {
						let held = writer.held_value(key).await?;
						RecordOp::diff(
							writer.decl(),
							held.as_ref(),
							next.as_ref(),
						)?
					}
				};
				if ops.is_empty() {
					return writer.held_record(key).await;
				}
				writer.apply_with(key, ops, token, seeded).await?
			}
		};
		RecordsChannel::announce();
		made.xok()
	}

	/// Lay `patch` over a scene in the layer the user's writes land in, the user's space or
	/// the session, replacing one at its target.
	pub async fn put_patch(&self, patch: PatchRecord) -> Result {
		self.apply(vec![LayerWrite::Patch(patch)]).await
	}

	/// Lay what `change` makes of the patch at `target`, in the layer the
	/// user's writes land in, over the scene, `None` discarding it. Asked again
	/// of what is there where a sync or another tab wrote it meanwhile.
	///
	/// ## Errors
	/// Errors as [`put_patch`](Self::put_patch) does.
	pub async fn change_patch(
		&self,
		target: &SceneAddress,
		change: impl Fn(Option<PatchRecord>) -> Option<PatchRecord>,
	) -> Result {
		let unpatch = LayerWrite::Unpatch(target.clone());
		let shared = match self.write_layer(&unpatch)? {
			Layer::User => self.user_store(),
			_ => None,
		};
		ConflictRetry::default()
			.run(|| async {
				let over = match shared {
					Some(store) => store
						.get(
							PatchRecord::COLLECTION.as_str(),
							PatchRecord::rkey_of(target, &None),
						)
						.await?
						.as_ref()
						.map(StoredRow::cid)
						.xmap(Precondition::over)
						.xsome(),
					None => None,
				};
				let held = self.patch_at(target).await?;
				let write = match change(held.clone()) {
					changed if changed == held => return OK,
					Some(patch) => LayerWrite::Patch(patch),
					None => unpatch.clone(),
				};
				self.apply_over(vec![write], over).await
			})
			.await
	}

	/// Discard the patch at `target` from the layer the user's writes land in, the
	/// scene showing what the layers below lay over it again.
	///
	/// ## Errors
	/// Errors when that layer holds no patch there: only the layer holding
	/// a patch discards it, so one a layer below holds is never removed
	/// from above, and is named.
	pub async fn remove_patch(&self, target: &SceneAddress) -> Result {
		let write = LayerWrite::Unpatch(target.clone());
		let layer = self.write_layer(&write)?;
		let holding = self
			.patches()
			.await?
			.into_iter()
			.filter(|held| held.patch().target() == target)
			.map(|held| held.layer())
			.collect::<Vec<_>>();
		match (holding.contains(&layer), holding.last()) {
			(true, _) => self.apply(vec![write]).await,
			(false, Some(below)) => bevybail!(
				"the patch at `{target}` is held only in the {below:?} layer, \
				 below the {layer:?} layer written, which nothing written there \
				 discards"
			),
			(false, None) => bevybail!("no layer holds a patch at `{target}`"),
		}
	}

	/// Discard everything the user's space on this device holds for the package,
	/// its patches, its records of every collection of the user's, its seeds' marks,
	/// the upstream it follows and what it last synced, so it reads as a
	/// visit that never wrote, or as the tables it syncs with until the
	/// next [`sync`](Self::sync): the package's records, the user's home, the
	/// session and the synced tables are left alone, and so is what the
	/// package's runtime keeps for somebody connected to it.
	///
	/// ## Errors
	/// Errors when no store keeps the user's space, or one cannot be listed.
	pub async fn reset(&self) -> Result {
		let store = self.space_store()?;
		let mut tables = self.space_tables();
		// an account's own space holds no device's copy, nor what syncs one
		if !store.is_records_only() {
			tables.extend(LayerSync::tables());
			tables.extend(
				self.runtime_collections()
					.0
					.iter()
					.map(|decl| decl.name.as_str().into()),
			);
			tables.extend(RuntimeSync::tables());
		}
		let mut writes = Vec::new();
		for table in tables {
			let mut scan = Scan::default();
			loop {
				let page = store.scan(table.as_str(), scan.clone()).await?;
				for row in page.rows {
					writes.push(TableWrite::Remove {
						table: table.clone().into(),
						key: row.into_parts().0,
						precondition: Precondition::Any,
					});
				}
				match page.cursor {
					Some(cursor) => scan.cursor = Some(cursor),
					None => break,
				}
			}
		}
		store.apply(writes).await
	}

	/// Sync the user's space on this device with the tables its package designates
	/// [`SyncTableStore`], three ways ([`LayerSync`]): its patches, its
	/// records of every collection of the user's, its seeds' marks and the upstream
	/// it follows.
	///
	/// ## Errors
	/// Errors when no store keeps the user's space or nothing designates the tables
	/// it syncs with, and as the sync does.
	pub async fn sync(&self) -> Result<LayerSyncReport> {
		let upstream = self.sync.as_ref().map_err(|err| bevyhow!("{err}"))?;

		let sync = self.runtime_collections().0.iter().try_fold(
			LayerSync::new(self.space_store()?.clone(), upstream.clone()),
			|sync, decl| {
				sync.without_record(
					SeededMark::COLLECTION.as_str(),
					Self::mark_key(&decl.name)?,
				)
				.xok::<BevyError>()
			},
		)?;
		self.collections
			.values()
			.filter_map(|declared| declared.decl.clone())
			.fold(sync, LayerSync::with_collection)
			.sync(&self.space_tables())
			.await
	}

	/// Bring the user's records here of each collection `kept="runtime"`
	/// together with those the package's runtime keeps for their account
	/// ([`RuntimeSync`]). Nothing where the package declares none.
	///
	/// ## Errors
	/// Errors where no account is signed in or the runtime cannot be reached,
	/// every change made here kept for the next, and as the sync does.
	pub async fn sync_runtime(&self) -> Result<RuntimeSyncReport> {
		let collections = self.runtime_collections();
		if collections.0.is_empty() {
			return default::<RuntimeSyncReport>().xok();
		}
		self.runtime_sync()?.sync().await
	}

	/// The runtime keeping the user's records.
	fn account_runtime(&self) -> Result<AccountRuntime> {
		self.runtime.clone().map_err(|err| bevyhow!("{err}"))
	}

	/// The sync of the user's records here with their runtime's.
	///
	/// ## Errors
	/// Errors where no account is signed in.
	pub fn runtime_sync(&self) -> Result<RuntimeSync> {
		RuntimeSync::new(
			self.space_store()?.clone(),
			self.account_runtime()?,
			&self.runtime_collections(),
		)
		.xok()
	}

	/// Call the package's action `method` as the account signed in, which runs
	/// where the package's runtime keeps that account's records and over them
	/// (`PartitionAction::Account`): what changed on this device is there
	/// before it runs, and what it changed is here once it answers.
	///
	/// ## Errors
	/// Errors as [`sync_runtime`](Self::sync_runtime) does, and where the
	/// action refuses the call.
	pub async fn call_runtime(
		&self,
		method: &Nsid,
		body: &Value,
	) -> Result<Response> {
		self.sync_runtime().await?;
		let active = self.runtime_sync()?.kept().await?.active;
		let answer = self
			.account_runtime()?
			.client(&active)
			.call(method, body)
			.await?;
		self.sync_runtime().await?;
		self.nudge_runtime();
		answer.xok()
	}

	/// Say to whatever brings this device's records together with the
	/// runtime's that they changed.
	fn nudge_runtime(&self) {
		if let Some(nudge) = &self.nudge {
			nudge.nudge();
		}
	}

	/// Whether `nudge` is what brings these together with the runtime's, so
	/// nothing learned of one account's is told of the next's.
	pub fn is_followed_by(&self, nudge: &RuntimeNudge) -> bool {
		self.nudge.as_ref().is_some_and(|held| held.same(nudge))
	}

	/// Whether the package's runtime keeps any records for its users.
	pub fn has_runtime_records(&self) -> bool {
		!self.runtime_collections().0.is_empty()
	}

	/// Whether the user's records are kept with a runtime this device reaches
	/// as their account, so are worth bringing together with it.
	pub fn is_runtime_synced(&self) -> bool {
		self.runtime.is_ok()
			&& self.user_store().is_some()
			&& self.has_runtime_records()
	}

	/// Whether the user's space syncs with anything.
	pub fn is_space_synced(&self) -> bool { self.sync.is_ok() }

	/// Whether the package's runtime keeps the record `id` of the user's.
	fn is_runtime_kept(&self, id: &RecordId) -> bool {
		let RecordId::Named { collection, .. } = id else {
			return false;
		};
		self.collections
			.get(collection)
			.and_then(|declared| declared.decl.as_ref())
			.is_some_and(CollectionDecl::is_runtime_kept)
	}

	/// Each collection of the user's the package's runtime keeps.
	fn runtime_collections(&self) -> Collections {
		self.collections
			.values()
			.filter_map(|declared| declared.decl.as_ref())
			.filter(|decl| decl.is_runtime_kept())
			.cloned()
			.collect::<Vec<_>>()
			.xmap(Collections)
	}

	/// The user's space's tables, refused where nothing keeps them.
	fn space_store(&self) -> Result<&TableStore> {
		self.user_store().ok_or_else(|| {
			bevyhow!(
				"no store keeps the user's space: nothing designates a `UserTableStore`"
			)
		})
	}

	/// Every table the user's space keeps: its patches, the upstream it follows,
	/// its seeds' marks and each collection of the user's.
	fn space_tables(&self) -> Vec<SmolStr> {
		[
			PatchRecord::COLLECTION,
			UpstreamRecord::COLLECTION,
			SeededMark::COLLECTION,
		]
		.into_iter()
		.chain(
			self.collections
				.iter()
				.filter(|(_, declared)| {
					declared.owner == Owner::User
						&& declared.requested.is_none()
						&& !declared
							.decl
							.as_ref()
							.is_some_and(CollectionDecl::is_runtime_kept)
				})
				.map(|(collection, _)| collection.clone()),
		)
		.map(|collection| SmolStr::from(collection.as_str()))
		.collect()
	}

	/// Where `write` lands when it writes a collection of the user's another
	/// defined, `None` for every other write.
	fn write_source(&self, write: &LayerWrite) -> Option<CollectionSource> {
		match write {
			LayerWrite::Put(id, _) | LayerWrite::Remove(id) => {
				self.requested(id).map(|(_, requested)| requested.from)
			}
			LayerWrite::Patch(_) | LayerWrite::Unpatch(_) => None,
		}
	}

	/// Apply `writes` to the user's home or public repo, `from`, each by
	/// the action it is, a create for a record not yet held, an update for
	/// one held and a delete for a removal, refused whole by the first the
	/// package may not make ([`PermissionRefusal`]), the first over the row
	/// `precondition` holds of, where it is given.
	async fn apply_requested(
		&self,
		from: CollectionSource,
		writes: Vec<LayerWrite>,
		mut precondition: Option<Precondition>,
	) -> Result {
		let store = self.source_store(from)?;
		let mut table_writes = Vec::with_capacity(writes.len());
		for write in writes {
			let requested = match &write {
				LayerWrite::Put(id, _) | LayerWrite::Remove(id) => self
					.requested(id)
					.filter(|(_, requested)| requested.from == from)
					.map(|(collection, requested)| (id, collection, requested)),
				LayerWrite::Patch(_) | LayerWrite::Unpatch(_) => None,
			};
			let Some((id, collection, requested)) = requested else {
				bevybail!(
					"one apply writes one place, and {write} is not written to \
					 {} as the first write is",
					from.described()
				);
			};
			let action = match &write {
				LayerWrite::Remove(_) => PermissionAction::Delete,
				_ => match self.raw_row(store, id).await? {
					Some(_) => PermissionAction::Update,
					None => PermissionAction::Create,
				},
			};
			if let Some(refusal) = self
				.permission_refusal(collection, requested, action)
				.await?
			{
				return Err(refusal.into());
			}
			let write = Self::table_write(write)?;
			table_writes.push(match precondition.take() {
				Some(precondition) => write.over(precondition),
				None => write,
			});
		}
		store.apply(table_writes).await
	}

	/// The layer `write` lands in: a record's by whose it is, a patch the
	/// user's, in the session where one scopes these records.
	fn write_layer(&self, write: &LayerWrite) -> Result<Layer> {
		match write {
			LayerWrite::Put(id, _) | LayerWrite::Remove(id) => self.layer(id),
			LayerWrite::Patch(_) | LayerWrite::Unpatch(_) => {
				match &self.session {
					Some(_) => Layer::Session,
					None => Layer::User,
				}
				.xok()
			}
		}
	}

	/// The store `layer`'s writes land in, refused by name when none keeps
	/// it.
	fn layer_store(&self, layer: Layer) -> Result<&TableStore> {
		let store = match layer {
			Layer::Package => &self.package,
			Layer::User => &self.user,
			Layer::Session => {
				return self.session.as_ref().ok_or_else(|| {
					bevyhow!("no session scopes these records")
				});
			}
			Layer::Release | Layer::Home => {
				bevybail!("nothing is written to the {layer:?} layer here")
			}
		};
		match store {
			LayerStore::Store(store) => store.xok(),
			LayerStore::Memory => bevybail!(
				"the {layer:?} layer is kept in memory: nothing designates a \
				 `UserTableStore` for it"
			),
			LayerStore::Refused(reason) | LayerStore::Unkept(reason) => {
				bevybail!(
					"the {layer:?} layer has no store to live in: {reason}"
				)
			}
		}
	}

	/// The write creating the user's space in `store` where this is its first: the
	/// [`UpstreamRecord`] it follows, where these records know it.
	async fn space_writes(
		&self,
		store: &TableStore,
	) -> Result<Vec<TableWrite>> {
		let Some(upstream) = &self.upstream else {
			return Ok(Vec::new());
		};
		let table = store.table::<Rkeyed<UpstreamRecord>>();
		if table.exists(UpstreamRecord::rkey()).await? {
			return Ok(Vec::new());
		}
		vec![table.put_write(
			Rkeyed::new(UpstreamRecord::rkey(), upstream.clone()),
			Precondition::Any,
		)?]
		.xok()
	}

	/// The writes marking each seed whose collection `written` writes for
	/// the first time in `store`, and where the layer holds none of its
	/// records copying every seed record it does not itself write, so a
	/// layer holding records and no mark, written before the seed was
	/// declared, is marked by its next write and never shows the seed once
	/// emptied. Each lands only where none is, so a sync or another tab
	/// landing one meanwhile conflicts. Beside them each seed record now begun
	/// there, whichever write is of it.
	async fn seed_writes(
		&self,
		store: &TableStore,
		written: &[(SmolStr, SmolStr)],
	) -> Result<(Vec<TableWrite>, Vec<BegunRecord>)> {
		let mut writes = Vec::new();
		let mut begun = Vec::new();
		let tables = written
			.iter()
			.map(|(table, _)| table.clone())
			.collect::<BTreeSet<_>>();
		for table in tables {
			let Ok(collection) = Nsid::parse(&table) else {
				continue;
			};
			let Some(seed) = self
				.collections
				.get(&collection)
				.and_then(|declared| declared.seed.as_ref())
			else {
				continue;
			};
			if Self::is_marked(store, &collection).await? {
				continue;
			}
			let copies = match Self::holds_any(store, &collection).await? {
				true => &[][..],
				false => &seed.records[..],
			};
			for (key, record) in copies {
				let copy = Self::table_write(LayerWrite::Put(
					RecordId::named(collection.clone(), key.clone()),
					record.clone(),
				))?;
				if let TableWrite::Put { row, .. } = &copy {
					begun.push(BegunRecord::new(
						table.clone(),
						row.key().clone(),
						row.row().clone(),
					));
				}
				if !written.iter().any(|(written_table, written_key)| {
					*written_table == table && written_key == key.as_str()
				}) {
					writes.push(copy.over(Precondition::Absent));
				}
			}
			writes.push(TableWrite::Put {
				table: SeededMark::COLLECTION.as_str().into(),
				row: Self::mark_row(&collection, &SeededMark {
					seed: seed.cid.clone(),
				})?,
				precondition: Precondition::Absent,
			});
		}
		(writes, begun).xok()
	}

	/// The table and key `id` is a row at.
	fn table_key(id: &RecordId) -> (Nsid, Rkey) {
		match id {
			RecordId::Named { collection, key } => {
				(collection.clone(), key.clone())
			}
			RecordId::Inline { .. } => (
				PatchRecord::COLLECTION,
				PatchRecord::rkey_of(&id.target().unwrap_or_default(), &None),
			),
		}
	}

	/// The table write `write` is.
	fn table_write(write: LayerWrite) -> Result<TableWrite> {
		let put = |table: Nsid, key: Rkey, body: Value| -> Result<TableWrite> {
			let row = AtprotoValue::try_from(body)?
				.into_record(&table)?
				.into_wire()
				.xmap(Row::from_value)?;
			TableWrite::Put {
				table: table.as_str().into(),
				row: StoredRow::new(key, row)?,
				precondition: Precondition::Any,
			}
			.xok()
		};
		let remove = |table: Nsid, key: Rkey| TableWrite::Remove {
			table: table.as_str().into(),
			key: key.into(),
			precondition: Precondition::Any,
		};
		match write {
			LayerWrite::Remove(id) => {
				let (table, key) = Self::table_key(&id);
				remove(table, key).xok()
			}
			LayerWrite::Put(id, value) => {
				let (table, key) = Self::table_key(&id);
				let body = match id.target() {
					Some(target) => Value::from_serde(&Self::stamped(
						PatchRecord::new(target, PatchOp::Set(value)),
					))?,
					None => value,
				};
				put(table, key, body)
			}
			LayerWrite::Patch(patch) => put(
				PatchRecord::COLLECTION,
				patch.rkey(),
				Value::from_serde(&Self::stamped(patch))?,
			),
			LayerWrite::Unpatch(target) => remove(
				PatchRecord::COLLECTION,
				PatchRecord::rkey_of(&target, &None),
			)
			.xok(),
		}
	}

	/// `patch` written now where it names no time of its own, so a sync
	/// merging two devices' versions knows the later; a target with no
	/// clock yet writes none.
	fn stamped(patch: PatchRecord) -> PatchRecord {
		match (patch.written(), Timestamp::try_now()) {
			(None, Ok(now)) => patch.with_written(now),
			_ => patch,
		}
	}

	/// What an inline record's patch set over its default, refusing a patch
	/// making any other change.
	fn inline_set(patch: PatchRecord) -> Result<Value> {
		match patch.op() {
			PatchOp::Set(value) => value.clone().xok(),
			_ => bevybail!(
				"the inline record `{}` is a patch setting no fields",
				patch.target()
			),
		}
	}

	/// The store `owner`'s records live in.
	fn store_of(&self, owner: Owner) -> &LayerStore {
		match owner {
			Owner::User => &self.user,
			Owner::Package => &self.package,
		}
	}

	/// The store a write of `id` lands in, refused by name when it has
	/// none.
	fn write_store(&self, id: &RecordId) -> Result<&TableStore> {
		match self.session_of(id)? {
			Some(session) => session.xok(),
			None => self.store(id)?.xok(),
		}
	}

	/// The store `id`'s owner keeps it in, refused by name when it has
	/// none.
	fn store(&self, id: &RecordId) -> Result<&TableStore, RecordFailure> {
		let owner = self.resolved_owner(id)?;
		let refused = |message: String| {
			RecordFailure::new(
				id.clone(),
				owner,
				RecordFailureKind::Refused,
				message,
			)
		};
		match self.store_of(owner) {
			LayerStore::Store(store) => store.xok(),
			LayerStore::Memory => Err(refused(format!(
				"it is kept in memory: nothing designates a `UserTableStore` \
				 for it"
			))),
			LayerStore::Refused(reason) => {
				Err(refused(format!("it has no store to live in: {reason}")))
			}
			LayerStore::Unkept(reason) => Err(refused(reason.to_string())),
		}
	}
}

/// One write of a [`Records::apply`], every one landing or none.
#[derive(Debug, Clone)]
pub enum LayerWrite {
	/// Write the record's value.
	Put(RecordId, Value),
	/// Remove the record, its reads answering the default again.
	Remove(RecordId),
	/// Lay a patch over a scene, replacing one at its target.
	Patch(PatchRecord),
	/// Discard the patch at a target.
	Unpatch(SceneAddress),
}

impl core::fmt::Display for LayerWrite {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		match self {
			Self::Put(id, _) => write!(f, "a write of `{id}`"),
			Self::Remove(id) => write!(f, "a removal of `{id}`"),
			Self::Patch(patch) => write!(f, "a patch at `{}`", patch.target()),
			Self::Unpatch(target) => {
				write!(f, "a discard of the patch at `{target}`")
			}
		}
	}
}

/// A change of a package's record, as [`Records`] hands it to its single
/// writer.
enum PackageChange {
	/// These verbs.
	Ops(Vec<RecordOp>),
	/// The verbs making the record this value, `None` removing it.
	To(Option<Value>),
}

/// Resolves the [`Records`] an entity reads and writes: its package's
/// tables ([`PackageTableStoreQuery`]) and its users'
/// ([`UserTableStoreQuery`], else the package's [`DeviceTables`], else the
/// [`SurfaceUserTables`] of the session it was built for, and for a
/// [`ConnectedUser`] their own alone), the session, home
/// and public repo nearest it ([`NearestTablesQuery`]), the last else the
/// signed-in user's ([`AccountPublicTables`]), and the package its space follows
/// ([`UpstreamRecord`] on its linked package's root), which is the package
/// asking for the grants of the user's home.
#[derive(SystemParam)]
pub struct RecordsQuery<'w, 's> {
	user: UserTableStoreQuery<'w, 's>,
	package: PackageTableStoreQuery<'w, 's>,
	/// The tables this process keeps its users' records in where it is the
	/// package's runtime.
	runtime: RuntimeTableStoreQuery<'w, 's>,
	session: NearestTablesQuery<'w, 's, SessionTableStore>,
	/// The session layer of each person connected.
	session_layers: Query<'w, 's, &'static SurfaceSessionTables>,
	/// Which runtime each person connected last said keeps their records.
	named_runtimes: Query<'w, 's, &'static SurfaceRuntime>,
	/// On what terms the runtime's tables keep their records.
	terms: Query<'w, 's, &'static HostTerms>,
	/// Where this process is served, as an account names it.
	#[cfg(feature = "atproto")]
	config: Option<Res<'w, RuntimeConfig>>,
	/// The package's tables on a device of its user's own, theirs where the
	/// package designates none.
	device: AncestorQuery<'w, 's, &'static DeviceTables>,
	device_tables: Query<'w, 's, &'static TableStore, With<DeviceTablesOf>>,
	/// The session a tree was built for, its user's tables where neither the
	/// package nor a device keeps any.
	session_user: AncestorQuery<
		'w,
		's,
		(
			Entity,
			&'static SurfaceUserTables,
			Has<ConnectedUser>,
			Option<&'static AccountSpaceTables>,
			Option<&'static UserAccount>,
		),
	>,
	/// Whether the nearest page built whole is shared, and who it is for: a
	/// layout around one is a surface's own, though its scope is the page's
	/// route.
	page: AncestorQuery<
		'w,
		's,
		(Has<UserlessPage>, Option<&'static PageCaller>),
		Or<(With<UserlessPage>, With<UserSurfaceRef>, With<PageCaller>)>,
	>,
	home: NearestTablesQuery<'w, 's, HomeTableStore>,
	public: NearestTablesQuery<'w, 's, PublicTableStore>,
	/// The public repo of the account the user is signed in as, theirs where
	/// nothing designates another.
	account_public: AncestorQuery<'w, 's, &'static AccountPublicTables>,
	upstream: AncestorQuery<'w, 's, &'static UpstreamRecord>,
	nudges: Query<'w, 's, &'static RuntimeNudge>,
	sync: SyncTableStoreQuery<'w, 's>,
	/// Whether a subject's runtime holds its package's runtime keys, else
	/// is a visitor's.
	keys: PackageKeys<'w, 's>,
	/// The route the package serves its records at, a visitor's way to them.
	routes: Query<'w, 's, (), With<RecordsRoute>>,
	/// A visitor's one store over its origin's records route.
	origin: Option<Res<'w, OriginRecords>>,
	/// The account a visitor is signed in as, whose PDS its calls go
	/// through.
	#[cfg(feature = "atproto")]
	accounts: PdsQuery<'w, 's>,
}

impl RecordsQuery<'_, '_> {
	/// The store and client `subject`'s visitor reaches its origin's records
	/// through: as the account it is signed in to where its PDS proxies a
	/// call, else anonymously.
	fn through(
		&self,
		origin: &OriginRecords,
		subject: Entity,
	) -> (TableStore, RecordsClient) {
		#[cfg(feature = "atproto")]
		if let Ok(account) = self.accounts.acting(subject) {
			return origin.account(&account);
		}
		let _ = subject;
		(origin.store().clone(), origin.client().clone())
	}

	/// The runtime keeping the records of the account `client` calls as, of
	/// the package `upstream` names: the origin's own, or the one its account
	/// moved them to. An account whose sign in lets nobody reach it has one
	/// all the same, refused until they sign in again ([`ServiceUngranted`]).
	fn account_runtime(
		&self,
		subject: Entity,
		client: &RecordsClient,
		upstream: Option<&UpstreamRecord>,
	) -> Result<AccountRuntime, SmolStr> {
		#[cfg(feature = "atproto")]
		if let (Some(service), Some(upstream), Ok(account)) = (
			self.origin.as_ref().and_then(|origin| origin.service()),
			upstream,
			self.accounts.acting(subject),
		) && (account.is_session() || account.proxies(service))
		{
			return AccountRuntime::new(
				account.clone(),
				&upstream.package,
				service.clone(),
			)
			.xok();
		}
		let _ = (subject, upstream);
		match client.account() {
			Some(_) => Ok(client.clone().into()),
			None => Err(Records::NO_RUNTIME.into()),
		}
	}
}

/// The runtime keys a [`RecordsQuery`] asks a subject's runtime holds.
#[cfg(feature = "std")]
type PackageKeys<'w, 's> = RuntimeKeyQuery<'w, 's>;
/// The runtime keys a [`RecordsQuery`] asks a subject's runtime holds.
#[cfg(not(feature = "std"))]
type PackageKeys<'w, 's> = NoRuntimeKeys<'w, 's>;

/// A runtime without `std`, which reads no key and keeps none, so reaches
/// its package's tables.
#[cfg(not(feature = "std"))]
#[derive(SystemParam)]
struct NoRuntimeKeys<'w, 's> {
	marker: core::marker::PhantomData<(&'w (), &'s ())>,
}

#[cfg(not(feature = "std"))]
impl NoRuntimeKeys<'_, '_> {
	fn holds(&self, _asker: Entity) -> bool { true }
}

impl RecordsQuery<'_, '_> {
	/// The records `subject` reads and writes, `None` where nothing
	/// designates a table store for any of its layers.
	pub fn of(&self, subject: Entity) -> Option<Records> {
		self.of_user(subject, subject)
	}

	/// The session layer over `holder`'s records, as `connected`, the surface
	/// of a [`ConnectedUser`], reads them: a layer declared above what others
	/// are shown too is each person's own.
	fn session_layer(
		&self,
		holder: Entity,
		connected: Option<Entity>,
	) -> Option<TableStore> {
		let declared = self.session.designated(holder)?;
		match connected {
			Some(surface)
				if self
					.session
					.declaration(holder)
					.and_then(|declared| self.session_user.get(declared).ok())
					.is_none_or(|(own, ..)| own != surface) =>
			{
				self.session_layers
					.get(surface)
					.ok()
					.map(|session| session.0.clone())
			}
			_ => declared.ok(),
		}
	}

	/// The tables this process, the runtime of `holder`'s package, keeps the
	/// records of `account` in, that of the person whose surface is
	/// `connected`, `None` where they are signed out.
	///
	/// ## Errors
	/// Errors where the package designates none, or they never attached.
	fn connected_runtime(
		&self,
		holder: Entity,
		connected: Entity,
		account: Option<&Caller>,
		upstream: Option<&UpstreamRecord>,
	) -> Result<ConnectedRuntime> {
		let tables = self.runtime.designated(holder).ok_or_else(|| {
			bevyhow!(
				"the server you are connected to designates no \
				 `RuntimeTableStore` to keep it in: open this in a browser to \
				 change it"
			)
		})??;
		let (Some(did), Some(upstream)) =
			(account.and_then(Caller::did), upstream)
		else {
			return ConnectedRuntime::SignedOut.xok();
		};
		let partition = tables.partition(RuntimeTableStore::partition_id(
			did,
			&upstream.package,
		)?)?;
		let bytes = self.runtime.marker(holder)?.account_bytes;
		let partition = ConnectedPartition::new(
			partition,
			bytes,
			self.named_runtimes
				.get(connected)
				.cloned()
				.unwrap_or_default(),
		);
		let partition = match self.terms.get(self.runtime.marked(holder)?) {
			Ok(terms) => partition.on_terms(
				AccountHost::new(self.package.get(holder)?, terms.clone())?,
				did.clone(),
			),
			Err(_) => partition,
		};
		// their own sign in, never an account the package declares
		#[cfg(feature = "atproto")]
		let partition = match self.accounts.get(connected).ok().filter(|account| {
			self.accounts.is_user(connected) && account.did() == did
		}) {
			Some(account) => partition.of_account(AccountRuntime::new(
				account.clone(),
				&upstream.package,
				self.service(),
			)),
			None => partition,
		};
		ConnectedRuntime::SignedIn(partition).xok()
	}

	/// This process as a records service, as its homepage names it, empty where
	/// it has none, so no account can name it.
	#[cfg(feature = "atproto")]
	fn service(&self) -> SmolStr {
		self.config
			.as_ref()
			.and_then(|config| config.homepage.as_ref())
			.and_then(Url::authority)
			.map(RecordsClient::service)
			.unwrap_or_default()
	}

	/// The records of `holder` as the user of `subject` reads and writes them,
	/// ie of a component of a scene every session shares, set from a page
	/// built for one of them.
	pub fn of_user(&self, holder: Entity, subject: Entity) -> Option<Records> {
		let layer = |designated: Option<Result<TableStore>>,
		             none: LayerStore| {
			match designated {
				Some(Ok(store)) => LayerStore::Store(store),
				Some(Err(err)) => LayerStore::Refused(err.to_string().into()),
				None => none,
			}
		};
		let (is_shared, page_caller) =
			self.page.get(subject).unwrap_or((false, None));
		let session_user = self.session_user.get(subject).ok();
		let is_connected =
			session_user.is_some_and(|(_, _, is_connected, _, _)| is_connected);
		let upstream = self.upstream.get(holder).ok().cloned();
		// what a connected person keeps in their own account for this package
		let space = session_user
			.filter(|_| is_connected)
			.and_then(|(_, _, _, space, _)| space)
			.filter(|space| {
				upstream
					.as_ref()
					.and_then(|upstream| upstream.space_key().ok())
					.is_some_and(|key| key == space.package)
			})
			.map(|space| space.tables.clone());
		// what the runtime lends a user whose package designates nothing
		let lent = self
			.device
			.get(holder)
			.ok()
			.filter(|_| !is_connected)
			.and_then(|device| self.device_tables.get(device.tables()).ok())
			.map(|tables| (tables.clone(), SavePlace::Device))
			.or_else(|| {
				session_user.map(|(_, session, _, _, _)| {
					(session.tables().clone(), SavePlace::Surface)
				})
			});
		// a designation that failed is refused, never the account's instead,
		// and one of many people's is no one's of them
		let designated = self
			.public
			.designated(holder)
			.filter(|_| !is_connected && !is_shared);
		let (public, public_granted) = match designated {
			Some(public) => {
				(layer(Some(public), LayerStore::Memory).xsome(), None)
			}
			None => match self.account_public.get(subject) {
				Ok(account) if !is_shared => (
					LayerStore::Store(account.tables.clone()).xsome(),
					account.granted.clone(),
				),
				_ => (None, None),
			},
		};
		let (user, package, session, home) = (
			match is_connected {
				true => space.map(Ok),
				false => self.user.designated(holder),
			},
			self.package.designated(holder),
			match is_shared {
				true => None,
				false => self.session_layer(
					holder,
					session_user
						.filter(|_| is_connected)
						.map(|(surface, ..)| surface),
				),
			},
			self.home
				.designated(subject)
				.and_then(Result::ok)
				.filter(|_| !is_connected && !is_shared),
		);
		if user.is_none()
			&& lent.is_none()
			&& package.is_none()
			&& session.is_none()
			&& home.is_none()
			&& public.is_none()
			&& !is_shared
		{
			return None;
		}
		// a visitor's package layer is its origin's, whatever its
		// declaration attaches in this build
		let (package, package_client) =
			match (self.keys.holds(holder), &self.origin) {
				(true, _) => (
					layer(
						package,
						LayerStore::Refused(
							"nothing designates a `PackageTableStore` for it"
								.into(),
						),
					),
					None,
				),
				(false, Some(_)) if self.routes.is_empty() => (
					LayerStore::Refused(
						format!(
							"{}, and its package serves no records route \
							 (`<ServeRecords/>`)",
							PackageTableStore::UNREACHABLE
						)
						.into(),
					),
					None,
				),
				(false, Some(origin)) => {
					let (store, client) = self.through(origin, holder);
					(LayerStore::Store(store), Some(client))
				}
				(false, None) => (
					LayerStore::Refused(
						format!(
							"{}, and this runtime opened its package from no \
							 origin",
							PackageTableStore::UNREACHABLE
						)
						.into(),
					),
					None,
				),
			};
		// what somebody may read and change of the package's is what its
		// server would let them, and what is on no page is its own process's
		let caller = PageCaller::reader(
			is_connected,
			is_shared,
			session_user.and_then(|(_, _, _, _, account)| account),
			page_caller,
		);
		let runtime_tables = match session_user.filter(|_| is_connected) {
			None => Err(Records::NO_RUNTIME_TABLES.into()),
			Some((surface, ..)) => self
				.connected_runtime(
					holder,
					surface,
					user.is_some().then_some(&caller),
					upstream.as_ref(),
				)
				.map_err(|err| err.to_string().into()),
		};
		let place = match &user {
			Some(_) => None,
			None => lent.as_ref().map(|(_, place)| *place),
		};
		let runtime = match &package_client {
			_ if is_connected || is_shared => {
				Err(Records::NO_CONNECTED_RUNTIME.into())
			}
			Some(client) => {
				self.account_runtime(subject, client, upstream.as_ref())
			}
			None => Err(Records::NO_RUNTIME.into()),
		};
		Records {
			user: match is_shared {
				true => LayerStore::Unkept(
					"this page is no one user's, shown to everyone here at \
					 once or to somebody who left, so nothing saved in it is \
					 anyone's: open it in a browser to keep your own"
						.into(),
				),
				false => layer(
					user,
					lent.map_or(LayerStore::Memory, |(tables, _)| {
						LayerStore::Store(tables)
					}),
				),
			},
			place,
			package,
			session,
			home,
			public,
			public_granted,
			package_address: upstream
				.as_ref()
				.map(|upstream| upstream.package.unpinned()),
			upstream,
			sync: match self.sync.designated(holder) {
				Some(Ok(store)) if !is_connected => Ok(store),
				Some(Err(err)) => Err(err.to_string().into()),
				_ => Err(Records::NO_SYNC.into()),
			},
			collections: default(),
			runtime,
			runtime_tables,
			nudge: self
				.user
				.declaration(holder)
				.ok()
				.or_else(|| {
					self.device.get(holder).ok().map(DeviceTables::tables)
				})
				.filter(|_| !is_connected)
				.and_then(|tables| self.nudges.get(tables).ok())
				.cloned(),
			package_client,
			caller,
			access: default(),
			space: None,
		}
		.xsome()
	}
}

#[cfg(test)]
mod test {
	use super::LayerStore;
	use crate::prelude::*;
	use beet_core::prelude::*;

	fn counter() -> RecordId {
		RecordId::inline(DocPath::parse("routes/index.md").unwrap(), vec![
			EntityKey::parse("0/Instance.0").unwrap(),
			EntityKey::ROOT,
		])
	}

	fn tables() -> TableStore { TableStore::new(InMemoryTableStore::new()) }

	fn records() -> Records { Records::user(tables()) }

	/// Somebody connected to a server is told why what a runtime keeps for
	/// them is not reached there, signed in or not.
	#[cfg(all(feature = "atproto", feature = "json"))]
	#[beet_core::test]
	fn a_connected_user_reaches_no_runtime() {
		let mut world = CorePlugin::world();
		for account in [UserAccount::default(), UserAccount {
			did: Some(Did::parse("did:web:ada.example").unwrap()),
			..default()
		}] {
			let surface = world
				.spawn((
					ConnectedUser,
					SurfaceUserTables::new(tables()),
					account,
				))
				.id();
			let page = world.spawn(UserSurfaceRef(surface)).id();
			world
				.with_state::<RecordsQuery, _>(|query| query.of(page))
				.unwrap()
				.runtime_sync()
				.err()
				.unwrap()
				.to_string()
				.xpect_contains("never over a connection to a server");
		}
	}

	/// A read with nothing stored answers the default and writes nothing;
	/// a write stores what was set over it, a float included.
	#[beet_core::test]
	async fn completes_a_read_from_its_default() {
		let records = records();
		let default = value!({ "count": 0, "label": "beets" });
		records
			.get(&counter(), default.clone())
			.await
			.unwrap()
			.xpect_eq(default.clone());
		records.stored(&counter()).await.unwrap().xpect_none();
		records
			.put(&counter(), value!({ "count": 3, "scale": 0.5 }))
			.await
			.unwrap();
		records
			.get(&counter(), default)
			.await
			.unwrap()
			.xpect_eq(value!({ "count": 3, "label": "beets", "scale": 0.5 }));
		records.remove(&counter()).await.unwrap();
		records.stored(&counter()).await.unwrap().xpect_none();
	}

	/// A row of `org.beet.patch`, keyed by the digest of its target and
	/// carrying the target itself.
	#[beet_core::test]
	async fn stores_a_patch_row() {
		let store = tables();
		Records::user(store.clone())
			.put(&counter(), value!({ "count": 3 }))
			.await
			.unwrap();
		let row = store
			.get("org.beet.patch", Records::table_key(&counter()).1)
			.await
			.unwrap()
			.unwrap()
			.into_row();
		row.field("target")
			.unwrap()
			.clone()
			.xpect_eq(Value::str(counter().to_string()));
		row.field("$type")
			.unwrap()
			.clone()
			.xpect_eq(Value::str("org.beet.patch"));
	}

	/// A named record lives in its collection's layer, listed by key, and
	/// a collection nothing declares, or a layer with no store, is refused
	/// by name.
	#[beet_core::test]
	async fn routes_a_named_record_by_owner() {
		let visits = Nsid::parse("org.beet.beetmania.visits").unwrap();
		let todos = Nsid::parse("org.beet.beetmania.todo").unwrap();
		let records = records()
			.with_collection(visits.clone(), Owner::Package)
			.with_collection(todos.clone(), Owner::User);
		let todo = RecordId::named(
			todos.clone(),
			Rkey::parse("3lf2a7kq3xc2a").unwrap(),
		);
		records
			.put(&todo, value!({ "title": "plant", "done": false }))
			.await
			.unwrap();
		records.list(&todos).await.unwrap().xpect_eq(vec![(
			Rkey::parse("3lf2a7kq3xc2a").unwrap(),
			Ok(value!({ "title": "plant", "done": false })),
		)]);
		records
			.get(&RecordId::named(visits, Rkey::SELF), value!({ "count": 0 }))
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("org.beet.beetmania.visits/self")
			.xpect_contains("no store");
		records
			.put(
				&RecordId::named(
					Nsid::parse("org.beet.chat.post").unwrap(),
					Rkey::SELF,
				),
				value!({}),
			)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("nothing declares");
	}

	/// A tree built for a session its package designates no user tables for
	/// keeps its user's records in that session's, a draft within it holding
	/// its edits over them until a save writes beneath it.
	#[beet_core::test]
	async fn a_session_keeps_its_users_records_where_none_are_designated() {
		let mut world = StorePlugin.into_world();
		let root = world.spawn(PackageStore::root(BlobStore::temp())).id();
		let surface = tables();
		let page = world
			.spawn((ChildOf(root), SurfaceUserTables::new(surface.clone())))
			.id();
		let draft = tables();
		let section = world
			.spawn((ChildOf(page), draft.clone(), SessionTableStore))
			.id();
		let records = world
			.with_state::<RecordsQuery, _>(|query| query.of(section))
			.unwrap();
		records.in_memory(&counter()).xpect_false();
		records
			.put(&counter(), value!({ "count": 1 }))
			.await
			.unwrap();
		Records::user(draft)
			.stored(&counter())
			.await
			.unwrap()
			.xpect_some();
		records
			.without_session()
			.put(&counter(), value!({ "count": 2 }))
			.await
			.unwrap();
		Records::user(surface)
			.get(&counter(), value!({}))
			.await
			.unwrap()
			.xpect_eq(value!({ "count": 2 }));
	}

	/// A user record lives in its package's `UserTableStore`, in a session
	/// under a subtree wrapped in one, while a package record is refused by
	/// name where no `PackageTableStore` is designated.
	#[beet_core::test]
	async fn resolves_a_layer_per_owner() {
		let mut world = StorePlugin.into_world();
		let root = world.spawn(PackageStore::root(BlobStore::temp())).id();
		let page = world.spawn(ChildOf(root)).id();
		let of = |world: &mut World, subject| {
			world.with_state::<RecordsQuery, _>(|query| query.of(subject))
		};
		of(&mut world, page).xpect_none();

		let user = tables();
		world.spawn((ChildOf(root), user.clone(), UserTableStore));
		let session = tables();
		let section = world
			.spawn((ChildOf(page), session.clone(), SessionTableStore))
			.id();
		let inside = world.spawn(ChildOf(section)).id();
		let records = of(&mut world, page).unwrap();
		records.in_memory(&counter()).xpect_false();
		records
			.put(&counter(), value!({ "count": 1 }))
			.await
			.unwrap();
		Records::user(user)
			.stored(&counter())
			.await
			.unwrap()
			.xpect_some();
		of(&mut world, inside)
			.unwrap()
			.put(&counter(), value!({ "count": 2 }))
			.await
			.unwrap();
		Records::user(session)
			.get(&counter(), value!({}))
			.await
			.unwrap()
			.xpect_eq(value!({ "count": 2 }));

		let visits = Nsid::parse("org.beet.beetmania.visits").unwrap();
		records
			.with_collection(visits.clone(), Owner::Package)
			.get(&RecordId::named(visits, Rkey::SELF), value!({}))
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("org.beet.beetmania.visits/self")
			.xpect_contains("`PackageTableStore`");
	}

	fn todos() -> Nsid { Nsid::parse("org.beet.beetmania.todo").unwrap() }

	fn seed(title: &str) -> Seed {
		Seed::new(
			"bafyseed",
			value!({ "3lf2a7kq3xc2a": { "title": title, "done": false } }),
		)
		.unwrap()
	}

	fn seeded(store: &TableStore, title: &str) -> Records {
		Records::user(store.clone())
			.with_collection(todos(), Owner::User)
			.with_seed(&todos(), seed(title))
			.unwrap()
	}

	fn todo(key: &str) -> RecordId {
		RecordId::named(todos(), Rkey::parse(key).unwrap())
	}

	/// A seed is read through before any write, writing nothing; the first
	/// write copies it once with the mark, after which an author's changed
	/// seed reaches a layer never written and not one written, and a
	/// collection emptied stays empty.
	#[beet_core::test]
	async fn reads_a_seed_through_until_the_first_write() {
		let (written, never) = (tables(), tables());
		let records = seeded(&written, "plant");
		records.list(&todos()).await.unwrap().len().xpect_eq(1);
		records
			.stored(&todo("3lf2a7kq3xc2a"))
			.await
			.unwrap()
			.xpect_eq(Some(value!({ "title": "plant", "done": false })));
		written
			.scan("org.beet.beetmania.todo", default())
			.await
			.unwrap()
			.rows
			.xpect_empty();

		records
			.put(
				&todo("3lf2a7kq3xd3b"),
				value!({ "title": "water", "done": false }),
			)
			.await
			.unwrap();
		written
			.get(
				"org.beet.core.seeded",
				Rkey::parse("org.beet.beetmania.todo").unwrap(),
			)
			.await
			.unwrap()
			.xpect_some();
		records.list(&todos()).await.unwrap().len().xpect_eq(2);

		// the author renames the seed's todo
		seeded(&written, "harvest")
			.stored(&todo("3lf2a7kq3xc2a"))
			.await
			.unwrap()
			.xpect_eq(Some(value!({ "title": "plant", "done": false })));
		seeded(&never, "harvest")
			.stored(&todo("3lf2a7kq3xc2a"))
			.await
			.unwrap()
			.xpect_eq(Some(value!({ "title": "harvest", "done": false })));

		for (key, _) in records.list(&todos()).await.unwrap() {
			records
				.remove(&RecordId::named(todos(), key))
				.await
				.unwrap();
		}
		records.list(&todos()).await.unwrap().xpect_empty();
	}

	/// A seeded record its user changed reverts to the seed, and one they
	/// created is refused, being deleted rather than reverted.
	#[beet_core::test]
	async fn a_seeded_record_reverts_to_its_seed() {
		let user = tables();
		let records = seeded(&user, "plant");
		let plant = todo("3lf2a7kq3xc2a");
		records
			.put(&plant, value!({ "title": "water", "done": true }))
			.await
			.unwrap();
		records
			.state(&plant)
			.await
			.unwrap()
			.xpect_eq(RecordState::Changed);
		records.revert(&plant).await.unwrap();
		records
			.state(&plant)
			.await
			.unwrap()
			.xpect_eq(RecordState::Upstream);
		records
			.stored(&plant)
			.await
			.unwrap()
			.xpect_eq(Some(value!({ "title": "plant", "done": false })));

		let own = todo("3lf2a7kq3xd3b");
		records
			.put(&own, value!({ "title": "own", "done": false }))
			.await
			.unwrap();
		records
			.revert(&own)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("deleted rather than reverted");
	}

	/// A user's layer kept in their own repo in a package's space, as a
	/// launch keeps it ([`PdsTableStore`]): a patch row, a seed
	/// copied with its mark and a named record are each a record there.
	#[cfg(feature = "dag_cbor")]
	#[beet_core::test]
	async fn keeps_a_layer_in_a_repo() {
		let space = Pds::temp().package_space("todos").unwrap();
		space.create_space().await.unwrap();
		let store = TableStore::new(PdsTableStore::new(space.clone()));
		let records = seeded(&store, "plant");
		records
			.put(&counter(), value!({ "count": 3 }))
			.await
			.unwrap();
		records
			.put(&todo("3lf2a7kq3xd3b"), value!({ "title": "water" }))
			.await
			.unwrap();
		records
			.get(&counter(), value!({ "count": 0 }))
			.await
			.unwrap()
			.xpect_eq(value!({ "count": 3 }));
		records.list(&todos()).await.unwrap().len().xpect_eq(2);
		for (collection, count) in [
			(PatchRecord::COLLECTION, 1),
			(SeededMark::COLLECTION, 1),
			(todos(), 2),
		] {
			space
				.list_records(&collection)
				.await
				.unwrap()
				.len()
				.xpect_eq(count);
		}
	}

	/// The todo collection's fields: a title and whether it is done.
	fn todo_fields() -> ValueSchema {
		ValueSchema::Struct(StructSchema {
			fields: vec![
				NamedFieldSchema::new("title", ValueSchema::String(default())),
				NamedFieldSchema::new("done", ValueSchema::Bool(default())),
			],
			..default()
		})
	}

	/// The todo collection with its fields given, kept in `store`.
	fn validated(store: &TableStore) -> Records {
		Records::user(store.clone())
			.with_collection(todos(), Owner::User)
			.with_fields(&todos(), todo_fields())
			.unwrap()
	}

	/// Store `value` as the todo `key` behind the seam's back, as an older
	/// release or another device wrote it.
	async fn plant(store: &TableStore, key: &str, value: Value) {
		Records::user(store.clone())
			.with_collection(todos(), Owner::User)
			.put(&todo(key), value)
			.await
			.unwrap();
	}

	/// A value the fields refuse fails the whole record `invalid`, naming the
	/// field, and the read rewrites nothing; a key they no longer declare is
	/// hidden on read and kept through a write.
	#[beet_core::test]
	async fn validates_a_named_record_as_it_reads() {
		let store = tables();
		plant(
			&store,
			"3lf2a7kq3xc2a",
			value!({ "title": "plant", "done": "yes" }),
		)
		.await;
		plant(
			&store,
			"3lf2a7kq3xd3b",
			value!({ "title": "water", "due": 3 }),
		)
		.await;
		let records = validated(&store);
		let default = value!({ "title": "", "done": false });
		let failure = records
			.get(&todo("3lf2a7kq3xc2a"), default.clone())
			.await
			.unwrap_err();
		failure.kind.xpect_eq(RecordFailureKind::Invalid);
		failure.message.as_str().xpect_contains("done");
		records
			.row(&todo("3lf2a7kq3xc2a"))
			.await
			.unwrap()
			.unwrap()
			.get("done")
			.unwrap()
			.clone()
			.xpect_eq(Value::str("yes"));
		// an added field reads its default, a removed one is hidden
		records
			.get(&todo("3lf2a7kq3xd3b"), default)
			.await
			.unwrap()
			.xpect_eq(value!({ "title": "water", "done": false }));
		records
			.list(&todos())
			.await
			.unwrap()
			.into_iter()
			.map(|(_, value)| value.is_ok())
			.collect::<Vec<_>>()
			.xpect_eq(vec![false, true]);
		// a write refused before the store sees it
		records
			.put(&todo("3lf2a7kq3xd3b"), value!({ "title": 7 }))
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("invalid");
		// a write carrying the undeclared key keeps it
		records
			.put(
				&todo("3lf2a7kq3xd3b"),
				value!({ "title": "water", "done": true, "due": 3 }),
			)
			.await
			.unwrap();
		records
			.stored(&todo("3lf2a7kq3xd3b"))
			.await
			.unwrap()
			.xpect_eq(Some(
				value!({ "title": "water", "done": true, "due": 3 }),
			));
	}

	/// Store a patch row at `key` naming no scene address, as a corrupt
	/// write or a release knowing more would.
	async fn plant_corrupt_patch(store: &TableStore, key: Rkey) {
		store
			.apply(vec![TableWrite::Put {
				table: PatchRecord::COLLECTION.as_str().into(),
				row: StoredRow::new(
					key,
					Row::from_value(value!({
						"$type": "org.beet.patch",
						"target": "elsewhere",
						"set": {}
					}))
					.unwrap(),
				)
				.unwrap(),
				precondition: Precondition::Any,
			}])
			.await
			.unwrap();
	}

	/// A row that does not decode is `unreadable`, and a layer with no store
	/// `refused`, neither read as absence.
	#[beet_core::test]
	async fn a_failure_is_never_absence() {
		let store = tables();
		plant_corrupt_patch(&store, Records::table_key(&counter()).1).await;
		Records::user(store)
			.stored(&counter())
			.await
			.unwrap_err()
			.kind
			.xpect_eq(RecordFailureKind::Unreadable);
		let visits = Nsid::parse("org.beet.beetmania.visits").unwrap();
		records()
			.with_collection(visits.clone(), Owner::Package)
			.stored(&RecordId::named(visits, Rkey::SELF))
			.await
			.unwrap_err()
			.kind
			.xpect_eq(RecordFailureKind::Refused);
	}

	/// A layer holding records written before its collection was seeded is
	/// marked by its next write and copies nothing, so emptying it never
	/// shows the seed.
	#[beet_core::test]
	async fn an_unmarked_layer_is_marked_by_its_next_write() {
		let store = tables();
		plant(&store, "3lf2a7kq3xd3b", value!({ "title": "water" })).await;
		let records = seeded(&store, "plant");
		records.remove(&todo("3lf2a7kq3xd3b")).await.unwrap();
		records.list(&todos()).await.unwrap().xpect_empty();
	}

	/// A first write removing a seed record copies the others alone.
	#[beet_core::test]
	async fn a_first_remove_copies_the_rest() {
		let store = tables();
		let records = Records::user(store.clone())
			.with_collection(todos(), Owner::User)
			.with_seed(
				&todos(),
				Seed::new(
					"bafyseed",
					value!({
						"3lf2a7kq3xc2a": { "title": "plant" },
						"3lf2a7kq3xd3b": { "title": "water" }
					}),
				)
				.unwrap(),
			)
			.unwrap();
		records.remove(&todo("3lf2a7kq3xc2a")).await.unwrap();
		records
			.list(&todos())
			.await
			.unwrap()
			.into_iter()
			.map(|(key, _)| key.to_string())
			.collect::<Vec<_>>()
			.xpect_eq(vec!["3lf2a7kq3xd3b".to_string()]);
	}

	/// A package designating its own tables alone keeps its users' records
	/// in memory, where nothing is stored of them, so a read finds none
	/// rather than refusing.
	#[beet_core::test]
	async fn keeps_a_users_records_in_memory() {
		let mut world = StorePlugin.into_world();
		let root = world.spawn(PackageStore::root(BlobStore::temp())).id();
		world.spawn((ChildOf(root), tables(), PackageTableStore));
		let page = world.spawn(ChildOf(root)).id();
		let records = world
			.with_state::<RecordsQuery, _>(|query| query.of(page))
			.unwrap();
		records.in_memory(&counter()).xpect_true();
		records.stored(&counter()).await.unwrap().xpect_none();
	}

	/// A page whose user left as it was built is nobody's, so what it goes on
	/// to save reaches neither the runtime's own records nor the package's.
	#[beet_core::test]
	async fn a_page_outliving_its_user_is_nobodys() {
		let mut world = StorePlugin.into_world();
		let root = world.spawn(PackageStore::root(BlobStore::temp())).id();
		let own = tables();
		world.spawn((ChildOf(root), own.clone(), UserTableStore));
		world.spawn((ChildOf(root), tables(), PackageTableStore));
		let surface = world.spawn(ConnectedUser).id();
		let page = world.spawn((ChildOf(root), UserSurfaceRef(surface))).id();
		world.entity_mut(surface).despawn();
		let records = world
			.with_state::<RecordsQuery, _>(|query| query.of(page))
			.unwrap();
		records
			.put(&counter(), value!({ "count": 1 }))
			.await
			.xpect_err();
		records
			.put(&todo("3lf2a7kq3xc2a"), value!({ "title": "plant" }))
			.await
			.xpect_err();
		own.tables().await.unwrap().xpect_empty();
	}

	/// What a runtime designates is its own, its public repo as its users'
	/// tables, so somebody connected reaches neither, nor their own signed out.
	#[beet_core::test]
	async fn a_connected_person_reaches_nothing_designated() {
		let mut world = StorePlugin.into_world();
		let root = world.spawn(PackageStore::root(BlobStore::temp())).id();
		let own = tables();
		world.spawn((ChildOf(root), own.clone(), UserTableStore));
		world.global_mut().insert((tables(), PublicTableStore));
		let surface = world.spawn(ConnectedUser).id();
		let mut records_of = |surface: Option<Entity>| {
			let page = world.spawn(ChildOf(root)).id();
			if let Some(surface) = surface {
				world.entity_mut(page).insert(UserSurfaceRef(surface));
			}
			world
				.with_state::<RecordsQuery, _>(|query| query.of(page))
				.unwrap()
		};
		let [runtimes, connected] = [None, Some(surface)].map(&mut records_of);
		runtimes.public.is_some().xpect_true();
		connected.public.is_none().xpect_true();
		connected
			.put(&counter(), value!({ "count": 1 }))
			.await
			.unwrap();
		own.tables().await.unwrap().xpect_empty();
	}

	/// The package's own server reads a caller's standing from the space where
	/// it is not already known, so a member of a group is admitted to a
	/// collection its members hold.
	#[cfg(all(feature = "atproto", feature = "json"))]
	#[beet_core::test]
	async fn reads_a_members_standing_from_the_space() {
		let ada = Did::parse("did:web:ada.example").unwrap();
		let space = Pds::temp().package_space("todos").unwrap();
		space.create_space().await.unwrap();
		space
			.update_space(SpacePolicy::of_group(&GroupPolicy::package()))
			.await
			.unwrap();
		let group = space.group_members(space.did()).unwrap();
		group.create_space().await.unwrap();
		group
			.put(&Rkeyed::new(
				MembershipRecord::rkey_of(&ada).unwrap(),
				MembershipRecord::new(vec![RoleId::MEMBER]),
			))
			.await
			.unwrap();
		let mut decl =
			CollectionDecl::table(todos(), RecordKeyKind::Tid, todo_fields());
		decl.owner = Owner::Package;
		decl.grants = Grants {
			read: vec![Grantee::Members],
			create: vec![Grantee::Members],
			delete: vec![Grantee::Members],
			set: None,
			fields: default(),
		};
		let records = records()
			.with_collections(&Collections(vec![decl]))
			.with_caller(Caller::Account(ada.clone()), CallerAccess::None)
			.with_space(SpaceMembers::new(space, Some(tables())));
		// None until it is read: ada is a member, so the read admits her.
		records
			.caller_access(&todos())
			.await
			.unwrap()
			.known()
			.unwrap()
			.read
			.xpect_true();
	}

	/// Someone connected to the package's own process changes its records as
	/// the package grants whoever they are signed in as, never as the package.
	#[beet_core::test]
	async fn a_connected_person_holds_what_they_are_granted() {
		let mut decl =
			CollectionDecl::table(todos(), RecordKeyKind::Tid, todo_fields());
		decl.owner = Owner::Package;
		decl.grants = Grants {
			read: vec![Grantee::Anyone],
			create: vec![Grantee::SignedIn],
			delete: vec![Grantee::Author],
			set: None,
			fields: default(),
		};
		let collections = Collections(vec![decl]);
		let mut world = StorePlugin.into_world();
		let root = world.spawn(PackageStore::root(BlobStore::temp())).id();
		world.spawn((ChildOf(root), tables(), PackageTableStore));
		let [ada, ben] = [
			"did:plc:adaaaaaaaaaaaaaaaaaaaaaa",
			"did:plc:benaaaaaaaaaaaaaaaaaaaaa",
		]
		.map(|did| UserAccount {
			did: Some(Did::parse(did).unwrap()),
			..default()
		});
		let [ada, ben, visitor] = [Some(ada), Some(ben), None].map(|account| {
			let mut surface = world.spawn(ConnectedUser);
			if let Some(account) = account {
				surface.insert(account);
			}
			surface.id()
		});
		let mut records_of = |user: Option<Entity>| {
			let page = world.spawn(ChildOf(root)).id();
			if let Some(user) = user {
				world.entity_mut(page).insert(UserSurfaceRef(user));
			}
			world
				.with_state::<RecordsQuery, _>(|query| query.of(page))
				.unwrap()
				.with_collections(&collections)
		};
		let [own, ada, ben, visitor] =
			[None, Some(ada), Some(ben), Some(visitor)].map(&mut records_of);
		let id = todo("3lf2a7kq3xc2a");
		let value = value!({ "title": "plant", "done": false });
		visitor.put(&id, value.clone()).await.xpect_err();
		ada.put(&id, value.clone()).await.unwrap();
		let holds = async |records: &Records| {
			records
				.user_holds(
					&todos(),
					Some(&Rkey::parse("3lf2a7kq3xc2a").unwrap()),
					RecordVerb::Delete,
					None,
				)
				.await
				.unwrap()
		};
		holds(&ada).await.xpect_true();
		for records in [&ben, &visitor] {
			holds(records).await.xpect_false();
			records.remove(&id).await.xpect_err();
		}
		ada.remove(&id).await.unwrap();
		// the package itself still writes as it will
		own.put(&id, value).await.unwrap();
	}

	/// A visitor, a runtime holding none of its package's runtime keys,
	/// reads its package layer through its origin's records route, one
	/// store for every `Records` of it, so a layer read once is never asked
	/// again; a package serving no route holds no such layer. A runtime
	/// holding the key reads its own tables, though it opened its package
	/// from an origin.
	#[beet_core::test]
	fn a_visitors_package_layer_is_one_store() {
		let mut world = StorePlugin.into_world();
		world.insert_resource(unanswered());
		let root = world.spawn(PackageStore::root(BlobStore::temp())).id();
		world.spawn((ChildOf(root), tables(), UserTableStore));
		let own = tables();
		world.spawn((ChildOf(root), own.clone(), PackageTableStore));
		let key = world.spawn((ChildOf(root), RuntimeKey::default())).id();
		let page = world.spawn(ChildOf(root)).id();
		let package_store = |world: &mut World| {
			world.with_state::<RecordsQuery, _>(|query| {
				query
					.of(page)
					.unwrap()
					.stores()
					.into_iter()
					.find(|(layer, _)| *layer == Layer::Package)
					.map(|(_, store)| store.clone())
			})
		};
		package_store(&mut world)
			.unwrap()
			.identity()
			.xpect_eq(own.identity());
		world.entity_mut(key).insert(RuntimeKeyring::refusing(
			RuntimeKey::LABEL,
			"another account's runtime",
		));
		package_store(&mut world).is_some().xpect_false();
		world.spawn(RecordsRoute);
		// the first held, so a second store could never share its address
		let first = package_store(&mut world).unwrap();
		first.identity().xpect_not_eq(own.identity());
		package_store(&mut world)
			.unwrap()
			.identity()
			.xpect_eq(first.identity());
	}

	fn upstream() -> UpstreamRecord {
		UpstreamRecord::new(
			PackageAddress::parse("@did:plc:7bxw2ljdoqcny4rio7oiqsru/site")
				.unwrap(),
		)
	}

	/// A session reads over the user's space, takes every write of the user's, shows what
	/// the user's space keeps until it is changed, refuses to remove what only the user's
	/// space holds, and an explicit save moves its value down.
	#[beet_core::test]
	async fn a_session_lays_over_the_users_space() {
		let (user, session) = (tables(), tables());
		Records::user(user.clone())
			.put(&counter(), value!({ "count": 1, "step": 2 }))
			.await
			.unwrap();
		let records = Records::user(user.clone()).with_session(session.clone());
		records.layer(&counter()).unwrap().xpect_eq(Layer::Session);
		records
			.get(&counter(), value!({}))
			.await
			.unwrap()
			.xpect_eq(value!({ "count": 1, "step": 2 }));
		records
			.remove(&counter())
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("held only below the Session layer");

		records
			.put(&counter(), value!({ "count": 5 }))
			.await
			.unwrap();
		records
			.get(&counter(), value!({}))
			.await
			.unwrap()
			.xpect_eq(value!({ "count": 5, "step": 2 }));
		Records::user(user.clone())
			.stored(&counter())
			.await
			.unwrap()
			.xpect_eq(Some(value!({ "count": 1, "step": 2 })));

		records.save(&counter()).await.unwrap();
		Records::user(user)
			.stored(&counter())
			.await
			.unwrap()
			.xpect_eq(Some(value!({ "count": 5, "step": 2 })));
		Records::user(session)
			.stored(&counter())
			.await
			.unwrap()
			.xpect_none();
	}

	/// Where nothing keeps the user's records, ie the server rendering a page
	/// whose browser does, a collection of theirs lists none as a read of one
	/// answers none, and is no failure.
	#[beet_core::test]
	async fn a_collection_nothing_keeps_lists_none() {
		let mut records =
			Records::user(tables()).with_collection(todos(), Owner::User);
		records.user = LayerStore::Memory;
		let kept = todo("3lf2a7kq3xc2a");
		records.stored(&kept).await.unwrap().xpect_none();
		records.list(&todos()).await.unwrap().xpect_empty();
		records
			.put(&kept, value!({ "title": "lost" }))
			.await
			.unwrap_err();
	}

	/// A session lists what it holds, inline and named, and only that: a
	/// record stored in the user's space alone is no draft.
	#[beet_core::test]
	async fn a_session_lists_its_drafts() {
		let user = tables();
		let records = Records::user(user.clone())
			.with_collection(todos(), Owner::User)
			.with_session(tables());
		Records::user(user)
			.with_collection(todos(), Owner::User)
			.put(&todo("3lf2a7kq3xc2b"), value!({ "title": "kept" }))
			.await
			.unwrap();
		records.drafted().await.unwrap().xpect_empty();
		records
			.is_drafted(&todo("3lf2a7kq3xc2b"))
			.await
			.unwrap()
			.xpect_false();
		records
			.put(&counter(), value!({ "count": 5 }))
			.await
			.unwrap();
		records
			.put(&todo("3lf2a7kq3xc2a"), value!({ "title": "drafted" }))
			.await
			.unwrap();
		records
			.drafted()
			.await
			.unwrap()
			.xpect_eq(vec![counter(), todo("3lf2a7kq3xc2a")]);
		records.is_drafted(&counter()).await.unwrap().xpect_true();
		records
			.is_drafted(&todo("3lf2a7kq3xc2b"))
			.await
			.unwrap()
			.xpect_false();
		// no session, no drafts
		records
			.without_session()
			.drafted()
			.await
			.unwrap()
			.xpect_empty();
	}

	/// The user's space is created by its first write, the upstream it follows
	/// written beside it, and never by a read.
	#[beet_core::test]
	async fn creates_the_users_space_on_the_first_write() {
		let user = tables();
		let records = Records::user(user.clone()).with_upstream(upstream());
		let held = async |store: &TableStore| {
			store
				.get("org.beet.upstream", UpstreamRecord::rkey())
				.await
				.unwrap()
				.map(|row| row.into_row().field("package").cloned())
		};
		records.get(&counter(), value!({})).await.unwrap();
		held(&user).await.xpect_none();
		records
			.put(&counter(), value!({ "count": 1 }))
			.await
			.unwrap();
		held(&user).await.xpect_eq(Some(Some(Value::str(
			"@did:plc:7bxw2ljdoqcny4rio7oiqsru/site",
		))));
		// a session's writes create nothing below it
		let fresh = tables();
		Records::user(fresh.clone())
			.with_upstream(upstream())
			.with_session(tables())
			.put(&counter(), value!({ "count": 1 }))
			.await
			.unwrap();
		held(&fresh).await.xpect_none();
	}

	/// Where a record stands: a default alone is the release's, a seed
	/// record copied and left alone still upstream's, and what the user's space
	/// changes or adds local.
	#[beet_core::test]
	async fn tells_where_a_record_stands() {
		let store = tables();
		let records = seeded(&store, "plant");
		records
			.state(&counter())
			.await
			.unwrap()
			.xpect_eq(RecordState::Upstream);
		records
			.state(&todo("3lf2a7kq3xc2a"))
			.await
			.unwrap()
			.xpect_eq(RecordState::Upstream);
		records
			.state(&todo("3lf2a7kq3xd3b"))
			.await
			.unwrap()
			.xpect_eq(RecordState::Absent);
		records
			.put(&todo("3lf2a7kq3xd3b"), value!({ "title": "water" }))
			.await
			.unwrap();
		records
			.state(&todo("3lf2a7kq3xd3b"))
			.await
			.unwrap()
			.xpect_eq(RecordState::Local);
		// the first write copied the seed record unchanged
		records
			.state(&todo("3lf2a7kq3xc2a"))
			.await
			.unwrap()
			.xpect_eq(RecordState::Upstream);
		records
			.put(
				&todo("3lf2a7kq3xc2a"),
				value!({ "title": "harvest", "done": false }),
			)
			.await
			.unwrap();
		records
			.state(&todo("3lf2a7kq3xc2a"))
			.await
			.unwrap()
			.xpect_eq(RecordState::Changed);
		records
			.put(&counter(), value!({ "count": 1 }))
			.await
			.unwrap();
		records
			.state(&counter())
			.await
			.unwrap()
			.xpect_eq(RecordState::Changed);
	}

	/// Write `patch` straight into `store` as a layer keeps it.
	async fn put_patch_row(store: &TableStore, patch: PatchRecord) {
		let row = AtprotoValue::try_from(Value::from_serde(&patch).unwrap())
			.unwrap()
			.into_record(&PatchRecord::COLLECTION)
			.unwrap()
			.into_wire()
			.xmap(Row::from_value)
			.unwrap();
		store
			.put(
				PatchRecord::COLLECTION.as_str(),
				StoredRow::new(patch.rkey(), row).unwrap(),
				Precondition::Any,
			)
			.await
			.unwrap();
	}

	/// Discarding one path restores what the layers below show there while
	/// another keeps its patch, and a patch only a layer below holds is
	/// never removed from above (item 73's discard and removal).
	#[beet_core::test]
	async fn discards_one_path_and_refuses_one_held_below() {
		let (package, user) = (tables(), tables());
		let patch = |target: &str, hue: u32| {
			PatchRecord::parse(target, PatchOp::Set(value!({ "hue": hue })))
				.unwrap()
		};
		let theme = "main.bsx#router/org.beet.ui#theme";
		let card = "main.bsx#card/org.beet.ui#theme";
		put_patch_row(&package, patch(theme, 10)).await;
		let records = Records::user(user).with_package(package);
		records.put_patch(patch(theme, 30)).await.unwrap();
		records.put_patch(patch(card, 40)).await.unwrap();
		let target =
			|text: &str| SceneAddress::parse(text, AddressRoot::Scene).unwrap();
		records.remove_patch(&target(theme)).await.unwrap();
		records
			.patches()
			.await
			.unwrap()
			.iter()
			.map(|held| (held.layer(), held.patch().target().to_string()))
			.collect::<Vec<_>>()
			.xpect_eq(vec![
				(Layer::Package, theme.to_string()),
				(Layer::User, card.to_string()),
			]);
		records
			.remove_patch(&target(theme))
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("held only in the Package layer");
		records
			.remove_patch(&target("main.bsx#gone/org.beet.ui#theme"))
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("no layer holds");
	}

	/// Each layer's patches in layer order, an author's left to their
	/// branch, and the user's home read by collection.
	#[beet_core::test]
	async fn lists_each_layers_patches() {
		let (package, user, session, home) =
			(tables(), tables(), tables(), tables());
		let theme = |hue: u32| {
			PatchRecord::parse(
				"main.bsx#router/org.beet.ui#theme",
				PatchOp::Set(value!({ "hue": hue })),
			)
			.unwrap()
		};
		put_patch_row(&package, theme(10)).await;
		put_patch_row(&package, theme(20).with_branch(BranchName::MAIN)).await;
		put_patch_row(&user, theme(30)).await;
		put_patch_row(&session, theme(40)).await;
		let records = Records::user(user)
			.with_package(package)
			.with_session(session)
			.with_home(home.clone());
		records
			.patches()
			.await
			.unwrap()
			.iter()
			.map(|patch| (patch.layer(), patch.patch().op().clone()))
			.collect::<Vec<_>>()
			.xpect_eq(vec![
				(Layer::Package, PatchOp::Set(value!({ "hue": 10 }))),
				(Layer::User, PatchOp::Set(value!({ "hue": 30 }))),
				(Layer::Session, PatchOp::Set(value!({ "hue": 40 }))),
			]);

		let collection = Nsid::parse("org.beet.ui.theme").unwrap();
		records.home(&collection).await.unwrap().xpect_none();
		Records::user(home)
			.with_collection(collection.clone(), Owner::User)
			.put(
				&RecordId::named(collection.clone(), Rkey::SELF),
				value!({ "scheme": "dark" }),
			)
			.await
			.unwrap();
		records
			.home(&collection)
			.await
			.unwrap()
			.xpect_eq(Some(value!({ "scheme": "dark" })));
	}

	/// A user's record of a collection written under a session lands in
	/// the session and reads back as the session's own, the user's space untouched.
	#[beet_core::test]
	async fn reads_the_sessions_own_record() {
		let (user, session) = (tables(), tables());
		let collection = Nsid::parse("org.beet.ui.theme").unwrap();
		let records = Records::user(user.clone())
			.with_collection(collection.clone(), Owner::User);
		let records = records.with_session(session);
		records
			.put(
				&RecordId::named(collection.clone(), Rkey::SELF),
				value!({ "scheme": "Light" }),
			)
			.await
			.unwrap();
		records
			.stored(&RecordId::named(collection.clone(), Rkey::SELF))
			.await
			.unwrap()
			.xpect_eq(Some(value!({ "scheme": "Light" })));
		Records::user(user)
			.with_collection(collection.clone(), Owner::User)
			.stored(&RecordId::named(collection, Rkey::SELF))
			.await
			.unwrap()
			.xpect_none();
	}

	/// A patch is written to the user's space like a record, creating it, and a
	/// reset discards everything the user's space holds while the session and the
	/// package's tables are left alone.
	#[beet_core::test]
	async fn resets_the_users_space() {
		let (user, package) = (tables(), tables());
		let visits = Nsid::parse("org.beet.beetmania.visits").unwrap();
		let records = Records::user(user.clone())
			.with_package(package.clone())
			.with_upstream(upstream())
			.with_collection(todos(), Owner::User)
			.with_collection(visits.clone(), Owner::Package);
		let hue = PatchRecord::parse(
			"main.bsx#router/org.beet.ui#theme",
			PatchOp::Set(value!({ "hue": 300 })),
		)
		.unwrap();
		records.put_patch(hue.clone()).await.unwrap();
		user.get("org.beet.upstream", UpstreamRecord::rkey())
			.await
			.unwrap()
			.xpect_some();
		records
			.put(&todo("3lf2a7kq3xc2a"), value!({ "title": "plant" }))
			.await
			.unwrap();
		let count = RecordId::named(visits, Rkey::SELF);
		records.put(&count, value!({ "count": 3 })).await.unwrap();
		records.patches().await.unwrap().len().xpect_eq(1);

		records.reset().await.unwrap();
		records.patches().await.unwrap().xpect_empty();
		records.list(&todos()).await.unwrap().xpect_empty();
		user.get("org.beet.upstream", UpstreamRecord::rkey())
			.await
			.unwrap()
			.xpect_none();
		records
			.stored(&count)
			.await
			.unwrap()
			.xpect_eq(Some(value!({ "count": 3 })));

		records.put_patch(hue.clone()).await.unwrap();
		records.remove_patch(hue.target()).await.unwrap();
		records.patches().await.unwrap().xpect_empty();
	}

	/// The user's space on two devices syncing with one upstream: each one's todo
	/// and the seed's mark reach the other, and a reset of one device reads
	/// upstream's again by the next sync, writing nothing upstream.
	#[beet_core::test]
	async fn syncs_the_users_space_between_devices() {
		let upstream = tables();
		let device = |store: &TableStore| {
			seeded(store, "plant").with_sync(upstream.clone())
		};
		let (first, second) = (tables(), tables());
		let (first, second) = (device(&first), device(&second));
		first
			.put(&todo("3lf2a7kq3xc2b"), value!({ "title": "water" }))
			.await
			.unwrap();
		first.sync().await.unwrap().pushed.len().xpect_eq(3);
		second.sync().await.unwrap().pulled.len().xpect_eq(3);
		let titles = async |records: &Records| {
			records
				.list(&todos())
				.await
				.unwrap()
				.into_iter()
				.map(|(_, todo)| {
					todo.unwrap()["title"].as_str().unwrap().to_string()
				})
				.collect::<Vec<_>>()
		};
		titles(&second).await.xpect_eq(vec!["plant", "water"]);

		second.reset().await.unwrap();
		titles(&second).await.xpect_eq(vec!["plant"]);
		second.sync().await.unwrap().pushed.xpect_empty();
		titles(&second).await.xpect_eq(vec!["plant", "water"]);
	}

	/// A record a seed gave each device alike is removed by the one that
	/// removed it, whichever syncs first, and a change of it is kept.
	#[beet_core::test]
	async fn a_removed_seed_record_stays_removed() {
		let plant = todo("3lf2a7kq3xc2a");
		for is_changed in [false, true] {
			for is_removed_first in [true, false] {
				let upstream = tables();
				let device = |store: TableStore| {
					seeded(&store, "plant").with_sync(upstream.clone())
				};
				let (laptop, phone) = (device(tables()), device(tables()));
				laptop.remove(&plant).await.unwrap();
				let changed = match is_changed {
					true => plant.clone(),
					false => todo("3lf2a7kq3xc2b"),
				};
				phone
					.put(&changed, value!({ "title": "water" }))
					.await
					.unwrap();
				let order = match is_removed_first {
					true => [&laptop, &phone, &laptop],
					false => [&phone, &laptop, &phone],
				};
				for device in order {
					device.sync().await.unwrap();
				}
				for device in [&laptop, &phone] {
					device.stored(&changed).await.unwrap().xpect_some();
					device
						.stored(&plant)
						.await
						.unwrap()
						.is_some()
						.xpect_eq(is_changed);
					device.sync().await.unwrap().is_empty().xpect_true();
				}
			}
		}
	}

	/// A seed record its user removed and put back is theirs, so no sync
	/// removes it, neither here nor from another device that knew it removed.
	#[beet_core::test]
	async fn a_seed_record_put_back_stays() {
		let plant = todo("3lf2a7kq3xc2a");
		let upstream = tables();
		let device = |store: TableStore| {
			seeded(&store, "plant").with_sync(upstream.clone())
		};
		let (laptop, phone) = (device(tables()), device(tables()));
		let value = laptop.stored(&plant).await.unwrap().unwrap();
		laptop.remove(&plant).await.unwrap();
		laptop.sync().await.unwrap();
		phone
			.put(&todo("3lf2a7kq3xc2b"), value!({ "title": "water" }))
			.await
			.unwrap();
		for device in [&phone, &laptop, &phone] {
			device.sync().await.unwrap();
		}
		phone.stored(&plant).await.unwrap().xpect_none();
		for (from, to) in [(&laptop, &phone), (&phone, &laptop)] {
			from.put(&plant, value.clone()).await.unwrap();
			for device in [from, to, from, to] {
				device.sync().await.unwrap();
				from.stored(&plant).await.unwrap().xpect_some();
			}
			to.stored(&plant).await.unwrap().xpect_some();
			to.remove(&plant).await.unwrap();
			for device in [to, from] {
				device.sync().await.unwrap();
				device.stored(&plant).await.unwrap().xpect_none();
			}
		}
		// and one put back before the sync that next finds it gone
		let (laptop, upstream) = (tables(), tables());
		let laptop = seeded(&laptop, "plant").with_sync(upstream);
		laptop.remove(&plant).await.unwrap();
		laptop.sync().await.unwrap();
		laptop.put(&plant, value).await.unwrap();
		for _ in 0..2 {
			laptop.sync().await.unwrap();
			laptop.stored(&plant).await.unwrap().xpect_some();
		}
	}

	/// A seed record removed elsewhere stays removed where a device is first
	/// given the seed as it syncs, however far it is.
	#[beet_core::test]
	async fn a_seed_copied_as_a_sync_runs_stays_removed() {
		let plant = todo("3lf2a7kq3xc2a");
		let water = todo("3lf2a7kq3xc2b");
		for steps in 0..24 {
			let upstream = tables();
			let laptop = seeded(&tables(), "plant").with_sync(upstream.clone());
			laptop.remove(&plant).await.unwrap();
			laptop.sync().await.unwrap();
			// each step of a sync giving way to the write
			let yielding =
				TableStore::new(FaultyTableStore::over(upstream).yielding());
			let phone = seeded(&tables(), "plant").with_sync(yielding);
			let (synced, written) =
				futures_lite::future::zip(phone.sync(), async {
					for _ in 0..steps {
						futures_lite::future::yield_now().await;
					}
					phone.put(&water, value!({ "title": "water" })).await
				})
				.await;
			synced.unwrap();
			written.unwrap();
			for device in [&phone, &laptop] {
				device.sync().await.unwrap();
				device.stored(&plant).await.unwrap().xpect_none();
				device.stored(&water).await.unwrap().xpect_some();
			}
		}
	}

	/// Two tabs each writing a collection first keep both writes, the seed one
	/// copies never laid over what the other wrote.
	#[beet_core::test]
	async fn a_seed_is_copied_over_nothing() {
		let store = TableStore::new(
			FaultyTableStore::new(InMemoryTableStore::new()).yielding(),
		);
		let (first, second) =
			(seeded(&store, "plant"), seeded(&store, "plant"));
		let (plant, water) = (todo("3lf2a7kq3xc2a"), todo("3lf2a7kq3xc2b"));
		let (changed, added) = futures_lite::future::zip(
			first.put(&plant, value!({ "title": "plant the beans" })),
			second.put(&water, value!({ "title": "water" })),
		)
		.await;
		changed.unwrap();
		added.unwrap();
		for (id, title) in [(plant, "plant the beans"), (water, "water")] {
			first
				.stored(&id)
				.await
				.unwrap()
				.unwrap()
				.get_path(&[FieldSegment::key("title")])
				.unwrap()
				.xpect_eq(Value::from(title));
		}
	}

	/// A tab that read a record before another changed it writes back only
	/// what its user did, whichever store keeps it.
	#[beet_core::test]
	async fn a_stale_page_undoes_nothing() {
		let records = records();
		let id = RecordId::parse("main.bsx#0/org.beet.core#value").unwrap();
		let read = value!({ "count": 1, "title": "beans" });
		records.put(&id, read.clone()).await.unwrap();
		records
			.change_from(
				&id,
				Some(&read),
				value!({ "count": 2, "title": "beans" }).xsome(),
			)
			.await
			.unwrap();
		// the other tab, unsetting its title
		records
			.change_from(&id, Some(&read), value!({ "count": 1 }).xsome())
			.await
			.unwrap();
		records
			.stored(&id)
			.await
			.unwrap()
			.xpect_eq(Some(value!({ "count": 2 })));
		// and setting nothing any more, over what the first set
		records
			.change_from(&id, value!({ "title": "beans" }).xref().xsome(), None)
			.await
			.unwrap();
		records
			.stored(&id)
			.await
			.unwrap()
			.xpect_eq(Some(value!({ "count": 2 })));
		records
			.change_from(&id, value!({ "count": 2 }).xref().xsome(), None)
			.await
			.unwrap();
		records.stored(&id).await.unwrap().xpect_none();
		// what one unset last stays unset, whatever a stale page still shows
		records
			.change_from(
				&id,
				Some(&read),
				value!({ "count": 1, "title": "leeks" }).xsome(),
			)
			.await
			.unwrap();
		records
			.stored(&id)
			.await
			.unwrap()
			.xpect_eq(Some(value!({ "title": "leeks" })));
	}

	/// REGRESSION: a guest signing a book lost the one who signed it since it
	/// was read, the whole list written over theirs.
	#[beet_core::test]
	async fn an_addition_to_a_list_is_kept() {
		let records = records();
		let id = RecordId::parse("main.bsx#0/org.beet.core#value").unwrap();
		let book = |guests: &[&str]| {
			let guests = guests.iter().copied().map(Value::str).collect();
			Value::Map(Map::new([("guests", Value::List(guests))]))
		};
		let sign = async |read: Option<Value>, next: &[&str]| {
			records
				.change_from(&id, read.as_ref(), book(next).xsome())
				.await
				.unwrap();
			records.stored(&id).await.unwrap().unwrap()
		};
		sign(None, &["ada"]).await.xpect_eq(book(&["ada"]));
		// two who each read an empty book, then two who read the one name
		sign(None, &["bob"]).await.xpect_eq(book(&["ada", "bob"]));
		sign(book(&["ada"]).xsome(), &["ada", "cy"])
			.await
			.xpect_eq(book(&["ada", "bob", "cy"]));
		// anything else done to the list is the writer's
		sign(book(&["ada", "bob"]).xsome(), &["bob"])
			.await
			.xpect_eq(book(&["bob"]));
	}

	/// REGRESSION: a page left open on a shared record undid what another
	/// person had changed of it, sending every field it showed with the one
	/// its user typed in.
	#[beet_core::test]
	async fn a_stale_page_undoes_nothing_shared() {
		let mut decl =
			CollectionDecl::table(todos(), RecordKeyKind::Tid, todo_fields());
		decl.owner = Owner::Package;
		let records = Records::user(tables())
			.with_package(tables())
			.with_collections(&Collections(vec![decl]));
		let id = todo("3lf2a7kq3xc2a");
		let read = value!({ "title": "plant", "done": false });
		let change = async |next: Value| {
			records.change_from(&id, Some(&read), next.xsome()).await
		};
		// one shown by its defaults alone is created
		records
			.change_from(
				&id,
				RecordRead::unheld(read.clone()),
				read.clone().xsome(),
			)
			.await
			.unwrap();
		// one page ticks it, another renames it, each since it read it
		change(value!({ "title": "plant", "done": true }))
			.await
			.unwrap();
		change(value!({ "title": "plant the beans", "done": false }))
			.await
			.unwrap();
		records.stored(&id).await.unwrap().xpect_eq(Some(
			value!({ "title": "plant the beans", "done": true }),
		));
		// removed by one, it is brought back by no other's edit
		records.remove(&id).await.unwrap();
		change(value!({ "title": "plant the peas", "done": false }))
			.await
			.unwrap_err()
			.downcast_ref::<RemovedMeanwhile>()
			.xpect_some();
		records.stored(&id).await.unwrap().xpect_none();
	}

	/// A sync landing as a home's record is changed is changed too.
	#[beet_core::test]
	async fn a_home_changed_meanwhile_keeps_both() {
		let home = FaultyTableStore::over(tables()).yielding();
		let records =
			Records::user(tables()).with_home(TableStore::new(home.clone()));
		let theme = nsid!("org.beet.ui.theme");
		let set = async |key: &str, value: &str| {
			records
				.change_home(&theme, |held| {
					let mut held = held.unwrap_or(Value::Map(default()));
					held.set_path(&[FieldSegment::key(key)], value).unwrap();
					Some(held)
				})
				.await
				.unwrap()
		};
		futures_lite::future::zip(set("scheme", "Dark"), set("accent", "beet"))
			.await;
		records
			.home(&theme)
			.await
			.unwrap()
			.unwrap()
			.xpect_eq(value!({ "accent": "beet", "scheme": "Dark" }));
	}

	/// A space syncing with nothing is refused by name.
	#[beet_core::test]
	async fn refuses_a_sync_with_nothing() {
		records()
			.sync()
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("`SyncTableStore`");
	}

	/// A row that reads as no patch is listed as unreadable, the rest of
	/// its layer read as patches beside it.
	#[beet_core::test]
	async fn a_corrupt_patch_row_spares_its_layer() {
		let store = tables();
		let records = Records::user(store.clone());
		records
			.put_patch(
				PatchRecord::parse(
					"main.bsx#router/org.beet.ui#theme",
					PatchOp::Set(value!({ "hue": 300 })),
				)
				.unwrap(),
			)
			.await
			.unwrap();
		plant_corrupt_patch(&store, Rkey::digest("corrupt")).await;
		let read = records.read_patches().await;
		read.patches.len().xpect_eq(1);
		read.unreadable.len().xpect_eq(1);
		read.unreadable[0].layer().xpect_eq(Layer::User);
	}

	/// A layer whose patches cannot be listed, a visitor's origin out of
	/// reach, is listed as such, the other layers read beside it.
	#[beet_core::test]
	async fn an_unlisted_layer_spares_the_rest() {
		let store = tables();
		let records = Records::user(store.clone())
			.with_package(unanswered().store().clone());
		records
			.put_patch(
				PatchRecord::parse(
					"main.bsx#router/org.beet.ui#theme",
					PatchOp::Set(value!({ "hue": 300 })),
				)
				.unwrap(),
			)
			.await
			.unwrap();
		let read = records.read_patches().await;
		read.patches.len().xpect_eq(1);
		read.unlisted.len().xpect_eq(1);
		read.unlisted[0].layer().xpect_eq(Layer::Package);
		read.unlisted[0]
			.to_string()
			.xpect_contains("no origin answers");
		records
			.patches()
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("the Package layer's patches could not be listed");
	}

	/// A caller told no by the package's server reads a refusal, never a
	/// record out of reach, which asks them to try again: only a server that
	/// did not answer, or could not check who they are, is that.
	#[beet_core::test]
	async fn a_refused_read_is_no_silence() {
		let held = |kind| {
			OriginRecords::new(RecordsClient::new("records:test", move |_| {
				let refusal = GrantRefusal {
					collection: todos(),
					key: Rkey::SELF,
					verb: RecordVerb::Read,
					field: None,
					caller: Caller::Anonymous,
					kind: GrantRefusalKind::clone(&kind),
				};
				Box::pin(async move { RecordsClient::refusal(&refusal) })
			}))
		};
		let holders = vec![Grantee::Members];
		for (origin, kind) in [
			(
				held(GrantRefusalKind::NotHeld {
					holders: holders.clone(),
				}),
				RecordFailureKind::Refused,
			),
			(
				held(GrantRefusalKind::Unread {
					holders,
					why: "its host is down".into(),
				}),
				RecordFailureKind::Unreachable,
			),
			(unanswered(), RecordFailureKind::Unreachable),
		] {
			let records = Records::user(tables())
				.with_package(origin.store().clone())
				.with_collection(todos(), Owner::Package);
			records
				.get(&RecordId::named(todos(), Rkey::SELF), value!({}))
				.await
				.unwrap_err()
				.kind
				.xpect_eq(kind);
			records
				.list(&todos())
				.await
				.unwrap_err()
				.kind
				.xpect_eq(kind);
		}
	}

	/// What nobody signed out reads is refused them here, every way a page
	/// reads it, its origin never asked, while what anyone reads is asked for.
	#[beet_core::test]
	async fn a_read_for_nobody_is_refused_unasked() {
		let origin = unanswered();
		let id = todo("3lf2a7kq3xc2a");
		let kinds = async |reader: Grantee| {
			let is_public = reader == Grantee::Anyone;
			let mut decl = CollectionDecl::table(
				todos(),
				RecordKeyKind::Tid,
				todo_fields(),
			)
			.with_grant(RecordVerb::Read, [reader])
			.with_grant(RecordVerb::Create, [Grantee::SignedIn]);
			decl.owner = Owner::Package;
			let records = Records::user(tables())
				.with_package(origin.store().clone())
				.with_package_client(origin.client().clone())
				.with_collections(&Collections(vec![decl]));
			// who may add is asked of the origin too, where it may be
			records
				.user_holds(&todos(), None, RecordVerb::Create, None)
				.await
				.ok()
				.xpect_eq((!is_public).then_some(false));
			GrantRefusal::is_settled(
				&records
					.known(&todos(), &Rkey::parse("3lf2a7kq3xc2a").unwrap())
					.await
					.unwrap_err(),
			)
			.xpect_eq(!is_public);
			[
				records.list(&todos()).await.unwrap_err().kind,
				records.get(&id, value!({})).await.unwrap_err().kind,
				records.row(&id).await.unwrap_err().kind,
			]
		};
		for reader in [Grantee::Members, Grantee::SignedIn, Grantee::Author] {
			kinds(reader)
				.await
				.xpect_eq([(); 3].map(|_| RecordFailureKind::Refused));
		}
		kinds(Grantee::Anyone)
			.await
			.xpect_eq([(); 3].map(|_| RecordFailureKind::Unreachable));
	}

	/// The records of an origin that answers nothing.
	fn unanswered() -> OriginRecords {
		OriginRecords::new(RecordsClient::new("no origin", |_| {
			Box::pin(async { bevybail!("no origin answers") })
		}))
	}

	/// The shop the profile cases open, and the two records of Ada's it
	/// requests.
	fn shop() -> PackageAddress {
		PackageAddress::parse("@did:plc:beet/shop").unwrap()
	}
	fn bluesky_profile() -> RecordId {
		RecordId::named(
			Nsid::parse("app.bsky.actor.profile").unwrap(),
			Rkey::SELF,
		)
	}
	fn home_profile() -> RecordId {
		RecordId::named(Nsid::parse("org.beet.profile").unwrap(), Rkey::SELF)
	}

	/// The shop's permission to take `actions` on `id` where it lives.
	fn permission(
		id: &RecordId,
		from: CollectionSource,
		actions: &[PermissionAction],
	) -> Permission {
		Permission::new(&Records::table_key(id).0, from, actions).unwrap()
	}

	/// Ada's home and public repo, each holding her profile, and the
	/// shop's records over them, its entry requesting `home_actions` of her
	/// home profile and `update` of her public one.
	struct Ada {
		home: TableStore,
		public: TableStore,
		space: TableStore,
	}

	impl Ada {
		async fn new() -> Self {
			let ada = Self {
				home: tables(),
				public: tables(),
				space: tables(),
			};
			let plant = async |store: &TableStore, id: &RecordId, value| {
				Records::user(store.clone())
					.with_collection(Records::table_key(id).0, Owner::User)
					.put(id, value)
					.await
					.unwrap();
			};
			plant(
				&ada.public,
				&bluesky_profile(),
				value!({ "displayName": "Ada" }),
			)
			.await;
			plant(
				&ada.home,
				&home_profile(),
				value!({ "address": { "city": "Melbourne" } }),
			)
			.await;
			ada
		}

		fn shop(&self, home_actions: &[PermissionAction]) -> Records {
			Records::user(self.space.clone())
				.with_home(self.home.clone())
				.with_public(self.public.clone())
				.with_package_address(&shop())
				.with_permissions(
					Records::table_key(&bluesky_profile()).0,
					CollectionSource::Public,
					vec![permission(
						&bluesky_profile(),
						CollectionSource::Public,
						&[PermissionAction::Update],
					)],
				)
				.with_permissions(
					Records::table_key(&home_profile()).0,
					CollectionSource::Home,
					vec![permission(
						&home_profile(),
						CollectionSource::Home,
						home_actions,
					)],
				)
		}

		fn authorizations(&self) -> Authorizations {
			Authorizations::new(self.home.clone())
		}

		/// Authorize what the shop requests of `id`, as an Allow does.
		async fn authorize(&self, records: &Records, id: &RecordId) {
			let (_, requested) = records.requested(id).unwrap();
			self.authorizations()
				.authorize(&shop(), &requested.permissions)
				.await
				.unwrap();
		}
	}

	/// The public profile is read with no permission, the home one refused
	/// until authorized, then read through on every read with nothing
	/// copied into the shop's space, so a move to Hobart is seen at once.
	#[beet_core::test]
	async fn reads_a_profile_by_permission() {
		let ada = Ada::new().await;
		let shop = ada.shop(&[PermissionAction::Read]);
		shop.stored(&bluesky_profile())
			.await
			.unwrap()
			.xpect_eq(Some(value!({ "displayName": "Ada" })));
		let refused = shop.stored(&home_profile()).await.unwrap_err();
		refused.kind.xpect_eq(RecordFailureKind::Unauthorized);
		refused.message.as_str().xpect_contains(
			"`@did:plc:beet/shop` may not read `org.beet.profile` in the user's home",
		);
		shop.authorization().await.unwrap().xpect_none();

		ada.authorize(&shop, &home_profile()).await;
		shop.get(&home_profile(), value!({}))
			.await
			.unwrap()
			.xpect_eq(value!({ "address": { "city": "Melbourne" } }));
		// the move, made in her home
		Records::user(ada.home.clone())
			.with_collection(Records::table_key(&home_profile()).0, Owner::User)
			.put(&home_profile(), value!({ "address": { "city": "Hobart" } }))
			.await
			.unwrap();
		shop.stored(&home_profile())
			.await
			.unwrap()
			.xpect_eq(Some(value!({ "address": { "city": "Hobart" } })));
		shop.list(&Records::table_key(&home_profile()).0)
			.await
			.unwrap()
			.len()
			.xpect_eq(1);
		// nothing of hers lands in the shop's space
		ada.space
			.scan("org.beet.profile", default())
			.await
			.unwrap()
			.rows
			.xpect_empty();
		ada.space
			.scan(UpstreamRecord::COLLECTION.as_str(), default())
			.await
			.unwrap()
			.rows
			.xpect_empty();
	}

	/// A write to a public repo is refused without an authorization and
	/// allowed with one, an action the entry never requested refused
	/// whatever is authorized.
	#[beet_core::test]
	async fn writes_a_public_repo_by_permission() {
		let ada = Ada::new().await;
		let shop = ada.shop(&[PermissionAction::Read]);
		let err = shop
			.put(&bluesky_profile(), value!({ "displayName": "Ada L" }))
			.await
			.unwrap_err();
		let refusal = PermissionRefusal::of(&err).unwrap();
		refusal.action.xpect_eq(PermissionAction::Update);
		refusal.unrequested().xpect_false();
		ada.authorize(&shop, &bluesky_profile()).await;
		shop.put(&bluesky_profile(), value!({ "displayName": "Ada L" }))
			.await
			.unwrap();
		shop.stored(&bluesky_profile())
			.await
			.unwrap()
			.xpect_eq(Some(value!({ "displayName": "Ada L" })));
		// requested to read and update, never to delete
		let err = shop.remove(&bluesky_profile()).await.unwrap_err();
		PermissionRefusal::of(&err)
			.unwrap()
			.unrequested()
			.xpect_true();
		err.to_string()
			.xpect_contains("requests only to read and update it");
	}

	/// What a user granted of their public repo as they signed in needs no
	/// second authorization in their home, one that no longer covers what
	/// the entry requests refused as ever.
	#[beet_core::test]
	async fn writes_a_public_repo_by_its_grant() {
		let ada = Ada::new().await;
		let granted_to = |package, action| PublicGrant {
			package,
			permissions: vec![permission(
				&bluesky_profile(),
				CollectionSource::Public,
				&[action],
			)],
		};
		let granted = |action| granted_to(shop(), action);
		let shop = ada
			.shop(&[PermissionAction::Read])
			.with_public_granted(granted(PermissionAction::Update));
		shop.put(&bluesky_profile(), value!({ "displayName": "Ada L" }))
			.await
			.unwrap();
		// neither another action's grant nor another package's covers it
		let florist = PackageAddress::parse("@did:plc:beet/florist").unwrap();
		for granted in [
			granted(PermissionAction::Create),
			granted_to(florist, PermissionAction::Update),
		] {
			let err = shop
				.clone()
				.with_public_granted(granted)
				.put(&bluesky_profile(), value!({ "displayName": "Ada" }))
				.await
				.unwrap_err();
			PermissionRefusal::of(&err)
				.unwrap()
				.action
				.xpect_eq(PermissionAction::Update);
		}
	}

	/// With nobody signed in a public repo holds nothing, and a write to it
	/// is refused by why.
	#[beet_core::test]
	async fn a_visitor_has_no_public_repo() {
		let ada = Ada::new().await;
		let mut shop = ada.shop(&[PermissionAction::Read]);
		let profiles = Records::table_key(&bluesky_profile()).0;
		shop.is_signed_out(&profiles).xpect_false();
		shop.public = None;
		shop.is_signed_out(&profiles).xpect_true();
		shop.stored(&bluesky_profile()).await.unwrap().xpect_none();
		shop.list(&profiles).await.unwrap().xpect_empty();
		shop.with_public_granted(PublicGrant {
			package: super::test::shop(),
			permissions: vec![permission(
				&bluesky_profile(),
				CollectionSource::Public,
				&[PermissionAction::Update],
			)],
		})
		.put(&bluesky_profile(), value!({ "displayName": "Ada" }))
		.await
		.unwrap_err()
		.to_string()
		.xpect_contains("nobody is signed in");
	}

	/// A release requesting one more action is refused until that is
	/// authorized too, a revoke ends the next read, and a collection
	/// nothing declares is refused by name.
	#[beet_core::test]
	async fn prompts_again_and_revokes() {
		let ada = Ada::new().await;
		let first = ada.shop(&[PermissionAction::Read]);
		ada.authorize(&first, &home_profile()).await;
		first.stored(&home_profile()).await.unwrap().xpect_some();

		let next =
			ada.shop(&[PermissionAction::Read, PermissionAction::Update]);
		next.stored(&home_profile())
			.await
			.unwrap_err()
			.kind
			.xpect_eq(RecordFailureKind::Unauthorized);
		ada.authorize(&next, &home_profile()).await;
		next.put(&home_profile(), value!({ "address": { "city": "Hobart" } }))
			.await
			.unwrap();

		ada.authorizations()
			.revoke(&shop(), Some(&Records::table_key(&home_profile()).0))
			.await
			.unwrap()
			.xpect_true();
		next.stored(&home_profile())
			.await
			.unwrap_err()
			.kind
			.xpect_eq(RecordFailureKind::Unauthorized);
		// the public permission was never authorized
		ada.authorizations().list().await.unwrap().xpect_empty();

		let undeclared =
			RecordId::named(Nsid::parse("org.beet.diary").unwrap(), Rkey::SELF);
		next.stored(&undeclared)
			.await
			.unwrap_err()
			.message
			.as_str()
			.xpect_contains("a collection nothing declares");
	}
}
