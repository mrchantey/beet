// std-only: the browser-style Navigator drives the live-render pipeline
// (`parse_page`/`build_live_page`/`bind_surface_page`), which needs beet_ui.
#[cfg(feature = "std")]
pub(crate) mod navigator;
#[cfg(feature = "std")]
pub use navigator::*;
// std-only: what is typed in a page a navigator reloads
#[cfg(feature = "std")]
mod carried_text;
#[cfg(feature = "std")]
pub use carried_text::*;
// std-only: the navigation-failure error page (a beet_ui `#[template]`).
#[cfg(feature = "std")]
mod error_page;
#[cfg(feature = "std")]
pub use error_page::*;
mod navigate;
// std-only: the redirects a url asked for within the runtime follows
#[cfg(feature = "std")]
mod redirect_chain;
pub use navigate::*;
#[cfg(feature = "std")]
pub(crate) use redirect_chain::*;
// the surface a request's page is built for, set only by the navigator
mod live_surface;
pub use live_surface::*;
// std-only: drives navigation into the beet_ui render-media pipeline.
#[cfg(feature = "std")]
mod navigator_plugin;
#[cfg(feature = "std")]
pub use navigator_plugin::*;
// std-only: the surface a live page is bound to and painted into (needs beet_ui).
#[cfg(feature = "std")]
mod page_host;
#[cfg(feature = "std")]
pub use page_host::*;
// std-only: the scene editor's route, its target the url's
#[cfg(feature = "std")]
mod scene_editor_page;
#[cfg(feature = "std")]
pub use scene_editor_page::*;
// std-only: link classification + OnOpenLink (needs beet_ui ElementQuery/LinkView).
#[cfg(feature = "std")]
mod open_link;
#[cfg(feature = "std")]
pub use open_link::*;
// std: the browser's server facet, registered on every target so an entry
// keeps its shape, booting only in a browser tab.
#[cfg(feature = "std")]
mod dom_server;
#[cfg(feature = "std")]
pub use dom_server::*;
// std: the browser surface the facet boots, painted by the DOM sink on wasm.
#[cfg(feature = "std")]
mod dom_host;
#[cfg(feature = "std")]
pub use dom_host::*;
// std: a terminal session's theme, what its request pins
#[cfg(feature = "std")]
mod session_theme;
#[cfg(feature = "std")]
pub use session_theme::*;
// where the site each surface shows is served, asked by a workspace's panes
#[cfg(feature = "workspace")]
mod mount_query;
#[cfg(feature = "workspace")]
pub(crate) use mount_query::*;
// std: a params-bound record and the url of the page showing it
#[cfg(feature = "std")]
mod record_params_sync;
#[cfg(feature = "std")]
pub use record_params_sync::*;
// the device of whoever is at this process's own terminal, window or screen
#[cfg(all(
	feature = "surface_input",
	feature = "native",
	not(target_arch = "wasm32")
))]
mod local_device;
#[cfg(all(
	feature = "surface_input",
	feature = "native",
	not(target_arch = "wasm32")
))]
pub(crate) use local_device::*;
// the account of whoever is at this process's own terminal, window or screen
#[cfg(all(
	feature = "surface_input",
	feature = "atproto",
	feature = "native",
	feature = "vault",
	not(target_arch = "wasm32")
))]
mod local_user;
#[cfg(all(
	feature = "surface_input",
	feature = "atproto",
	feature = "native",
	feature = "vault",
	not(target_arch = "wasm32")
))]
pub(crate) use local_user::*;
// what a terminal's server, a window's and a screen's boot alike
#[cfg(all(feature = "std", feature = "surface_input"))]
mod local_surface;
#[cfg(all(feature = "std", feature = "surface_input"))]
pub use local_surface::*;
// std: a page in a window of its own, registered on every target so an entry
// keeps its shape, booting only in a runtime that opens windows.
#[cfg(feature = "std")]
mod window_server;
#[cfg(feature = "std")]
pub use window_server::*;
#[cfg(feature = "tui")]
mod tui_server;
#[cfg(feature = "tui")]
pub use tui_server::*;
// the multi-tenant SSH-TUI server (needs the russh server transport).
// people connected over ssh signing in as themselves
#[cfg(all(
	feature = "ssh",
	feature = "atproto",
	feature = "native",
	feature = "vault",
	not(target_arch = "wasm32")
))]
mod ssh_sign_in;
#[cfg(all(
	feature = "ssh",
	feature = "atproto",
	feature = "native",
	feature = "vault",
	not(target_arch = "wasm32")
))]
pub use ssh_sign_in::*;
#[cfg(feature = "ssh")]
mod ssh_tui_server;
#[cfg(feature = "ssh")]
pub use ssh_tui_server::*;
