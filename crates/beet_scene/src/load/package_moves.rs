//! [`PackageMoves`]: a package a launch followed to another account, and
//! [`MoveRequest`], what its user is asked before what they keep for it goes
//! too.
#[cfg(feature = "records")]
use crate::instance::SpaceVerbs;
#[cfg(feature = "records")]
use crate::prelude::*;
use beet_core::prelude::*;
#[cfg(feature = "records")]
use beet_net::prelude::*;
#[cfg(feature = "records")]
use bevy::ecs::system::SystemParam;

/// Each address a launch's package was at before the one it runs from, by
/// account and name, the first the one asked for ([`PdsDirectory::follow`]).
/// Landed on the launch's root, empty where the package never moved, and
/// offering to carry what its user keeps for it at each
/// ([`offer`](Self::offer)).
#[derive(Debug, Default, Clone, PartialEq, Eq, Component)]
pub struct PackageMoves(pub Vec<PackageAddress>);

#[cfg(feature = "records")]
/// A package that moved asks its user whether what they keep for it goes with
/// it ([`SpaceMove`]), on the root of its launch: shown by a prompt the
/// runtime draws, its Allow a [`CarrySpace`], and Not now this removed,
/// writing nothing, so the next visit asks again. Asked, never assumed, since
/// the account a package went to is another party.
///
/// Never authored and never reflected, as a
/// [`PermissionRequest`](crate::prelude::PermissionRequest) is.
#[derive(Debug, Clone, Component)]
pub struct MoveRequest {
	/// Where the package was, by account and name.
	pub from: PackageAddress,
	/// Where it is now.
	pub to: PackageAddress,
	/// What goes with it.
	space_move: SpaceMove,
}

#[cfg(feature = "records")]
/// Carry what the [`MoveRequest`] on `entity` asks for to the package's new
/// address: the user's Allow. Triggered by the prompt the runtime draws,
/// never by a package.
#[derive(Debug, Clone, EntityEvent)]
pub struct CarrySpace {
	/// The entity carrying the request.
	pub entity: Entity,
}

#[cfg(feature = "records")]
impl MoveRequest {
	/// The package at `from` is now at `to`, `space_move` what goes with it.
	pub fn new(
		from: PackageAddress,
		to: PackageAddress,
		space_move: SpaceMove,
	) -> Self {
		Self {
			from,
			to,
			space_move,
		}
	}

	/// Observer: carry what the request on the entity a [`CarrySpace`] names
	/// asks for, then read everything shown again from where it is now.
	pub(crate) fn carry(
		ev: On<CarrySpace>,
		requests: Query<&MoveRequest>,
		mut commands: Commands,
	) -> Result {
		let space_move = requests.get(ev.entity)?.space_move.clone();
		commands.entity(ev.entity).queue_async(
			async move |entity: AsyncEntity| -> Result {
				space_move.carry().await?;
				entity
					.with(|mut entity: EntityWorldMut| {
						entity.remove::<MoveRequest>();
					})
					.await?;
				entity.world().with(SpaceVerbs::read_again).await;
				OK
			},
		);
		OK
	}
}

#[cfg(feature = "records")]
impl UserRequest for MoveRequest {
	const CLASS: &'static str = "move-prompt";
	const AGREE: &'static str = "Take it along";
	const DECLINE: &'static str = "Not now";
	fn summary(&self) -> String {
		format!(
			"{} moved to {}. Take what you saved for it, and what you \
			 allowed it, along?",
			self.from, self.to
		)
	}
	fn agree(entity: &mut EntityCommands) {
		entity.trigger(|entity| CarrySpace { entity });
	}
	/// Writes nothing, so the next visit asks again.
	fn decline(entity: &mut EntityCommands) { entity.try_remove::<Self>(); }
}

#[cfg(feature = "records")]
/// What the user of a runtime keeps for the package an entity is under.
#[derive(SystemParam)]
struct KeptQuery<'w, 's> {
	linked: Query<'w, 's, (&'static LinkedPackage, &'static PackageMoves)>,
	homes: NearestTablesQuery<'w, 's, HomeTableStore>,
	device: UserTableStoreQuery<'w, 's>,
	accounts: PdsQuery<'w, 's>,
	spaces: Query<'w, 's, (Entity, Has<TableStore>), With<PackageSpaceStore>>,
}

#[cfg(feature = "records")]
/// What a [`KeptQuery`] finds.
struct Kept {
	linked: LinkedPackage,
	moves: PackageMoves,
	home: TableStore,
	device: Option<TableStore>,
	account: Option<Pds>,
}

