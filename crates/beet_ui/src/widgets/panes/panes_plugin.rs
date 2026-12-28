//! [`PanesPlugin`], the widgets and what arranges them.
use super::style::pane_rules;
use super::*;
use crate::prelude::*;
use beet_core::prelude::*;

/// Registers [`Panes`], [`Pane`] and what each holds, [`PaneOp`], the intents
/// asking for each and what answers them, on every target.
#[derive(Default)]
pub struct PanesPlugin;

impl Plugin for PanesPlugin {
	fn build(&self, app: &mut App) {
		app.install_types::<(PaneIntentPlugin, PaneKeys, ViewPlugin)>()
			.register_type::<Panes>()
			.register_type::<Pane>()
			.register_type::<PaneTabs>()
			.register_type::<PaneBody>()
			.register_type::<PaneHeading>()
			.register_type::<PaneEntry>()
			.register_type::<WithBack>()
			.register_type::<WithForward>()
			.register_type::<WithSubject>()
			.register_type::<WithoutSubject>()
			.register_type::<PaneMenu>()
			.register_type::<ClosedPanes>()
			.register_type::<PaneOp>()
			.add_observer(pane_op::arrange_pane)
			.add_observer(pane::ask_once)
			.add_observer(pane::follow_focus)
			.add_systems(
				PostParseTree,
				// in the frame that opened it, since a runtime at rest has no
				// next one until its user types, and once a private subject is
				// shown, else its view is focused without its lease
				pane::focus_panes
					.after(ShowSubjectsSet)
					.before(crate::style::ResolveStylesSet)
					.run_if(any_with_component::<FocusPane>),
			)
			.add_systems(
				RecordSync,
				(
					arrange::place_panes,
					pane_tabs::draw_pane_tabs,
					pane_entry::mark_pane_steps,
					pane_subject::mark_pane_subjects,
				)
					.run_if(any_with_component::<Pane>)
					.after(RecordSyncSet::Seed),
			)
			.add_systems(
				RecordSync,
				pane_tabs::draw_closed_panes
					.run_if(any_with_component::<ClosedPanes>)
					.after(RecordSyncSet::Seed),
			);
		// a browser lays out its own page, so parses no tree each frame
		#[cfg(target_arch = "wasm32")]
		app.add_systems(
			PostUpdate,
			pane::focus_panes
				.after(ShowSubjectsSet)
				.before(DomRenderSet)
				.run_if(any_with_component::<FocusPane>),
		);
		app.world_mut()
			.global_mut()
			.get_or_init::<RuleSet>()
			.extend_rules(pane_rules());
	}
}
