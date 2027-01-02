//! [`PackageFiles`]: what a [`DocPath`] resolves in, and which package an
//! entity belongs to.
use crate::prelude::*;
use alloc::collections::BTreeMap;
use alloc::sync::Arc;
use beet_core::prelude::*;
use bevy::ecs::lifecycle::HookContext;
use bevy::ecs::system::SystemParam;
use bevy::ecs::world::DeferredWorld;

/// A package's files: the store rooted at the folder holding its entry,
/// which every [`DocPath`] at or under this entity resolves in
/// ([`PackageFilesQuery::resolve`]). The runtime's own package is the
/// [`PackageStore`] scoped to its entry's folder; a package loaded beside
/// it carries its own.
///
/// A field's type says which store its path is of: a [`DocPath`] names a file
/// of the package, whatever scoped store it is written under, and any other
/// path one in the nearest [`BlobStore`], ie what a toolset reads and writes
/// beneath a [`FolderPath`]. Nothing hands out the package's files as a store, so no
/// reader picks between them.
///
/// Landed on an entry's root by its load; a tree built apart from it (a page
/// rendering for one request) reads it through its [`ScopeOf`].
///
/// A dependency's files are mounted beneath the prefix its documents name it
/// by ([`with_dependency`](Self::with_dependency)), reached only through the
/// names it exports, and a dependency's own scene reads its paths in its own
/// files while staying of the package that runs it
/// ([`reading`](Self::reading)).
///
/// It also says which package an entity belongs to: its [`root`](Self::root),
/// the entity a fresh one is first inserted on, which every copy carries, so
/// a tree built apart from its entry, or an instance built within it, is of
/// the package it was read from. The package of an entity is the root of the
/// nearest of these at or above it, never that nearest entity itself.
#[derive(Debug, Clone, Component)]
#[component(on_insert = PackageFiles::claim_root)]
pub struct PackageFiles {
	/// The store rooted at the package's entry folder.
	store: BlobStore,
	/// The entity the package was loaded onto, `None` until first inserted.
	root: Option<Entity>,
	/// Whether a first insert roots the package where it lands, false for
	/// files that belong to no package.
	claims: bool,
	/// Each dependency's exported names and files, by the prefix its
	/// documents are named by.
	dependencies: Arc<BTreeMap<PackageName, (ExportedNames, BlobStore)>>,
	/// The files as the package runs on them, `None` where it follows them.
	held: Option<HeldFiles>,
}

impl PackageFiles {
	/// The package whose entry is at `entry` in `package_store`.
	pub fn of_entry(package_store: &BlobStore, entry: &FwdPath) -> Self {
		match entry.parent().filter(|folder| !folder.is_empty()) {
			Some(folder) => Self::new(package_store.with_subfolder(folder)),
			None => Self::new(package_store.clone()),
		}
	}

	/// The package `store` is rooted at.
	pub fn new(store: BlobStore) -> Self {
		Self {
			store,
			root: None,
			claims: true,
			dependencies: default(),
			held: None,
		}
	}

	/// Run on the files as `held` has them rather than follow them.
	pub fn with_held(mut self, held: HeldFiles) -> Self {
		self.held = Some(held);
		self
	}

	/// Files a tree no entry loaded reads, belonging to no package wherever
	/// they are carried.
	fn unrooted(store: BlobStore) -> Self {
		Self {
			claims: false,
			..Self::new(store)
		}
	}

	/// Mount the dependency `prefix`'s files, `store`, reached through the
	/// `names` it exports.
	pub fn with_dependency(
		mut self,
		prefix: PackageName,
		names: ExportedNames,
		store: BlobStore,
	) -> Self {
		Arc::make_mut(&mut self.dependencies).insert(prefix, (names, store));
		self
	}

	/// The files of a dependency, `store`, as a scene of it reads them where
	/// this package runs it: its paths resolve in its own files while it
	/// stays of this package, whose tables it writes.
	pub fn reading(&self, store: BlobStore) -> Self {
		Self {
			store,
			dependencies: default(),
			held: None,
			..self.clone()
		}
	}

	/// The entity this package was loaded onto, the one a copy was read
	/// from, `None` for one never inserted.
	pub fn root(&self) -> Option<Entity> { self.root }

	/// Root the package standing at `root` at `fresh` instead, in every copy of
	/// its files, now its entry was stood up again there: what its declarations
	/// are found by ([`OwnPackageQuery`]) is the root each copy names.
	pub fn move_root(world: &mut World, root: Entity, fresh: Entity) {
		for mut files in world
			.query::<&mut Self>()
			.iter_mut(world)
			.filter(|files| files.root == Some(root))
		{
			files.root = Some(fresh);
		}
	}

	/// Where the package's files live, for an error naming the package.
	pub fn describe(&self) -> String {
		match self.store.subfolder().is_empty() {
			true => self.store.describe(),
			false => format!(
				"{} at `{}`",
				self.store.describe(),
				self.store.subfolder()
			),
		}
	}

	/// Insert hook: a fresh package roots at the entity it lands on, a copy
	/// keeps the root it was read from.
	fn claim_root(mut world: DeferredWorld, cx: HookContext) {
		if let Some(mut files) = world.get_mut::<PackageFiles>(cx.entity)
			&& files.claims
			&& files.root.is_none()
		{
			files.root = Some(cx.entity);
		}
	}

