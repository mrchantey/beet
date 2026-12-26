//! [`SessionTableStore`] and [`HomeTableStore`], the two layers of
//! [`Records`] found by ancestry, and [`PublicTableStore`], the user's public repo:
//! each the nearest designation at or above the entity asking.
use crate::prelude::*;
use beet_core::prelude::*;
use bevy::ecs::system::SystemParam;

/// Designates the [`TableStore`] declared on this entity as a session layer
/// for the subtree it wraps (design item 156): every record of its users
/// beneath it, inline or of a collection theirs, is written here and read
/// over what they keep, so it lives and dies with the session while what
/// they kept before shows through until it is changed. A package's own
/// records stay in its tables.
///
/// ```html
/// <section {(InMemoryTableStore, SessionTableStore)}>..</section>
/// ```
///
/// Declared above pages many people are shown at once, ie over ssh, each has a
/// layer of their own in its place ([`SurfaceSessionTables`]), and a page shown
/// to all of them at once has none.
///
/// A record built by code names no place and so has no address: it stays
/// on its entity, the session holding it as it holds the subtree's.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, Default)]
pub struct SessionTableStore;

/// On the surface of a terminal session: the session's own tables, gone with
/// it, which tell of each write to them ([`TableWrites`]). They keep its user's
/// records in the trees built for it ([`UserSurfaceRef`]) where the package
/// designates no [`UserTableStore`] and no device of its user's own does
/// ([`DeviceTables`]), and always those of a [`ConnectedUser`] who is signed
/// out. A [`Draft`](https://docs.rs/beet_scene)
/// within such a tree still holds its edits until they are saved here.
#[derive(Debug, Clone, Component)]
pub struct SurfaceUserTables {
	/// The tables, every write told.
	tables: TableStore,
	/// The same tables, telling nobody.
	quiet: TableStore,
	writes: TableWrites,
}

impl SurfaceUserTables {
	/// A session's records kept in `quiet`.
	pub fn new(quiet: TableStore) -> Self {
		let (tables, writes) = TableWrites::of(quiet.clone());
		Self {
			tables,
			quiet,
			writes,
		}
	}

	/// The tables its user's records are read from and written to.
	pub fn tables(&self) -> &TableStore { &self.tables }

	/// What is told of each write to [`tables`](Self::tables), and the same
	/// tables for whoever follows it, whose own writes are told to nobody.
	pub fn follow(&self) -> (TableStore, TableWrites) {
		(self.quiet.clone(), self.writes.clone())
	}
}

impl Default for SurfaceUserTables {
	fn default() -> Self {
		Self::new(TableStore::new(InMemoryTableStore::new()))
	}
}

/// On the surface of a [`ConnectedUser`]: their own session layer, in memory
/// and gone with it, standing for a [`SessionTableStore`] declared above pages
/// other people are shown too, whose drafts would be everyone's.
#[derive(Debug, Clone, Component)]
pub struct SurfaceSessionTables(pub TableStore);

impl Default for SurfaceSessionTables {
	fn default() -> Self { Self(TableStore::new(InMemoryTableStore::new())) }
}

/// On the surface of someone connected to a runtime many people use at once,
/// ie over ssh: their records in the trees built for it ([`UserSurfaceRef`]) are
/// theirs alone. Signed in, they are kept in their own space for the package
/// ([`AccountSpaceTables`]), and signed out in the surface's tables
/// ([`SurfaceUserTables`]), gone as they disconnect. The [`UserTableStore`] the
/// package designates, the [`DeviceTables`] of the runtime, its
/// [`HomeTableStore`] and its [`PublicTableStore`] are the runtime's own, so
/// never read as theirs. A record of a collection `kept="runtime"` is kept in
/// their partition of the [`RuntimeTableStore`] their server designates, being
/// their package's runtime, for as long as their account names it
/// ([`SurfaceRuntime`]). A [`SessionTableStore`] declared within their own
/// page is theirs, and above it stands for one of their own
/// ([`SurfaceSessionTables`]).
///
/// A page still being built as they disconnect is left nobody's
/// ([`UserlessPage`]), so what it does reaches no records of the runtime's own.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Component)]
#[component(on_remove = ConnectedUser::on_remove())]
#[require(SurfaceUserTables, SurfaceSessionTables, SurfaceRuntime)]
pub struct ConnectedUser;

