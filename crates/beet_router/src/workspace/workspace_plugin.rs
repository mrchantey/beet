//! [`WorkspacePlugin`], what a workspace opens and shows.
use super::*;
#[cfg(feature = "testing")]
use crate::prelude::*;
use beet_core::prelude::*;
use beet_ui::prelude::*;

/// Registers [`PageInstance`], [`PanePage`], [`OpenPaneMenu`], the controls opening a pane and
/// what answers them, see the [module docs](super).
#[derive(Default)]
pub struct WorkspacePlugin;

impl Plugin for WorkspacePlugin {
	fn build(&self, app: &mut App) {
		app.install_types::<(PanesPlugin, OpenPaneMenu)>()
			.register_type::<PageInstance>()
			.register_type::<PanePage>()
			.register_type::<PaneOpener>()
			.register_type::<OpenPaneControl>()
			.register_type::<OpenAnother>()
			.add_observer(open_pane::open_pane)
			.add_observer(PanePage::arrive)
			.add_observer(PanePage::follow)
			.add_observer(PanePage::replace_url)
			.add_systems(
				RecordSync,
				(
					(
						PanePage::show.run_if(any_with_component::<PanePage>),
						PageInstance::show,
					)
						.chain()
						.run_if(any_with_component::<PageInstance>),
					open_pane::show_opened_panes
						.run_if(any_with_component::<open_pane::OpeningPanes>),
				)
					.after(RecordSyncSet::Seed),
			)
			// what it scrolls is laid out after, and painted
			.add_systems(
				PostParseTree,
				PanePage::settle
					.before(ResolveStylesSet)
					.run_if(any_with_component::<PanePage>),
			);
		// a browser lays out its own page, so parses no tree each frame
		#[cfg(target_arch = "wasm32")]
		app.add_systems(
			PostUpdate,
			PanePage::settle
				.before(DomRenderSet)
				.run_if(any_with_component::<PanePage>),
		);
		// a kind of subject for a suite to open
		#[cfg(feature = "testing")]
		app.install_types::<TestSubjectPlugin>()
			.register_type::<EchoOpen>()
			.register_type::<PatternOpen>();
	}
}
