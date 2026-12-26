#[cfg(target_arch = "wasm32")]
use beet_core::prelude::*;

/// The panel a browser opens beside its user's tabs, `panel.html`, showing the
/// first page of the extension's own [`Router`](beet_router::prelude::Router).
pub struct ExtensionPanel;

impl ExtensionPanel {
	/// The channel the panel hears that it is to show itself again on.
	pub const CHANNEL: &'static str = "beet:panel";

	/// Have the panel show itself again, as what it shows has changed.
	pub fn show_again() {
		#[cfg(target_arch = "wasm32")]
		WebChannel::announce(Self::CHANNEL, WebChannel::WRITTEN);
	}
}
