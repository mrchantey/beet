//! The responder's declaration: [`MdnsAdvertiser`] names the `.local` host a
//! server answers for.
use beet_core::prelude::*;

/// Beside a server, advertises its device as `hostname.local` while the server
/// runs, answering mDNS `A` queries for it with the device's IPv4, so a peer
/// reaches it by name: `<HttpServer {(CallOnReady, MdnsAdvertiser{hostname:"beet-esp"})}>`.
///
/// Platform-free: the server's backend is its driver, owning the multicast
/// socket, ie beet_esp's responder.
#[derive(Debug, Default, Clone, PartialEq, Component, Reflect)]
#[reflect(Component, Default)]
pub struct MdnsAdvertiser {
	/// The bare host label, without the `.local` suffix, ie `beet-esp` for
	/// `beet-esp.local`.
	pub hostname: SmolStr,
}

impl MdnsAdvertiser {
	/// Advertise `hostname.local`.
	pub fn new(hostname: impl Into<SmolStr>) -> Self {
		Self {
			hostname: hostname.into(),
		}
	}
}
