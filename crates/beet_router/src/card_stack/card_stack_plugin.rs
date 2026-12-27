//! The self-contained stack-of-cards plugin.

use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_ui::prelude::*;

/// A self-contained plugin turning a router into a HyperCard-style stack of
/// cards: a [`CardDeck`] marker opts a router in, and everything the stack needs
/// rides along here. [`RouterPlugin`] installs it, every piece gated on a
/// [`CardDeck`], so a plain router is untouched.
///
/// What it wires:
/// - the [`CardDeck`] marker for markup, and its [`CardParams`] at subtree
///   scope, so every route of a deck takes `--card` and `--slide`. The
///   marker's own hook pushes its render and request middleware.
/// - the [`card_rules`] layout: the per-card frame and its body layouts, added to
///   the shared [`RuleSet`] so they compose with the material set.
/// - the card intents ([`CardNext`] and its like), bound to the arrow, space
///   and page keys on a deck's pages alone, which step the in-world
///   [`Navigator`] through the stack.
#[derive(Default)]
pub struct CardStackPlugin;

impl Plugin for CardStackPlugin {
	fn build(&self, app: &mut App) {
		app.install_types::<CorePlugin>()
			.register_type::<CardDeck>()
			.install(SubtreeParams::declare_on::<CardDeck, CardParams>());
		// the card-stack layout rules extend the shared rule set, as the
		// material and style plugins do, so they compose with the material set
		app.world_mut()
			.global_mut()
			.get_or_init::<RuleSet>()
			.extend_rules(card_rules());
		// a deck is stepped through on a surface Beet paints
		#[cfg(feature = "surface_input")]
		app.install_types::<(
			FocusPlugin,
			CardPrevious,
			CardNext,
			CardFirst,
			CardLast,
		)>()
			.add_observer(bind_deck)
			.add_observer(step_card);
	}
}
