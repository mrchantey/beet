//! In-process mock head and body clients for the perceive-act demo.
//!
//! Each is a socket client on its own root that connects to the agent, announces its
//! role via `whoami`, and serves that role's capabilities with mock effects. Spawned
//! same-process for v1; v2 swaps the body for a real wgpu fox, v3 the head for a
//! browser and the body for a device. The client is its own root so its route tree
//! stays isolated from the agent's identically-named capabilities.
use super::*;
use crate::beet::prelude::OpenAiSpeechSynth;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_net::sockets::*;
use beet_router::prelude::*;

/// The in-process mock head: connects to the agent and serves the head capabilities
/// on this machine. `take-photo` reads the floor-photo fixtures, or the camera named
/// by `camera`; `speak-text` speaks through a local Kokoro server on the speaker named
/// by `speaker`, else the default; and `show-image` logs the chosen image (a rendered
/// face lands with the web head in v3).
#[template(system)]
pub fn MockHead(
	/// The agent's socket url, eg `ws://127.0.0.1:8338`.
	#[prop]
	url: String,
	/// The camera `take-photo` uses, by name; `None` plays the floor-photo fixtures.
	#[prop(default)]
	camera: Option<String>,
	/// The speaker `speak-text` plays on, by name; `None` for the default.
	#[prop(default)]
	speaker: Option<String>,
	/// The Kokoro voice the head speaks in.
	#[prop(default = String::from("am_michael"))]
	voice: String,
	mut commands: Commands,
) {
	commands.spawn((
		PersistentSocket::new(url),
		ExchangeSocket::json(),
		Router,
		ClientRole(SmolStr::new("head")),
		// the head owns its fixtures: a disk store rooted at the workspace (the same
		// rooting the CLI uses), so `take-photo` reads the floor-photo fixtures
		// through its own `AncestorQuery<&BlobStore>` when no camera is named.
		BlobStore::new(FsStore::new(
			AbsPath::new(fs_ext::workspace_root())
				.expect("workspace root resolves"),
		)),
		// the voice every `speak-text` below speaks in
		OpenAiSpeechSynth::kokoro(voice),
		children![
			WhoAmI,
			TakePhoto {
				camera: camera.map(Into::into),
			},
			SpeakText {
				speaker: speaker.map(Into::into),
			},
			ShowImage
		],
	));
}

/// The in-process mock body: connects to the agent and serves `drive`, recording the
/// commanded velocity (a real fox drive lands with the wgpu body in v2).
#[template(system)]
pub fn MockBody(
	/// The agent's socket url, eg `ws://127.0.0.1:8338`.
	#[prop]
	url: String,
	mut commands: Commands,
) {
	commands.spawn((
		PersistentSocket::new(url),
		ExchangeSocket::json(),
		Router,
		ClientRole(SmolStr::new("body")),
		children![WhoAmI, LogDriveForDuration],
	));
}
