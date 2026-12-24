//! [`ThinWebRuntime`]: the script serving a page that needs no world.

/// The script a package ships as its
/// [`ThinWebRuntime`](beet_core::prelude::Platform::ThinWebRuntime), written by
/// hand and held by the binary that builds it.
///
/// ```bsx
/// <Package name="todos" version="0.1.0">
/// 	<Runtime name="beet-ui" platform="browser" features=["web_ui"]/>
/// 	<Runtime name="beet-thin" platform="thin-web"/>
/// </Package>
/// ```
pub struct ThinWebRuntime;

impl ThinWebRuntime {
	/// The runtime's one file ([`Platform::JS`](beet_core::prelude::Platform::JS)).
	pub fn body() -> &'static str { include_str!("body.js") }
}