impl ConnectedUser {
	/// The `on_remove` hook: leave each page shown to them nobody's.
	fn on_remove() -> impl FnOnce(
		bevy::ecs::world::DeferredWorld,
		bevy::ecs::lifecycle::HookContext,
	) {
		|mut world, cx| {
			let pages = world
				.get::<UserSurfaceRefs>(cx.entity)
				.map(|shows| shows.iter().collect::<Vec<_>>())
				.unwrap_or_default();
			for page in pages {
				world.commands().entity(page).try_insert(UserlessPage);
			}
		}
	}
}

/// On the root of a page that is no one user's: one a runtime builds once and
/// shows on every surface at it, ie a chat's, or one whose surface closed as it
/// was built. The records of a user in it read as their defaults and saving one
/// is refused.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Component)]
pub struct UserlessPage;

/// Designates the [`TableStore`] declared on this entity as the user's home on this
/// device (design items 135 and 140): records that apply in every package
/// this runtime opens. A record whose collection is a component type's
/// ([`DefId::collection`]) lays over every component of that type, ie
/// `org.beet.ui.theme/self` holding `{ "scheme": "dark" }` over every
/// `Theme`, in packages whose authors never thought of it.
///
/// Declared by the runtime above whatever package it opens, never by a
/// package, since it is the user's and not the author's: on the global
/// entity, which every subject reaches by ancestry, or on a launch's root.
///
/// ```html
/// <LocalStorageStore store_name="home" {(JsonTableStore, HomeTableStore)}/>
/// ```
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, Default)]
pub struct HomeTableStore;

impl HomeTableStore {
	/// The IndexedDB database a browser runtime keeps its user's home in.
	pub const DEVICE_DB: &'static str = "beet:home";
	/// The directory below the user's data directory a terminal keeps it in.
	#[cfg(all(feature = "fs", not(target_arch = "wasm32")))]
	const TERMINAL_DIR: &'static str = "beet/home";

	/// The home a runtime keeps on its device, for the global entity: in a
	/// browser, tables in IndexedDB, which the tab and its service worker
	/// both read, held as tables alone so no blob lookup ever finds them.
	/// `None` elsewhere, a [`terminal`](Self::terminal)'s being asked for by
	/// the terminal, once it knows it serves one person.
	///
	/// ## Errors
	/// Errors as the tables do over their store.
	pub fn device() -> Result<Option<(TableStore, Self)>> {
		cfg_if! {
			if #[cfg(all(target_arch = "wasm32", feature = "std"))] {
				(
					JsonTableStore::over(BlobStore::new(IndexedDbStore::new(
						Self::DEVICE_DB,
					)))?,
					Self,
				)
					.xsome()
					.xok()
			} else {
				Ok(None)
			}
		}
	}

	/// The home of whoever is at a terminal, for the global entity of a
	/// process serving nobody else: tables in the user's data directory
	/// ([`fs_ext::data_dir`]), one home whichever package they open.
	///
	/// ## Errors
	/// Errors where there is no data directory.
	#[cfg(all(feature = "fs", not(target_arch = "wasm32")))]
	pub fn terminal() -> Result<(TableStore, Self)> {
		let dir = AbsPath::new(fs_ext::data_dir()?.join(Self::TERMINAL_DIR))?;
		(
			JsonTableStore::over(BlobStore::new(FsStore::new(dir)))?,
			Self,
		)
			.xok()
	}
}

/// Designates the [`TableStore`] declared on this entity as the user's
/// public repo, where a `<Collection from="public">`
/// lives: read by anyone, so a package reads it with no permission, and
/// written by a package only as the [`AuthorizationRecord`] the user's home
/// holds for it allows. No layer: a record of it is the record, laid over
/// nothing.
///
/// Declared by the runtime above whatever package it opens, as
/// [`HomeTableStore`] is; undeclared, it is the repo of the account the user
/// is signed in as ([`AccountPublicTables`]), as it always is for a
/// [`ConnectedUser`].
///
/// ```html
/// <InMemoryTableStore {PublicTableStore}/>
/// ```
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, Default)]
pub struct PublicTableStore;

/// The public repo of the account a user is signed in as, beside its
/// [`UserAccount`]: what a
/// `<Collection from="public">` reads and writes where nothing designates a
/// [`PublicTableStore`]. Lent by the sign in, never authored.
#[derive(Debug, Clone, Component)]
pub struct AccountPublicTables {
	/// The repo's tables.
	pub tables: TableStore,
	/// What the user granted as they signed in, `None` for a session no
	/// package asked for.
	pub granted: Option<PublicGrant>,
}