#[cfg(feature = "records")]
impl KeptQuery<'_, '_> {
	/// What `root`'s user keeps, `None` where the runtime is no one user's
	/// own, which designates no home, until the launch has linked its
	/// package, which asks as it does, and until every space the package
	/// keeps has its tables, whose landing asks again
	/// ([`PackageMoves::space_landed`]).
	fn get(&self, root: Entity) -> Result<Option<Kept>> {
		let Some(home) = self.homes.designated(root).transpose()? else {
			return Ok(None);
		};
		if self.spaces.iter().any(|(_, has_landed)| !has_landed) {
			return Ok(None);
		}
		let Ok((linked, moves)) = self.linked.get(root) else {
			return Ok(None);
		};
		// a space of theirs is kept only where the package keeps one, a
		// session holding no permission for it otherwise
		let account = self
			.spaces
			.iter()
			.map(|(space, _)| space)
			.find(|space| self.accounts.is_user(*space))
			.and_then(|space| self.accounts.get(space).ok());
		Kept {
			linked: linked.clone(),
			moves: moves.clone(),
			home,
			device: self.device.designated(root).transpose()?,
			account,
		}
		.xsome()
		.xok()
	}
}

#[cfg(feature = "records")]
impl PackageMoves {
	/// Ask the user of the launch at `root` whether what they keep for its
	/// package where it was goes with it, where they keep anything: at each
	/// address the launch followed, and at the one their space on this device
	/// follows, ie a site's, served from its new account to a visitor who
	/// knew the old, once the old account is read to say it went here.
	///
	/// ## Errors
	/// Errors when what they keep does not read.
	pub async fn offer(root: &AsyncEntity) -> Result {
		let kept = root
			.with_state::<KeptQuery, _>(|root, query| query.get(root))
			.await??;
		let Some(kept) = kept else {
			return OK;
		};
		let upstream = kept.linked.upstream()?;
		let mut from = kept.moves.0.clone();
		if let Some(device) = &kept.device {
			let followed = device
				.table::<Rkeyed<UpstreamRecord>>()
				.get(UpstreamRecord::rkey())
				.await?
				.map(|upstream| upstream.package.unpinned());
			if let Some(followed) = followed
				&& followed != upstream.package.unpinned()
				&& !from.contains(&followed)
			{
				from.extend(
					Self::before(&kept.linked, &followed).await.unwrap_or_else(
						|err| {
							debug!("`{followed}` is not followed: {err}");
							Vec::new()
						},
					),
				);
			}
		}
		let Some(first) = from.first().cloned() else {
			return OK;
		};
		let space_move = SpaceMove::new(from, upstream.clone())
			.with_home(kept.home)
			.with_device(kept.device)
			.with_account(kept.account);
		if space_move.is_empty().await? {
			return OK;
		}
		root.insert(MoveRequest::new(
			first,
			upstream.package.unpinned(),
			space_move,
		))
		.await
	}

	/// Each address the package at `followed` was at before it was `linked`,
	/// as its own accounts say, none where they do not lead here.
	async fn before(
		linked: &LinkedPackage,
		followed: &PackageAddress,
	) -> Result<Vec<PackageAddress>> {
		let parts = followed.parts();
		let (Some(account), Some(name)) = (parts.account, parts.name) else {
			return Ok(Vec::new());
		};
		let loader = linked.loader();
		let public = loader
			.directory()
			.public_of(loader.pds(), &Did::parse(&account)?)?;
		let found = loader.directory().follow(public, name).await?;
		match found.address()? == linked.address()? {
			true => found.moved_from,
			false => Vec::new(),
		}
		.xok()
	}

	/// Observer: a space the package keeps has its tables, at launch or as
	/// the user signs in or out, so each launch asks what is kept there.
	pub(crate) fn space_landed(
		ev: On<Insert<TableStore>>,
		spaces: Query<(), With<PackageSpaceStore>>,
		launches: Query<Entity, With<PackageMoves>>,
		mut commands: Commands,
	) {
		if !spaces.contains(ev.event_target()) {
			return;
		}
		for root in launches.iter() {
			commands
				.entity(root)
				.queue_async(async |root: AsyncEntity| {
					Self::offer(&root).await
				});
		}
	}

	/// Observer: the runtime's user is another account or none, so what they
	/// keep is asked about again.
	pub(crate) fn user_account_changed(
		ev: On<UserAccountChanged>,
		launches: Query<Entity, With<PackageMoves>>,
		global: GlobalEntity,
		mut commands: Commands,
	) {
		// a connected person is no one the package's operator answers for
		if ev.entity != global.entity() {
			return;
		}
		for root in launches.iter() {
			commands.entity(root).remove::<MoveRequest>().queue_async(
				async |root: AsyncEntity| Self::offer(&root).await,
			);
		}
	}
}

#[cfg(all(test, feature = "records"))]
mod test {
	use super::*;

	/// A user who signs in or out while the launch is still linking its
	/// package is asked nothing yet, and it is no error.
	#[beet_core::test]
	async fn asks_nothing_before_it_is_linked() {
		let mut world = (
			AsyncPlugin,
			TemplatePlugin,
			ScenePlugin,
			RecordPlugin,
			SceneStorePlugin,
		)
			.into_world();
		world.global_mut().insert((
			TableStore::new(InMemoryTableStore::new()),
			HomeTableStore,
		));
		let moved = PackageAddress::parse("@did:plc:beet/shop").unwrap();
		let root = world.spawn(PackageMoves(vec![moved])).id();
		world
			.run_async_then(async move |world| {
				PackageMoves::offer(&world.entity(root)).await
			})
			.await
			.unwrap();
		world.entity(root).contains::<MoveRequest>().xpect_false();
	}
}
