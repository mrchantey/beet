//! [`PtyReplicaPlugin`] and [`PtyHolderPlugin`].
use super::pty_attachment::*;
use super::*;
use crate::prelude::*;
use beet_core::prelude::*;

/// Lets a runtime show PTY sessions held elsewhere, each by a [`ReplicaFeed`],
/// and tell its own to others ([`PtySessionServer`]), on any target.
#[derive(Default)]
pub struct PtyReplicaPlugin;

impl Plugin for PtyReplicaPlugin {
	fn build(&self, app: &mut App) {
		app.install_types::<PtyViewPlugin>()
			.init_resource::<pty_attachment::PtyWatchers>()
			.init_resource::<session_link::FollowedSessions>()
			.add_observer(pty_replica::tell_rewrapped_rows)
			.add_observer(PtyReplica::type_by_lease)
			.add_observer(PtyReplica::type_by_none)
			.add_observer(PtyReplicaCut::tell_cut)
			.add_observer(PtyReplicaCut::tell_connected)
			.add_observer(PtyReplicaCut::tell_shown)
			.add_observer(PtyAttachment::tell_lease_lost)
			.add_observer(PtyAttachment::leave_with_session)
			.add_systems(
				Update,
				(
					pty_replica::tell_holder.after(FeedEmulatorsSet),
					PtyReplica::forget_lost,
					// taken in this same update, as what holds the session may
					// have no other until it is next told something
					(
						PtyAttachment::leave_with_connection,
						PtyAttachment::offer_rooms,
					)
						.chain()
						.before(TakeSizesSet),
					(
						PtyAttachment::tell_lease_elsewhere,
						PtyAttachment::give_terminals,
					)
						.chain()
						.after(FeedEmulatorsSet),
					PtyWatchers::tell,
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
			.add_systems(
				Update,
				PtyHolder::stop_unused
					.after(PtyWatchers::tell)
					.run_if(resource_exists::<pty_holder::HolderState>),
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