/// The home the account a runtime's user is signed in as keeps, its own repo
/// in its [`SpaceRef::home`], beside its
/// [`UserAccount`]: what the [`HomeTableStore`] on this device is synced
/// with, so what they set on one device they find on another. Lent by a sign
/// in granted the whole home (`AtprotoOAuth::HOME`), never authored, and
/// never read by a page: the device's copy is what a runtime reads, online
/// or not.
#[derive(Debug, Clone, Component, Deref)]
pub struct AccountHomeTables(pub TableStore);

/// The space a [`ConnectedUser`] keeps for the one package they signed in to,
/// their own repo in it ([`UpstreamRecord::space_of`]), beside their
/// [`UserAccount`]: where their records of that package are read and written.
/// Lent by the sign in, never authored.
#[derive(Debug, Clone, Component)]
pub struct AccountSpaceTables {
	/// The package, by the key of its space
	/// ([`UpstreamRecord::space_key`]).
	pub package: Rkey,
	/// The repo's tables.
	pub tables: TableStore,
}

/// What a user granted one package of their public repo, at their own server
/// as they signed in on its pages: an authorization needing no second one in
/// their home. Another package in the same page, ie a dependency's, has none
/// of it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublicGrant {
	/// The package that asked.
	pub package: PackageAddress,
	/// What it was granted.
	pub permissions: Vec<Permission>,
}

impl PublicGrant {
	/// Whether this grants `package` each of `permissions`.
	pub fn covers(
		&self,
		package: Option<&PackageAddress>,
		permissions: &[Permission],
	) -> bool {
		package.is_some_and(|package| {
			package.unpinned() == self.package.unpinned()
		}) && Permission::cover(&self.permissions, permissions)
	}
}

/// Resolves the tables a designation `M` found by ancestry marks for an
/// entity: the nearest designation at or above it, through a
/// [`ScopeOf`] to the global entity.
#[derive(SystemParam)]
pub struct NearestTablesQuery<'w, 's, M: Component> {
	nearest:
		AncestorQuery<'w, 's, (Entity, Option<&'static TableStore>), With<M>>,
}

impl<M: Component> NearestTablesQuery<'_, '_, M> {
	/// The declaration designated nearest `subject`, whether or not its table
	/// store has attached, `None` where nothing at or above it designates any.
	pub fn declaration(&self, subject: Entity) -> Option<Entity> {
		self.nearest.get(subject).ok().map(|(entity, _)| entity)
	}

	/// The tables designated nearest `subject` or why they cannot be had,
	/// `None` where nothing at or above it designates any.
	pub fn designated(&self, subject: Entity) -> Option<Result<TableStore>> {
		let (entity, store) = self.nearest.get(subject).ok()?;
		store
			.cloned()
			.ok_or_else(|| {
				bevyhow!(
					"`{}` at {entity}, nearest {subject}, never attached a \
					 table store: give it a table store declaration, ie \
					 `<InMemoryTableStore {{{}}}/>`",
					ShortName::of::<M>(),
					ShortName::of::<M>(),
				)
			})
			.xsome()
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	fn tables() -> TableStore { TableStore::new(InMemoryTableStore::new()) }

	/// The nearest designation wins, a subtree's over the global entity's,
	/// and one that never attached a store is refused by name.
	#[beet_core::test]
	fn finds_the_nearest() {
		let mut world = StorePlugin.into_world();
		world.global_mut().insert((tables(), HomeTableStore));
		// as it landed, which a browser's tab wraps
		let home = world.global().get::<TableStore>().cloned().unwrap();
		let root = world.spawn_empty().id();
		let section = world.spawn((ChildOf(root), SessionTableStore)).id();
		let inside = world.spawn(ChildOf(section)).id();
		world
			.with_state::<NearestTablesQuery<HomeTableStore>, _>(|query| {
				query.designated(inside).unwrap().unwrap()
			})
			.same(&home)
			.xpect_true();
		world
			.with_state::<NearestTablesQuery<SessionTableStore>, _>(|query| {
				(
					query.designated(root).is_none(),
					query.designated(inside).unwrap().unwrap_err().to_string(),
				)
			})
			.xmap(|(none, err)| {
				none.xpect_true();
				err.xpect_contains("`SessionTableStore`")
					.xpect_contains("never attached");
			});
	}
}
