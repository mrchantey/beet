//! A workspace: terminals, windows and pages side by side in one document, each
//! opened from a route of the runtime showing it.
//!
//! The arranging is [`Panes`], and this is what fills them. A pane shows a page
//! of the same runtime ([`PageInstance`]), so a kind of subject joins a
//! workspace by mounting two routes: the page showing one by its key, and one
//! starting it and redirecting there, marked [`PaneOpener`].
//!
//! ```bsx
//! <Route path="clock" {(StartClock, HttpMethod::Post, PaneOpener, RouteMeta{sidebar_label:"Clock"})}/>
//! <Route path="clock/:key" {ScenePage{document:"Clock.bsx"}}/>
//! ```
//!
//! Where each pane sits is a record of its user's, one of the collection of
//! [`Pane`]'s own fields, `<Collection name="org.beet.ui.pane"/>`. A pane showing
//! a subject is keyed by the subject's key, so opening it twice shows the one
//! pane, and any other by a fresh one.
//!
//! ```bsx
//! <PaneOpeners/>
//! <Panes bx:for="$collection:org.beet.ui.pane">
//! 	<Pane title=$record:title page=$record:page opener=$record:opener
//! 		column=$record:column row=$record:row width=$record:width height=$record:height
//! 		tabbed=$record:tabbed shown=$record:shown closed=$record:closed>
//! 		<PaneTabs/>
//! 		<PaneGone><button {ReopenPane}>Open again</button><button {PaneOp::Close}>Dismiss</button></PaneGone>
//! 		<PaneBody {PageInstance{route:$record:page}}/>
//! 	</Pane>
//! </Panes>
//! ```
//!
//! The `workspace` package is that document, which another depends on.
//!
//! [`Panes`]: beet_ui::prelude::Panes
//! [`Pane`]: beet_ui::prelude::Pane
mod open_pane;
pub use open_pane::*;
mod page_instance;
pub use page_instance::*;
mod pane_openers;
pub use pane_openers::*;
mod workspace_plugin;
pub use workspace_plugin::*;
