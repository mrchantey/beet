//! The browser [`WebHead`]: a wasm socket client serving the perceive-act head.
//!
//! Mirrors the in-process `<MockHead>` (the `thread`-gated `perceive_act` module),
//! but in a browser tab: its own top-level root (route-tree isolation) connecting
//! back to the agent's socket server as the `head` client, serving `take-photo`
//! (the browser's default camera), `speak-text` (the browser's own speech, declared on
//! the root as its voice) and `show-image` (a rendered `<img>` face). No `BlobStore`:
//! the webcam replaces the fixtures.
//!
//! The capabilities, the `WhoAmI`/`ClientRole` client primitives and the JSON wire
//! types ([`DisplayedImage`], [`ShowImageInput`], [`SpeakTextInput`]) come from
//! `perceive_act_core`, shared verbatim with the native agent - no local mirror.
use super::*;
use beet_av::prelude::*;
use beet_core::prelude::*;
use beet_net::sockets::*;
use beet_router::prelude::*;

/// The browser head: connects to the agent's socket server as the `head` client and
/// serves the head capabilities from the browser (webcam, speech, a rendered face).
///
/// Its own top-level root, so its route tree stays isolated from the agent's
/// identically-named capabilities, exactly like `<MockHead>`. Spawn it from a head
/// program `.bsx` the wasm binary runs (`<WebHead/>`). With no `url` the agent is
/// assumed to be the host serving this page (`ws://<page-host>:8338`), so the same
/// head program works from the serving machine and from a phone on the LAN.
#[template(system)]
pub fn WebHead(
	/// The agent's socket url, eg `ws://192.168.1.7:8338`. Defaults to the page's
	/// own host on the default socket port.
	#[prop(default)]
	url: Option<String>,
	mut commands: Commands,
) {
	let url = url.unwrap_or_else(default_agent_url);
	info!("head connecting to agent: {url}");
	commands.spawn((
		PersistentSocket::new(url),
		ExchangeSocket::json(),
		Router,
		ClientRole(SmolStr::new("head")),
		// the voice every `speak-text` below speaks in
		WebSpeechSynth::default(),
		children![
			route::new("whoami", WhoAmI),
			route::new("take-photo", TakePhoto {
				camera: Some(DeviceInfo::DEFAULT.into()),
			}),
			route::new("speak-text", SpeakText::default()),
			route::new("show-image", ShowImage)
		],
	));
}

/// The agent socket url assumed when none is given: the host serving this page,
/// on the default socket port (the v3 scene runs the head http server and the
/// agent socket server on one machine). Follows the page scheme: an https page
/// (a `Tls`-serving entry) connects back over wss, since a secure page blocks
/// plaintext `ws://` as mixed content.
fn default_agent_url() -> String {
	let location = web_sys::window().map(|window| window.location());
	let hostname = location
		.as_ref()
		.and_then(|location| location.hostname().ok())
		.filter(|hostname| !hostname.is_empty())
		.unwrap_or_else(|| "127.0.0.1".to_string());
	let scheme = match location
		.and_then(|location| location.protocol().ok())
		.as_deref()
	{
		Some("https:") => "wss",
		_ => "ws",
	};
	format!("{scheme}://{hostname}:8338")
}
