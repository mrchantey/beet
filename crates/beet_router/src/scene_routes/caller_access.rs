//! [`CallerAccessResolver`]: what the caller of a package's records is in the
//! package's space.
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_scene::prelude::*;

/// Resolves what a caller of a package's records is in the package's space
/// ([`SpaceMembers`]), for the runtime writing its working tables.
///
/// The space is the package's under its account ([`PackageSpaceQuery`]). A group's is watched once first
/// read, where the server has a homepage and serves `<SpaceSyncRoutes/>`, so
/// a role given or taken holds at the next call; elsewhere, a Worker among
/// them, within [`SpaceMembers::BOUND`].
pub struct CallerAccessResolver;

impl CallerAccessResolver {
	/// What `caller` is in `space`, an anonymous one and the package's own
	/// process nothing.
	///
	/// ## Errors
	/// Errors where the package's tables fail; its space's host failing is
	/// [`CallerAccess::Unread`].
	pub async fn resolve(
		space: &SpaceMembers,
		caller: &Caller,
	) -> Result<CallerAccess> {
		match caller.did() {
			Some(did) => space.access(did).await,
			None => CallerAccess::None.xok(),
		}
	}

	/// The space of the package `route` serves, watched from here on.
	///
	/// ## Errors
	/// Errors where no package is linked above the route.
	pub async fn space(route: &AsyncEntity) -> Result<SpaceMembers> {
		let (space, tables, linked) = route
			.with_state::<(
				PackageSpaceQuery,
				PackageTableStoreQuery,
				LinkedPackageQuery,
			), _>(
				|entity,
				 (spaces, tables, linked)|
				 -> Result<(Pds, Option<TableStore>, LinkedPackage)> {
					(
						spaces.get(entity)?,
						tables.designated(entity).transpose()?,
						linked.get(entity)?,
					)
						.xok()
				},
			)
			.await??;
		let collections = linked
			.package()
			.body()
			.try_get::<Collections>()?
			.unwrap_or_default();
		let unread = route
			.world()
			.with(|world: &mut World| {
				world.get_resource_or_init::<UnreadSpaces>().clone()
			})
			.await;
		let members = SpaceMembers::new(space.clone(), tables)
			.with_unread(unread)
			.with_collections(&collections);
		if members.is_listed() {
			return members.xok();
		}
		cfg_if! {
			if #[cfg(all(feature = "atproto", not(target_arch = "wasm32")))] {
				let changed = GroupWatch::of(route, &space).await?;
			} else {
				let changed = None;
			}
		}
		members.with_changed(changed).xok()
	}
}

cfg_if! {
	if #[cfg(all(feature = "atproto", not(target_arch = "wasm32")))] {
		use crate::prelude::*;

		/// A runtime's watch of the group its package's space takes its
		/// members from, a [`SpaceWatch`] of each space beneath the route
		/// first asked of it.
		struct GroupWatch;

		impl GroupWatch {
			/// When the group's members or `space`'s policy were last told
			/// changed, watching both from now where nothing does yet and
			/// this server can be told.
			async fn of(
				route: &AsyncEntity,
				space: &Pds,
			) -> Result<Option<Timestamp>> {
				let Some(package) = space.scope().space_ref().cloned() else {
					return Ok(None);
				};
				let members = SpaceRef::members(package.authority.clone());
				let (watched, changed) = route
					.with_state::<Query<&SpaceWatch>, _>({
						let package = package.clone();
						move |_, watches| {
							let of_group = watches.iter().filter(|watch| {
								[&package, &members].contains(&watch.space())
							});
							(
								of_group.clone().count() > 0,
								of_group.filter_map(SpaceWatch::changed).max(),
							)
						}
					})
					.await?;
				if !watched && let Some(endpoint) = Self::endpoint(route).await? {
					let watches = [
						SpaceWatch::new(package.clone(), space.clone()),
						SpaceWatch::new(
							SpaceRef::members(package.authority.clone()),
							space.clone(),
						),
					];
					Self::start(route, space.clone(), watches, endpoint).await?;
				}
				Ok(changed)
			}

			/// Where the space's host reaches this server, `None` where it
			/// declares no homepage or serves no `<SpaceSyncRoutes/>`.
			async fn endpoint(route: &AsyncEntity) -> Result<Option<String>> {
				let Some(host) = ServeRecords::host(route).await? else {
					return Ok(None);
				};
				route
					.with(|route| {
						let entity = route.id();
						let world = route.into_world_mut();
						let root = world
							.with_state::<Query<&ChildOf>, _>(|parents| {
								parents.root_ancestor(entity)
							});
						RouteTree::of(world, root).is_ok_and(|tree| {
							tree.find(&Url::split_path(&Nsid::xrpc_path(
								SpaceSyncer::NOTIFY_SPACE_UPDATE,
							)))
							.is_some()
						})
					})
					.await?
					.then(|| format!("https://{host}"))
					.xok()
			}

			/// Watch beside the request, which never waits on it: where the
			/// host refuses, a reading is confirmed by its age alone, and the
			/// next to ask tries again.
			async fn start(
				route: &AsyncEntity,
				space: Pds,
				watches: [SpaceWatch; 2],
				endpoint: String,
			) -> Result {
				let held = route
					.with({
						let watches = watches.clone();
						move |route| {
							let entity = route.id();
							let world = route.into_world_mut();
							watches.map(|watch| {
								world.spawn((ChildOf(entity), watch)).id()
							})
						}
					})
					.await?;
				let secrets = route
					.with_state::<AncestorQuery<&SecretStore>, _>(
						|entity, stores| stores.get(entity).ok().cloned(),
					)
					.await?
					.unwrap_or_else(|| {
						SecretStore::new(MemorySecretStore::default())
					});
				route
					.run_async(async move |route: AsyncEntity| -> Result {
						let registered = async {
							// a list a person keeps is asked at every call
							let is_group = match space.space_policy().await? {
								Some(policy) => policy.group()?.is_some(),
								None => false,
							};
							if is_group {
								for watch in &watches {
									watch.register(&endpoint, &secrets).await?;
								}
							}
							OK
						};
						if let Err(err) = registered.await {
							warn!(
								"nothing tells this server of its group's \
								 changes, so a role is held up to {} minutes \
								 after it is taken: {err}",
								SpaceMembers::BOUND.as_secs() / 60
							);
							route
								.world()
								.with(move |world: &mut World| {
									for watch in held {
										world.despawn(watch);
									}
								})
								.await;
						}
						OK
					})
					.await
			}
		}
	}
}
