//! [`PtyViewPlugin`], PTY sessions and their views.
use super::*;
use crate::prelude::*;
use beet_core::prelude::*;

/// Gives every [`PtySession`](beet_net::prelude::PtySession) of its runtime
/// the terminal its program runs in, and shows one in each [`PtyView`] naming
/// it.
#[derive(Default)]
pub struct PtyViewPlugin;

impl Plugin for PtyViewPlugin {
	fn build(&self, app: &mut App) {
		app.install_types::<(TerminalEmulatorPlugin, ViewPlugin)>()
			.register_type::<PtyView>()
			.add_observer(pty_terminal::give_terminal)
			.add_observer(pty_terminal::answer_program)
			.add_observer(pty_terminal::end_session)
			.add_observer(pty_view::follow_rewrapped_rows)
			.add_observer(pty_view::tell_rows_gone)
			.install_types::<(IntentTokensPlugin, PtyScrollIntents, RemoveEnded)>(
			)
			.add_observer(pty_view_input::scroll_by_intent)
			.add_observer(pty_view_input::remove_by_intent)
			.add_observer(pty_view_input::take_input)
			.add_observer(pty_view_input::take_pointer)
			.add_systems(
				Update,
				(
					(
						pty_terminal::take_offered_sizes.in_set(TakeSizesSet),
						pty_terminal::read_logs,
					)
						.chain()
						.before(FeedEmulatorsSet),
					(
						pty_terminal::show_screens,
						pty_view::keep_places,
						pty_view::show_states,
						pty_view::paint_own_grids,
						pty_terminal::tell_focus,
					)
						.chain()
						.after(FeedEmulatorsSet),
				),
			);
		pty_view_input::install_pty_bindings(app.world_mut());
	}
}

/// [`Update`] set where each session takes the size it was offered
/// ([`OfferedSize`]).
#[derive(Debug, Clone, PartialEq, Eq, Hash, SystemSet)]
pub(crate) struct TakeSizesSet;
