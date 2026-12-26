//! [`WorkspacePlugin`], what a workspace opens and shows.
use super::*;
#[cfg(feature = "testing")]
use crate::prelude::*;
use beet_core::prelude::*;
use beet_ui::prelude::*;

/// Registers [`PageInstance`], [`OpenPaneMenu`], the controls opening a pane and
/// what answers them, see the [module docs](super).
#[derive(Default)]
pub struct WorkspacePlugin;

impl Plugin for WorkspacePlugin {
	fn build(&self, app: &mut App) {
		app.install_types::<(PanesPlugin, OpenPaneMenu)>()
			.register_type::<PageInstance>()
			.register_type::<PaneOpener>()
			.register_type::<OpenPaneControl>()
			.register_type::<OpenAnother>()
			.add_observer(open_pane::open_pane)
			.add_systems(
				RecordSync,
				(
					PageInstance::show
						.run_if(any_with_component::<PageInstance>),
					open_pane::show_opened_panes
						.run_if(any_with_component::<open_pane::OpeningPanes>),
				)
					.after(RecordSyncSet::Seed),
			);
		// a kind of subject for a suite to open
		#[cfg(feature = "testing")]
		app.install_types::<TestSubjectPlugin>()
			.register_type::<EchoOpen>()
			.register_type::<PatternOpen>();
	}
}
