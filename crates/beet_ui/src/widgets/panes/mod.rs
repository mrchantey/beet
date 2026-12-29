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
//! 	<Pane own_title="notes"><PaneTabs/><PaneBody>..</PaneBody></Pane>
//! 	<Pane own_title="shell" column=1><PaneTabs/><PaneBody>..</PaneBody></Pane>
//! 	<Pane own_title="log" column=1 row=1 height=0.5><PaneTabs/><PaneBody>..</PaneBody></Pane>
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
//! # Going from page to page
//!
//! A pane showing a page of its runtime keeps every page it has shown, its
//! [`Pane::history`], and is called by the one it is on. A link in the page is
//! the pane's to follow where what shows it [`FollowsLinks`], and
//! [`PaneOp::Back`] and [`PaneOp::Forward`] step through what it has shown. A
//! document offers each where there is somewhere to go, in a [`WithBack`] and a
//! [`WithForward`].
//!
//! A pane whose subject is gone stays where it is and shows its
//! [`WithoutSubject`], where a document says so and offers what may be done
//! about it, in place of its [`WithSubject`]. After its [`PaneBody`] that is a
//! `Tab` from where its user was left.
//!
//! Every intent, what it does and the keys meaning it are declared in
//! `pane_intents.rs`, and a page lists them with [`PaneKeys`]. Each is a claim
//! like any other, declared on [`Panes`], which keeps it from a subject typed
//! into beneath it ([`KeepsClaims`](crate::prelude::KeepsClaims)), and remapped
//! by a rule:
//!
//! ```bsx
//! <Rule class="panes" close-pane="Alt+KeyQ"/>
//! ```
mod arrange;
pub use arrange::*;
mod pane;
pub use pane::*;
mod pane_entry;
pub use pane_entry::*;
mod pane_intents;
pub use pane_intents::*;
mod pane_keys;
pub use pane_keys::*;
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
