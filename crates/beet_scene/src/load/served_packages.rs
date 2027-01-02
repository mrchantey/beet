//! [`ServedPackages`]: a process that serves a package claims it.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// This process's claim on each package it compiles, from when a server of it
/// shows pages until none does ([`PdsLock::serve`]).
///
/// A page it serves is edited and its sources followed for as long as it
/// runs, so another process is refused as a second writer rather than taking
/// turns with it. One starting to serve a package already served follows it,
/// showing what it saves and taking no edit, and claims it once the first ends. A process that serves
/// nothing, ie a verb, holds a package for each write alone
/// ([`SourceCompile::compile`]).
#[derive(Debug, Default, Resource)]
pub struct ServedPackages {
	claims: Vec<PdsServing>,
	/// Whether the packages are being claimed, or are.
	claiming: bool,
}

impl ServedPackages {
	/// How often a package another process serves is asked for again, and read
	/// for what that one saved.
	const FOLLOW: Duration = Duration::from_secs(1);

	/// Whether this process claims no package.
	pub fn is_empty(&self) -> bool { self.claims.is_empty() }

	/// Claim every package compiled here as a server showing pages starts, and
	/// let them go once none does.
	pub(super) fn follow_servers(
		serves: ServesPages,
		compiles: Query<(Entity, &SourceCompile)>,
		held: Query<
			(Entity, &SourceCompile),
			(With<HeldFiles>, Without<WatchDir>),
		>,
		mut served: ResMut<Self>,
		mut commands: Commands,
	) {
		let is_serving = serves.is_serving();
		if is_serving == served.claiming {
			return;
		}
		// a package is claimed once it is there to claim
		let locks = compiles
			.iter()
			.filter_map(|(root, compile)| compile.lock.clone().map(|lock| (root, lock)))
			.collect::<Vec<_>>();
		if is_serving && locks.is_empty() {
			return;
		}
		served.claiming = is_serving;
		served.claims.clear();
		// one going on with the files it started with hears of every change to
		// them, its folders alone being watched otherwise
		for (root, compile) in held.iter().filter(|_| is_serving) {
			if let Some(watch) =
				WatchDir::for_entry(&compile.source, compile.entry.as_str())
			{
				commands.entity(root).insert(watch);
			}
		}
		for (root, lock) in locks.into_iter().filter(|_| is_serving) {
			commands.queue(move |world: &mut World| {
				world.run_async_local(async move |world: AsyncWorld| {
					Self::claim(&world, lock).await?;
					#[cfg(feature = "json")]
					PackageEntries::follow(&world, root, true).await?;
					OK
				});
			});
		}
	}

	/// Claim the package of `lock`, waiting for another process serving it to
	/// end for as long as this one serves.
	async fn claim(world: &AsyncWorld, lock: PdsLock) -> Result {
		let mut follows = false;
		loop {
			let claim = lock.serve().await?;
			let claimed = claim.is_some();
			let done = world
				.with(move |world: &mut World| {
					let mut served = world.resource_mut::<Self>();
					if !served.claiming {
						return true;
					}
					served.claims.extend(claim);
					if claimed && follows {
						SceneDocument::release_refusals(world);
						// what changed as nobody served it
						PackageWatchPlugin::sources_changed(world);
					}
					claimed
				})
				.await;
			// what another saved since this one linked it: no watch hears a
			// write to a compiled form
			if !(claimed && follows) {
				PackageWatchPlugin::follow_records(world).await;
			}
			if done {
				return OK;
			}
			if !follows {
				warn!(
					"another process serves this package, so no edit made in \
					 this one's pages is taken until it ends"
				);
				follows = true;
			}
			// nothing to settle: the other process ends when it ends
			AsyncSpawner::idle(time_ext::sleep(Self::FOLLOW)).await;
		}
	}
}
