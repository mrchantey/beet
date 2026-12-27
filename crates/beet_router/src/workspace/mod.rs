//! A workspace: terminals, windows and pages side by side in one document, each
//! opened from a route of the runtime showing it.
//!
//! The arranging is [`Panes`], and this is what fills them. A pane shows a page
//! of the same runtime ([`PanePage`]), so a kind of subject joins a
//! workspace by mounting two routes: the page showing one by its key, and one
//! starting it and redirecting there, marked [`PaneOpener`].
//!
//! ```bsx
//! <Route path="clock" {(StartClock, HttpMethod::Post, PaneOpener, RouteMeta{sidebar_label:"Clock"})}/>
//! <Route path="clock/:key" {ScenePage{document:"Clock.bsx"}}/>
//! ```
//!
//! Where each pane sits is a record of its user's, one of the collection of
//! [`Pane`]'s own fields, `<Collection name="org.beet.ui.pane"/>`. Opening a
//! subject a pane is showing shows that pane, and anything else opens another.
//!
//! ```bsx
//! <OpenPaneMenu/>
//! <Panes bx:for="$collection:org.beet.ui.pane">
//! 	<Pane title=$record:title history=$record:history
//! 		column=$record:column row=$record:row width=$record:width height=$record:height
//! 		tabbed=$record:tabbed shown=$record:shown closed=$record:closed>
//! 		<PaneTabs/>
//! 		<PaneBody {PanePage}/>
//! 		<WithoutSubject><button {OpenAnother}>Open another</button></WithoutSubject>
//! 	</Pane>
//! </Panes>
//! ```
//!
//! # Going from page to page
//!
//! A link in a pane's page is the pane's: it goes to the page there, alone, and
//! every link on it is read against that page, whatever the workspace's own url
//! says. The pages a pane has shown are its [`Pane::history`], in its record, so
//! going back and forward outlives a reload, and what a page keeps in its url
//! ([`RecordParams`]) it keeps in its pane's entry. A subject left behind runs
//! on, and going back shows it again.
//!
//! The `workspace` package is that document, which another depends on.
//!
//! [`Panes`]: beet_ui::prelude::Panes
//! [`Pane`]: beet_ui::prelude::Pane
//! [`Pane::history`]: beet_ui::prelude::Pane::history
//! [`RecordParams`]: beet_net::prelude::RecordParams
mod open_pane;
pub use open_pane::*;
mod open_pane_menu;
pub use open_pane_menu::*;
mod page_instance;
pub use page_instance::*;
mod pane_page;
pub use pane_page::*;
mod workspace_plugin;
pub use workspace_plugin::*;
