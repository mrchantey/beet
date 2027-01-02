//! Agnostic reactive chat UI for a [`ThreadRecords`](crate::prelude::ThreadRecords), built on `beet_ui`.
//!
//! [`ThreadView`] renders a window's records as a scroll container holding one
//! row entity a drawn post, each row its own [`Record`] its fields bind to
//! through a [`FieldRef`], those about the screen alone on a surface beet lays
//! out. The view draws only what changed since it last
//! looked ([`ThreadRecords::changed_since`](crate::prelude::ThreadRecords::changed_since)),
//! so an appended post spawns one row and a growing in-progress body writes
//! that row's document alone, however long the thread. A message is drawn as
//! the markdown it is ([`Prose`]), a tool call and its output each fold to a
//! line, and a choice offers its options as buttons beside a composer. The
//! view + composer are host-agnostic
//! ([`ThreadView`] / [`CreatePostForm`]), and a thread whose agent speaks has
//! its voice bar beside the composer ([`VoiceControls`]); hosting is the server's job, and a thread
//! scene wraps its routes in `beet_router`'s chrome-free `PageShell`. A page each
//! surface has its own of, with its own view and composer, is a
//! [`PrefabPage`], its window a
//! [`PageWindow`](crate::prelude::PageWindow).
//! `beet_ui` never depends on `beet_thread`; this layer is additive, behind the
//! `ui` feature.

// the served surface's end-to-end suite
#[cfg(test)]
mod chat_surface;
mod input;
#[cfg(test)]
pub(crate) mod test_ext;
pub use input::*;
mod prose;
pub use prose::*;
mod thread_ask;
pub use thread_ask::*;
mod tab_window;
mod thread_wire;
pub use tab_window::*;
// a tab is served by a native runtime
#[cfg(not(target_arch = "wasm32"))]
mod thread_tabs;
#[cfg(not(target_arch = "wasm32"))]
pub use thread_tabs::*;
mod thread_check;
mod thread_ref;
pub use thread_ref::*;
mod row_places;
mod thread_view;
pub use thread_view::*;
mod voice_controls;
pub use voice_controls::*;
// the spoken surface's end-to-end suite
#[cfg(all(test, feature = "agent"))]
mod voice_surface;

use beet_core::prelude::*;
use beet_router::prelude::*;
use beet_ui::prelude::SurfaceReflowSet;
use thread_wire::*;

/// Registers the views' row drawing, their scroll and the reactive UI
/// types. Pairs with `beet_ui`'s [`CharcellTuiPlugin`](beet_ui::prelude::CharcellTuiPlugin) (or any renderer that
/// drives the document chain) and the [`ThreadPlugin`](crate::prelude::ThreadPlugin).
#[derive(Default)]
pub struct ThreadUiPlugin;

impl Plugin for ThreadUiPlugin {
	fn build(&self, app: &mut App) {
		app.install_types::<RouterPlugin>();
		app.register_type::<ThreadView>()
			.register_type::<ThreadScroll>()
			.register_type::<CreatePostForm>()
			.register_type::<VoiceControls>()
			// the thread<->UI relationship binding views/forms to their thread
			.register_type::<ThreadRef>()
			.register_type::<ThreadRefs>()
			// the composer posts on submit and stops on a dismissal
			.add_observer(input::post_on_submit)
			.add_observer(input::show_answer)
			.add_observer(thread_ask::answer_ask)
			.add_observer(read_older_answered)
			.add_observer(draw_whole)
			.add_observer(input::stop_on_dismiss)
			.add_observer(input::carry_edit)
			// what `beet check` says of a page's thread
			.install(PageCheck(thread_check::check_page_threads));
		// a tab's thread, over the channel to its server
		app.install_types::<ClientIoPlugin>()
			.register_type::<TabWindow>()
			.install(ClientIoEvent::<JoinThread>::from_client())
			.install(ClientIoEvent::<GotPosts>::from_client())
			.install(ClientIoEvent::<TabAsk>::from_client())
			.install(ClientIoEvent::<ThreadPosts>::from_server())
			.install(ClientIoEvent::<TabAnswer>::from_server())
			.install(ClientIoEvent::<JoinRefused>::from_server())
			.add_observer(tab_window::join_on_open)
			.add_observer(tab_window::refuse_on_close)
			.add_observer(tab_window::take_posts)
			.add_observer(tab_window::hear_refusal)
			.add_observer(tab_window::send_ask)
			.add_observer(tab_window::hear_answer);
		#[cfg(not(target_arch = "wasm32"))]
		app.register_type::<ThreadTabs>()
			.add_observer(thread_tabs::join_tab)
			.add_observer(thread_tabs::tab_drew)
			.add_observer(thread_tabs::tab_asked)
			.add_observer(thread_tabs::answer_tab)
			// after window sync, so a change is sent the frame it lands
			.add_systems(Last, thread_tabs::send_tab_posts);
		// draw what changed in each view's rows, pin to the bottom or hold a
		// scrolled up reader's place, and read older posts near the top
		app.add_systems(
			Update,
			(sync_thread_rows, follow_thread_scroll, read_older_on_scroll)
				.chain(),
		)
		.add_systems(
			Update,
			(voice_controls::sync_voice_controls, input::hide_closed),
		)
		.add_systems(
			First,
			crate::types::leave_closed.after(crate::types::judge_readers),
		)
		// where the rows were laid out, before anything clamps or paints them
		.add_systems(
			PostParseTree,
			settle_thread_rows.in_set(SurfaceReflowSet),
		);
	}
}
