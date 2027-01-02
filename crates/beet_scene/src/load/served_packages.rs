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
/// showing what it saves and taking no edit, and claims it once the first ends.
/// Where its sources had changed it compiled them for itself instead
/// ([`SourceCompile::is_apart`]), and takes no edit until it has both claimed
/// the package and compiled into it. A process that serves nothing, ie a verb,
/// holds a package for each write alone ([`SourceCompile::compile`]).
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
		compiles: Query<&SourceCompile>,
		mut served: ResMut<Self>,
		mut commands: Commands,
	) {
		let is_serving = serves.is_serving();
		if is_serving == served.claiming {
			return;
		}
		// a package is claimed once it is there to claim
		let shared = compiles
			.iter()
			.filter_map(|compile| {
				(compile.lock.clone()?, compile.clone()).xsome()
			})
			.collect::<Vec<_>>();
		if is_serving && shared.is_empty() {
			return;
		}
		served.claiming = is_serving;
		served.claims.clear();
		for (lock, compile) in shared.into_iter().filter(|_| is_serving) {
			commands.queue(move |world: &mut World| {
				world.run_async_local(async move |world: AsyncWorld| {
					Self::claim(&world, lock, &compile).await?;
					Self::take_over(&world, &compile).await;
					OK
				});
			});
		}
	}

	/// Claim the package of `compile`, whose place is `lock`, waiting for
	/// another process serving it to end for as long as this one serves.
	async fn claim(
		world: &AsyncWorld,
		lock: PdsLock,
		compile: &SourceCompile,
	) -> Result {
		let mut follows = false;
		loop {
			let claim = lock.serve().await?;
			let claimed = claim.is_some();
			let is_apart = compile.is_apart();
			let done = world
				.with(move |world: &mut World| {
					let mut served = world.resource_mut::<Self>();
					if !served.claiming {
						return true;
					}
					served.claims.extend(claim);
					if claimed && follows && !is_apart {
						SceneDocument::release_refusals(world);
					}
					if claimed && (follows || is_apart) {
						// what changed as nobody served it, which one apart
						// compiles into the package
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

	/// See that the package of `compile`, claimed, is taken over where this
	/// process ran on a form of its own: tried again once its sources compile,
	/// for as long as it serves, since nothing else may watch them.
	async fn take_over(world: &AsyncWorld, compile: &SourceCompile) {
		while compile.is_apart() {
			AsyncSpawner::idle(time_ext::sleep(Self::FOLLOW)).await;
			let is_due = world
				.with(|world: &mut World| {
					world
						.resource::<Self>()
						.claiming
						.then(|| PackageWatchPlugin::is_settled(world))
				})
				.await;
			match is_due {
				None => return,
				Some(true)
					if compile.is_apart() && compile.compiles().await =>
				{
					world.with(PackageWatchPlugin::sources_changed).await;
				}
				Some(_) => {}
			}
		}
	}

	/// This process took a package over from its own form: what was refused
	/// until then says so, and each record shown is read from what the package
	/// keeps.
	pub(super) fn taken_over(world: &mut World) {
		info!("this process has taken its package over, and keeps its edits");
		SceneDocument::release_refusals(world);
		#[cfg(feature = "records")]
		SpaceVerbs::read_again(world);
	}
}
