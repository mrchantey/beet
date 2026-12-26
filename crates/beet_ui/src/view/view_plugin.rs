//! [`ViewPlugin`], views and their subjects.
use super::*;
use crate::prelude::*;
use beet_core::prelude::*;

/// Shows subjects in views: finds each view its subject, keeps the lease its
/// owner's and offers the subject the size of the view holding it.
///
/// Every surface has it, by [`SurfaceLayoutPlugin`](crate::prelude::SurfaceLayoutPlugin).
#[derive(Default)]
pub struct ViewPlugin;

impl Plugin for ViewPlugin {
	fn build(&self, app: &mut App) {
		app.register_type::<Subject>()
			.register_type::<PrivateSubject>()
			.register_type::<OfferedSize>()
			.register_type::<OfferedScale>()
			.register_type::<View>()
			.register_type::<SubjectRef>()
			.register_type::<SubjectRefs>()
			.register_type::<ViewScrollRoom>()
			.register_type::<ViewDrag>()
			.add_observer(view_subject::find_subject)
			.add_observer(view_subject::find_views)
			.add_observer(view_subject::lose_subject)
			.add_observer(lease::show_lease)
			.add_observer(lease::show_no_lease)
			.add_observer(lease::drop_lease_with_subject)
			.add_observer(lease::take_on_activate)
			.add_systems(
				PreUpdate,
				(
					lease::free_fallen_leases,
					view_subject::show_private_subjects,
				)
					.chain()
					.in_set(FreeLeasesSet),
			)
			.add_systems(
				PostParseTree,
				(
					view_subject::show_private_subjects
						.in_set(ShowSubjectsSet)
						.before(crate::style::ResolveStylesSet),
					(lease::free_fallen_leases, view_subject::offer_sizes)
						.chain()
						.after(SurfaceLayoutSet),
				),
			);
		#[cfg(feature = "action")]
		app.register_type::<TakeLease>()
			.register_type::<GiveUpLease>()
			.register_type::<EndShownSubject>();
	}
}

/// [`PreUpdate`] set freeing each lease whose owner has left its surface, and
/// hiding each subject only they may watch.
#[derive(Debug, Clone, PartialEq, Eq, Hash, SystemSet)]
pub(super) struct FreeLeasesSet;

/// [`PostParseTree`] set showing each private subject in the views of a page
/// opened this frame, before they are styled.
#[derive(Debug, Clone, PartialEq, Eq, Hash, SystemSet)]
pub(crate) struct ShowSubjectsSet;

/// Hands each subject the input of the focused view holding its lease, ahead
/// of everything else reading it, in [`ViewInputSet`].
///
/// Wherever there is focus there is this, by [`FocusPlugin`].
#[cfg(feature = "keyboard")]
#[derive(Default)]
pub struct ViewInputPlugin;

/// [`PreUpdate`] set taking a view's input out of its surface's streams,
/// after each [driver](DriverInputSet) wrote it.
#[cfg(feature = "keyboard")]
#[derive(Debug, Clone, PartialEq, Eq, Hash, SystemSet)]
pub struct ViewInputSet;

#[cfg(feature = "keyboard")]
impl Plugin for ViewInputPlugin {
	fn build(&self, app: &mut App) {
		app.install_types::<LeaveView>()
			.add_message::<RequestFrame>()
			.add_observer(view_input::leave_view)
			.add_observer(view_input::release_held::<LeaseHolderOf>)
			.add_observer(view_input::release_held::<Focus>)
			.configure_sets(
				PreUpdate,
				ViewInputSet
					.after(DriverInputSet)
					.after(ResolveClaimsSet)
					.after(FreeLeasesSet)
					.before(bevy::input::InputSystems),
			)
			.add_systems(
				PreUpdate,
				view_input::take_view_keys.in_set(ViewInputSet),
			);
		view_input::install_view_bindings(app);
		#[cfg(feature = "surface_input")]
		app.add_message::<bevy_window::WindowEvent>()
			.add_message::<bevy::input::mouse::MouseButtonInput>()
			.add_message::<bevy::input::mouse::MouseWheel>()
			.add_systems(
				PreUpdate,
				view_input::take_subject_pointer
					.in_set(ViewInputSet)
					.after(view_input::take_view_keys),
			);
	}
}
