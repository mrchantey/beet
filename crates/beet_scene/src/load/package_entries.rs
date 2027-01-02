//! [`PackageEntries`]: the saved entries of a package's lists, read against
//! the fields its entry declares.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// The lists a package keeps for everybody, read for what a change of their
/// fields left behind ([`EntriesLeft`]).
///
/// Only a package running from its source files is read: a release refuses a
/// change leaving an entry behind, so one running from its release has none.
/// A list each user keeps of their own is read by none but them.
pub struct PackageEntries {
	/// The lists.
	lists: Vec<CollectionDecl>,
	/// Where their entries are kept.
	tables: TableStore,
}

impl PackageEntries {
	/// The lists of the package linked at `root`, `None` where it runs from no
	/// source, keeps none, or its tables cannot be had.
	///
	/// ## Errors
	/// Errors where the package's declarations do not read.
	fn of(world: &mut World, root: Entity) -> Result<Option<Self>> {
		let Some(linked) = world
			.get::<LinkedPackage>(root)
			.filter(|linked| linked.is_source_launch())
		else {
			return Ok(None);
		};
		let lists = linked
			.package()
			.body()
			.try_get::<Collections>()?
			.unwrap_or_default()
			.0
			.into_iter()
			.filter(|decl| decl.is_package_kept() && !decl.typed)
			.collect::<Vec<_>>();
		if lists.is_empty() {
			return Ok(None);
		}
		world
			.with_state::<PackageTableStoreQuery, _>(|tables| {
				tables.designated(root)
			})
			.and_then(Result::ok)
			.map(|tables| Self { lists, tables })
			.xok()
	}

	/// Warn of what the lists of the package at `root` leave behind, all of it
	/// as a server `starts` and then what each change of their fields leaves
	/// ([`EntriesLeft::follow`]), running after the pages already asked for.
	pub(super) async fn follow(
		world: &AsyncWorld,
		root: Entity,
		starts: bool,
	) -> Result {
		let Some(Self { lists, tables }) = world
			.with(move |world: &mut World| Self::of(world, root))
			.await?
		else {
			return OK;
		};
		for decl in &lists {
			match EntriesLeft::follow(&tables, decl, starts).await {
				Ok(left) => {
					for left in left {
						warn!("{left}");
					}
				}
				// the list says so itself as a page asks for it
				Err(err) => {
					debug!("the entries of `{}` were not read: {err}", decl.name)
				}
			}
		}
		OK
	}

	/// [`follow`](Self::follow) a package this process serves as it reloads.
	pub(super) fn follow_reload(
		ev: On<PackageReloaded>,
		served: Res<ServedPackages>,
		mut commands: Commands,
	) {
		if served.is_empty() {
			return;
		}
		let root = ev.event_target();
		commands.queue(move |world: &mut World| {
			world.run_async_local(async move |world: AsyncWorld| {
				Self::follow(&world, root, false).await
			});
		});
	}

	/// What the lists of the package at `root` leave behind, read and written
	/// nowhere, none where their entries are not on this machine.
	///
	/// ## Errors
	/// Errors where the package's declarations do not read.
	pub async fn check(
		world: &AsyncWorld,
		root: Entity,
	) -> Result<Vec<EntriesLeft>> {
		let Some(Self { lists, tables }) = world
			.with(move |world: &mut World| Self::of(world, root))
			.await?
			.filter(|entries| entries.tables.is_local())
		else {
			return Ok(Vec::new());
		};
		let mut found = Vec::new();
		for decl in &lists {
			match EntriesLeft::read(&tables, decl).await {
				Ok(left) => found.extend(left),
				Err(err) => {
					debug!("the entries of `{}` were not read: {err}", decl.name)
				}
			}
		}
		found.xok()
	}
}
