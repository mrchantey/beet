//! The intents a user arranges panes by.
use super::style::*;
use super::*;
use crate::prelude::*;
use beet_core::prelude::*;

crate::intent_table! {
	/// The intents of panes, bound wherever [`PANES`] are.
	pub PaneIntents: PaneOp {
		/// Goes to the pane to the left.
		FocusPaneLeft, "focus-pane-left", PaneOp::Focus(PaneSide::Left), "Alt+ArrowLeft";
		/// Goes to the pane to the right.
		FocusPaneRight, "focus-pane-right", PaneOp::Focus(PaneSide::Right), "Alt+ArrowRight";
		/// Goes to the pane above.
		FocusPaneUp, "focus-pane-up", PaneOp::Focus(PaneSide::Up), "Alt+ArrowUp";
		/// Goes to the pane below.
		FocusPaneDown, "focus-pane-down", PaneOp::Focus(PaneSide::Down), "Alt+ArrowDown";
		/// Moves a pane left, joining the column there where it is
		/// alone in its own.
		MovePaneLeft, "move-pane-left", PaneOp::Move(PaneSide::Left), "Control+Alt+ArrowLeft";
		/// Moves a pane right, joining the column there where it is
		/// alone in its own.
		MovePaneRight, "move-pane-right", PaneOp::Move(PaneSide::Right), "Control+Alt+ArrowRight";
		/// Moves a pane up its column.
		MovePaneUp, "move-pane-up", PaneOp::Move(PaneSide::Up), "Control+Alt+ArrowUp";
		/// Moves a pane down its column.
		MovePaneDown, "move-pane-down", PaneOp::Move(PaneSide::Down), "Control+Alt+ArrowDown";
		/// Moves the edge beside a pane left.
		ResizePaneLeft, "resize-pane-left", PaneOp::Resize(PaneSide::Left), "Shift+Alt+ArrowLeft";
		/// Moves the edge beside a pane right.
		ResizePaneRight, "resize-pane-right", PaneOp::Resize(PaneSide::Right), "Shift+Alt+ArrowRight";
		/// Moves the edge below a pane up.
		ResizePaneUp, "resize-pane-up", PaneOp::Resize(PaneSide::Up), "Shift+Alt+ArrowUp";
		/// Moves the edge below a pane down.
		ResizePaneDown, "resize-pane-down", PaneOp::Resize(PaneSide::Down), "Shift+Alt+ArrowDown";
		/// Shows the next tab of a pane's column.
		NextPaneTab, "next-pane-tab", PaneOp::ShowNextTab, "Alt+PageDown";
		/// Shows the previous tab of a pane's column.
		PreviousPaneTab, "previous-pane-tab", PaneOp::ShowPreviousTab, "Alt+PageUp";
		/// Makes a pane's column tabs, or a stack again.
		TogglePaneTabs, "toggle-pane-tabs", PaneOp::ToggleTabs, "Alt+KeyT";
		/// Goes back to the page a pane showed before.
		PaneBack, "pane-back", PaneOp::Back, "Shift+Alt+PageUp";
		/// Goes forward to the page a pane was taken back from.
		PaneForward, "pane-forward", PaneOp::Forward, "Shift+Alt+PageDown";
		/// Closes a pane, never ending a subject it shows.
		ClosePane, "close-pane", PaneOp::Close, "Alt+KeyW";
		/// Ends the subject a pane shows, never closing it.
		EndPaneSubject, "end-pane-subject", PaneOp::EndSubject, "Shift+Alt+KeyW";
		/// Goes to what may be opened.
		FocusPaneMenu, "focus-pane-menu", PaneOp::FocusMenu, "Alt+KeyO";
	}
}

/// Installs the [`PaneIntents`], the keys meaning each and what they do, see
/// the [module docs](super).
#[derive(Default)]
pub struct PaneIntentPlugin;

impl Plugin for PaneIntentPlugin {
	fn build(&self, app: &mut App) {
		app.install_types::<(IntentTokensPlugin, PaneIntents)>()
			.add_observer(ask_by_intent);
		app.world_mut()
			.global_mut()
			.get_or_init::<RuleSet>()
			.extend_rules([PaneIntents::bind(
				Rule::new().with_selector(Selector::class(PANES)),
			)]);
	}
}

/// Observer: a pane's intent pressed asks for its operation, of the current pane.
fn ask_by_intent(ev: On<IntentEdge>, panes: PaneQuery, mut commands: Commands) {
	if ev.pressed
		&& let Some(op) = PaneIntents::asked(&ev)
		&& let Some(entity) = panes.container_of(ev.entity)
	{
		commands.trigger(ArrangePane { entity, op });
	}
}