	/// The file `document` names, its extension as written
	/// ([`Blob::complete`]).
	///
	/// # Errors
	/// Errors when the reference is no path within the package.
	pub fn resolve(&self, document: &DocPath) -> Result<Blob> {
		let path = document.fwd_path()?;
		let (prefix, name) = match path.as_str().split_once('/') {
			Some((prefix, name)) => (prefix, name),
			None => (path.as_str(), ""),
		};
		let Some((prefix, (names, store))) = PackageName::parse(prefix)
			.ok()
			.and_then(|prefix| self.dependencies.get_key_value(&prefix))
		else {
			return self.store.blob(path).xok();
		};
		let name = FwdPath::new(name)?;
		let file = match names.get(&name) {
			Some(file) => file.clone(),
			None => match names.completions(&name).as_slice() {
				[found] => names.get(found).cloned().unwrap_or_default(),
				_ => bevybail!("`{document}` names nothing `{prefix}` exports"),
			},
		};
		store.blob(file).xok()
	}

	/// The file `document` names as the package runs on it, to read and never
	/// to write: as it was taken up where the package holds its files
	/// ([`HeldFiles`]), else the file itself ([`resolve`](Self::resolve)).
	///
	/// ## Errors
	/// Errors as [`resolve`](Self::resolve) does.
	pub fn read_as_held(&self, document: &DocPath) -> Result<Blob> {
		let blob = self.resolve(document)?;
		self.as_held(&blob).unwrap_or(blob).xok()
	}

	/// The file `blob` is of the package, as it was taken up, `None` where it
	/// is no file of it or is not held.
	pub fn as_held(&self, blob: &Blob) -> Option<Blob> {
		let held = self.held.as_ref()?;
		let subfolder = self.store.subfolder();
		let full = blob.store().subfolder().join(blob.path());
		if blob.store().root_key() != self.store.root_key() {
			return None;
		}
		match subfolder.is_empty() {
			true => Some(full),
			false => full.strip_prefix(&subfolder),
		}
		.and_then(|path| held.blob(&path))
	}

	/// The path of `blob` in the package, its path in its own store when that
	/// store is elsewhere: the inverse of [`resolve`](Self::resolve).
	pub fn path_of(&self, blob: &Blob) -> FwdPath {
		let subfolder = self.store.subfolder();
		let full = blob.store().subfolder().join(blob.path());
		(blob.store().root_key() == self.store.root_key())
			.then(|| match subfolder.is_empty() {
				true => Some(full.clone()),
				false => full.strip_prefix(&subfolder),
			})
			.flatten()
			.unwrap_or_else(|| blob.path().clone())
	}
}

/// The package an entity's references resolve against: the nearest
/// [`PackageFiles`] at or above it, else, for a tree no entry loaded, the
/// outermost [`BlobStore`], since one nearer is scoped within it (a
/// [`FolderPath`]).
#[derive(SystemParam)]
pub struct PackageFilesQuery<'w, 's> {
	packages: AncestorQuery<'w, 's, &'static PackageFiles>,
	stores: AncestorQuery<'w, 's, &'static BlobStore>,
}

impl PackageFilesQuery<'_, '_> {
	/// The file `document` names for `entity`.
	///
	/// ## Errors
	/// Errors when nothing above `entity` holds a store.
	pub fn resolve(&self, entity: Entity, document: &DocPath) -> Result<Blob> {
		self.get(entity)?.resolve(document)
	}

	/// The file `document` names for `entity` as its package runs on it, to
	/// read ([`PackageFiles::read_as_held`]).
	///
	/// ## Errors
	/// Errors when nothing above `entity` holds a store.
	pub fn read_as_held(
		&self,
		entity: Entity,
		document: &DocPath,
	) -> Result<Blob> {
		self.get(entity)?.read_as_held(document)
	}

	/// The package of `entity`.
	///
	/// ## Errors
	/// Errors when nothing above `entity` holds a store.
	pub fn get(&self, entity: Entity) -> Result<PackageFiles> {
		match self.packages.get(entity) {
			Ok(package) => package.clone().xok(),
			Err(_) => self
				.stores
				.get_all(entity)
				.last()
				.copied()
				.cloned()
				.map(PackageFiles::unrooted)
				.ok_or_else(|| {
					bevyhow!(
						"no store above {entity} to read its documents from: \
						an entry load composes one on its root"
					)
				}),
		}
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// A [`DocPath`] names a file of the package whatever store is nearer, and
	/// `path_of` answers the path it was named by.
	#[beet_core::test]
	fn resolves_in_the_package_not_the_nearest_store() {
		let mut world = CorePlugin::world();
		let store = BlobStore::temp();
		let entry = fwd_path!("app/main.bsx");
		let root = world
			.spawn((PackageFiles::of_entry(&store, &entry), store.clone()))
			.id();
		let scoped = world
			.spawn((
				ChildOf(root),
				store.with_subfolder(fwd_path!("elsewhere")),
			))
			.id();
		let document = DocPath::parse("widgets/Card.bsx").unwrap();
		world.with_state::<PackageFilesQuery, _>(|packages| {
			let blob = packages.resolve(scoped, &document).unwrap();
			blob.store().subfolder().xpect_eq(fwd_path!("app"));
			packages
				.get(scoped)
				.unwrap()
				.path_of(&store.blob(fwd_path!("app/widgets/Card.bsx")))
				.xpect_eq(document.fwd_path().unwrap());
		});
	}

	/// A fresh package roots where it lands, and a copy carried onto a tree
	/// built apart keeps that root.
	#[beet_core::test]
	fn copies_keep_their_root() {
		let mut world = World::new();
		let files = PackageFiles::new(BlobStore::temp());
		files.root().xpect_none();
		let root = world.spawn(files).id();
		let landed = world.entity(root).get::<PackageFiles>().unwrap().clone();
		landed.root().xpect_eq(Some(root));
		let apart = world.spawn(landed).id();
		world
			.entity(apart)
			.get::<PackageFiles>()
			.unwrap()
			.root()
			.xpect_eq(Some(root));
	}
}
