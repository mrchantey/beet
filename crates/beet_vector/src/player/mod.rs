//! What plays a document's media: [`Subtitles`], the cues of whatever runs
//! shown as text in its picture, [`StaticPlayer`], its animated svg and its
//! sound on a page with no runtime, [`InstancePlayer`], the instance it holds,
//! following its props, and [`BakedPlayer`], either played from its baked
//! timeline where the page has a runtime.
#[cfg(feature = "player")]
mod baked_player;
#[cfg(all(
	test,
	feature = "webdriver",
	feature = "opus",
	not(target_arch = "wasm32")
))]
mod chromium;
mod instance_player;
#[cfg(feature = "player")]
mod player_site;
mod static_player;
#[cfg(feature = "player")]
mod subtitles;
#[cfg(feature = "player")]
pub use baked_player::*;
pub use instance_player::*;
pub use static_player::*;
#[cfg(feature = "player")]
pub use subtitles::*;
