//! [`PtyReplicaPlugin`] and [`PtyHolderPlugin`].
use super::*;
use crate::prelude::*;
use beet_core::prelude::*;

/// Lets a runtime show PTY sessions held elsewhere, each by a [`ReplicaFeed`],
/// on any target.
#[derive(Default)]
pub struct PtyReplicaPlugin;

impl Plugin for PtyReplicaPlugin {
	fn build(&self, app: &mut App) {
		app.install_types::<PtyViewPlugin>().add_systems(
			Update,
			(
				pty_replica::tell_holder.after(FeedEmulatorsSet),
				PtyReplica::forget_lost,
			),
		);
	}
}

/// Lets a runtime be a person's [`PtyHolder`], and show the sessions of one
/// ([`PtyHolderLink`]). It does neither until asked to.
#[cfg(all(feature = "pty_holder", unix))]
#[derive(Default)]
pub struct PtyHolderPlugin;

#[cfg(all(feature = "pty_holder", unix))]
impl Plugin for PtyHolderPlugin {
	fn build(&self, app: &mut App) {
		app.install_types::<PtyReplicaPlugin>()
			.add_observer(PtyHolder::listen)
			.add_observer(PtyHolder::tell_lease_lost)
			.add_observer(PtyHolder::leave_with_session)
			.add_systems(
				Update,
				(
					(
						PtyHolder::tell_lease_elsewhere,
						PtyHolder::give_terminals,
					)
						.chain()
						.after(FeedEmulatorsSet),
					PtyHolder::keep_watch
						.run_if(resource_exists::<pty_holder::HolderState>),
				),
			)
			.add_systems(
				Last,
				PtyHolder::remove_socket
					.before(AppExitSet)
					.run_if(resource_exists::<pty_holder::HolderState>)
					.run_if(
						bevy::ecs::schedule::common_conditions::on_message::<
							AppExit,
						>,
					),
			);
	}
}
