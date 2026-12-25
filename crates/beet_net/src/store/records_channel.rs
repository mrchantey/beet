//! [`RecordsChannel`]: how a browser's runtimes of one origin tell each other
//! a user's records changed.
#[cfg(all(target_arch = "wasm32", feature = "std"))]
use beet_core::prelude::*;

/// The channel a browser's runtimes of one origin, its tabs and its service
/// worker, tell each other on that a user's records changed, so each reads
/// its layers again and shows what another wrote. A [`WebChannel`]
/// named [`NAME`](Self::NAME); outside a browser every runtime holds its
/// own records and nothing is told.
///
/// It says a record was written and no more: whether this browser holds one
/// only a runtime can show is the `RecordsMark`'s, on a channel of its own.
pub struct RecordsChannel;

impl RecordsChannel {
	/// The channel's name.
	pub const NAME: &'static str = "beet:records";
	/// The word told on it, by a runtime written in script alike.
	pub const WRITTEN: &'static str = "written";

	/// Tell every runtime of this origin the user's records changed, this
	/// one's other listeners included. A no-op outside a browser, a Worker
	/// included.
	pub fn announce() {
		#[cfg(all(target_arch = "wasm32", feature = "std"))]
		WebChannel::announce(Self::NAME, Self::WRITTEN);
	}

	/// Every announcement made after it opens, as a stream, `None` outside a
	/// browser: a Worker, Deno or Node has no `BroadcastChannel`, and holds no
	/// user's records another runtime writes.
	///
	/// ## Errors
	/// Errors where the browser refuses the channel.
	#[cfg(all(target_arch = "wasm32", feature = "std"))]
	pub fn listen() -> Result<Option<HtmlEventListener<web_sys::MessageEvent>>>
	{
		WebChannel::listen(Self::NAME)
	}
}

#[cfg(all(test, target_arch = "wasm32", feature = "std"))]
mod test {
	use super::*;

	/// Outside a browser there is no channel to open, so a runtime there,
	/// ie a Worker serving pages, follows nothing rather than failing every
	/// scene it builds, and an announcement is a no-op.
	#[beet_core::test]
	async fn outside_a_browser_listens_for_nothing() {
		js_runtime::environment().is_browser().xpect_false();
		RecordsChannel::listen().unwrap().is_none().xpect_true();
		RecordsChannel::announce();
	}
}
