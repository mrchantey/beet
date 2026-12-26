//! Panes: a box divided between its children, each saying where it sits, a
//! workspace of terminals, windows and pages.
//!
//! [`Panes`] is a row of columns. A column holds one pane, several stacked, or
//! several as tabs, one of them shown. Each child is a [`Pane`], whose fields
//! are its place, so an arrangement is as many values as it has panes and a
//! list of records arranges itself:
//!
//! ```bsx
//! <Panes>
//! 	<Pane title="notes"><PaneTabs/><PaneBody>..</PaneBody></Pane>
//! 	<Pane title="shell" column=1><PaneTabs/><PaneBody>..</PaneBody></Pane>
//! 	<Pane title="log" column=1 row=1 height=0.5><PaneTabs/><PaneBody>..</PaneBody></Pane>
//! </Panes>
//! ```
//!
//! Listed from records, each row holds one: `<Panes bx:for="$collection:..">`
//! around a [`Pane`] whose fields each bind their own, ie
//! `column=$record:column`.
//!
//! A pane is placed by its insets and never moved between parents, so what is
//! in it keeps its focus, its scroll and, in a browser, its document, however
//! it is arranged.
//!
//! # Arranging
//!
//! A [`PaneOp`] is every way a user arranges panes, asked of a pane by
//! [`ArrangePane`]: a button carries one, and a key means one by its intent
//! ([`PaneIntentPlugin`]). Each acts on the pane it was asked from, else the
//! one last focused.
//!
//! A closed pane is shown again from a [`ClosedPanes`].
//!
//! A pane whose subject is gone stays where it is and shows its
//! [`WithoutSubject`], where a document says so and offers what may be done
//! about it, in place of its [`WithSubject`]. After its [`PaneBody`] that is a
//! `Tab` from where its user was left.
//!
//! | Keys | Intent | Does |
//! | --- | --- | --- |
//! | `Alt` and an arrow | `focus-pane-left` and so on | focuses the pane beside it |
//! | `Shift+Alt` and an arrow | `resize-pane-left` and so on | moves its right or lower edge |
//! | `Control+Alt` and an arrow | `move-pane-left` and so on | moves it, joining the column beside it where it is alone in its own |
//! | `Alt+PageDown`, `Alt+PageUp` | `next-pane-tab`, `previous-pane-tab` | shows another tab of its column |
//! | `Alt+T` | `toggle-pane-tabs` | makes its column tabs, or a stack again |
//! | `Alt+W` | `close-pane` | closes it, never ending a subject it shows |
//! | `Shift+Alt+W` | `end-pane-subject` | ends the subject it shows, never closing it |
//! | `Alt+O` | `focus-pane-menu` | focuses the page's [`PaneMenu`] |
//!
//! Each is a claim like any other, declared on [`Panes`] and on every
//! [`View`](crate::prelude::View) in one, which keeps it from the subject
//! typed into, and remapped by a rule.
mod arrange;
pub use arrange::*;
mod pane;
pub use pane::*;
mod pane_intents;
pub use pane_intents::*;
mod pane_op;
pub use pane_op::*;
mod pane_subject;
pub use pane_subject::*;
mod pane_tabs;
pub use pane_tabs::*;
mod panes_plugin;
pub use panes_plugin::*;
mod style;
#[cfg(all(
	test,
	feature = "tui",
	feature = "pixel",
	feature = "scene",
	feature = "testing"
))]
mod test;
