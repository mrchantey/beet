//! The acceptance harness: a case written once drives every surface.
//!
//! Every piece an example is made of is unit-tested in its own crate; what
//! only a suite over the *authored* entry can show is that the pieces
//! assemble. Such a case is an `async fn` over `impl` [`SurfaceHost`], the
//! vocabulary every surface shares (go to a path, reload, click a control by
//! its text, type, press a key, wait for text and for its absence, read a
//! document from the published store), instantiated once per surface:
//! [`TuiHost`] boots the entry into an in-process terminal and drives it
//! with terminal bytes, [`PixelHost`] onto the pixels a window shows and
//! drives it with the messages a window writes, [`BrowserHost`] serves it as the binary does and
//! drives a real tab with trusted input. Each host's own methods stay
//! reachable for a case that inspects what only its surface can, the world
//! in a terminal or in pixels, adoption and the network in a browser.
//!
//! An example is booted from an in-memory copy of its files
//! ([`ExampleStore`]), so every case is a first boot over the authored files
//! alone and every write lands in memory.
//!
//! ```ignore
//! async fn shows_the_rows(mut host: impl SurfaceHost) {
//! 	host.wait_for("buy milk").await;
//! 	host.close().await;
//! }
//! ```
#[cfg(feature = "workspace")]
mod arranged_panes;
#[cfg(all(feature = "webdriver", not(target_arch = "wasm32")))]
mod browser_host;
#[cfg(all(feature = "http", not(target_arch = "wasm32")))]
mod cuttable_network;
#[cfg(any(feature = "tui", all(feature = "pixel", feature = "surface_input")))]
mod entry_host;
mod example_store;
#[cfg(all(feature = "pixel", feature = "surface_input"))]
mod pixel_host;
#[cfg(all(
	feature = "http",
	feature = "pds_host",
	feature = "sqlite",
	not(target_arch = "wasm32")
))]
mod served_pds;
#[cfg(all(
	feature = "atproto",
	feature = "http",
	feature = "sqlite",
	not(target_arch = "wasm32")
))]
mod served_runtime;
#[cfg(all(
	feature = "webdriver",
	feature = "http",
	feature = "pds_host",
	not(target_arch = "wasm32")
))]
mod sign_in_network;
mod surface_host;
#[cfg(feature = "workspace")]
mod test_openers;
#[cfg(feature = "tui")]
mod tui_host;
#[cfg(feature = "workspace")]
pub use arranged_panes::*;
#[cfg(all(feature = "webdriver", not(target_arch = "wasm32")))]
pub use browser_host::*;
#[cfg(all(feature = "http", not(target_arch = "wasm32")))]
pub use cuttable_network::*;
#[cfg(any(
	feature = "tui",
	all(feature = "pixel", feature = "surface_input")
))]
pub use entry_host::*;
pub use example_store::*;
#[cfg(all(feature = "pixel", feature = "surface_input"))]
pub use pixel_host::*;
#[cfg(all(
	feature = "http",
	feature = "pds_host",
	feature = "sqlite",
	not(target_arch = "wasm32")
))]
pub use served_pds::*;
#[cfg(all(
	feature = "atproto",
	feature = "http",
	feature = "sqlite",
	not(target_arch = "wasm32")
))]
pub use served_runtime::*;
#[cfg(all(
	feature = "webdriver",
	feature = "http",
	feature = "pds_host",
	not(target_arch = "wasm32")
))]
pub use sign_in_network::*;
pub use surface_host::*;
#[cfg(feature = "workspace")]
pub use test_openers::*;
#[cfg(feature = "tui")]
pub use tui_host::*;
