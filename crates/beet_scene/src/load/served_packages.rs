//! [`ServedPackages`]: a process that serves a package keeps it.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// This process's hold on the directory of each package it compiles, kept for
/// as long as it runs once a server of it listens ([`PdsLock::serve`]).
///
/// A page it serves is edited and its sources followed for as long as it
/// runs, so another process is refused as a second writer rather than taking
/// turns with it. A process that serves nothing, ie a verb, holds a package
/// for each write alone ([`SourceCompile::compile`]).
#[derive(Debug, Default, Resource)]
pub struct ServedPackages(Vec<PdsWriter>);

impl ServedPackages {
	/// Whether this process holds a package it serves.
	pub fn is_empty(&self) -> bool { self.0.is_empty() }

	/// Observer: a server listens, so hold every package compiled here. One
	/// another process already serves is followed, its edits that process's.
	pub(super) fn hold_as_served(
		_ev: On<Insert<Listening>>,
		compiles: Query<&SourceCompile>,
		mut commands: Commands,
	) {
		for lock in compiles.iter().filter_map(|compile| compile.lock.clone()) {
			commands.queue(move |world: &mut World| {
				world.run_async_local(
					async move |world: AsyncWorld| -> Result {
						match lock.serve().await {
							Ok(writer) => {
								world
									.with(move |world: &mut World| {
										world
											.get_resource_or_init::<Self>()
											.0
											.push(writer);
									})
									.await;
								OK
							}
							Err(err) if PdsHeld::of(&err).is_some() => {
								warn!(
									"serving a package another process serves, so \
								 no edit made in this one's pages is taken: \
								 {err}"
								);
								OK
							}
							Err(err) => Err(err),
						}
					},
				);
			});
		}
	}
}
