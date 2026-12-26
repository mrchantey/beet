//! Programs recorded as they ran, for a test to replay.
use super::*;
use beet_core::prelude::*;
use serde::Deserialize;

/// A program's recorded output in the asciicast format, `o` its bytes,
/// `r` a size applied and `m` a moment its screen was captured.
pub(crate) struct Recording {
	pub size: PtySize,
	pub events: Vec<(char, String)>,
	pub screens: Vec<RecordedScreen>,
}

/// What another terminal, tmux, showed at one moment of a [`Recording`].
#[derive(Deserialize)]
pub(crate) struct RecordedScreen {
	pub name: String,
	pub cursor: UVec2,
	pub alternate_screen: bool,
	pub app_cursor: bool,
	pub mouse: bool,
	pub sgr_mouse: bool,
	/// Each row's text and the sequences styling it.
	pub rows: Vec<String>,
}

impl Recording {
	/// A shell's prompt, a progress bar, long output, an editor resized
	/// while open, and the prompt again with its lines rewrapped.
	pub fn shell() -> Self {
		Self::parse(
			include_str!("fixtures/shell.cast"),
			include_str!("fixtures/shell.screens.json"),
		)
	}

	pub fn nano() -> Self {
		Self::parse(
			include_str!("fixtures/nano.cast"),
			include_str!("fixtures/nano.screens.json"),
		)
	}

	pub fn less() -> Self {
		Self::parse(
			include_str!("fixtures/less.cast"),
			include_str!("fixtures/less.screens.json"),
		)
	}

	fn parse(cast: &str, screens: &str) -> Self {
		#[derive(Deserialize)]
		struct Header {
			width: u16,
			height: u16,
		}
		let (header, events) = cast.split_once('\n').unwrap();
		let Header { width, height } = json_ext::from_str(header).unwrap();
		Self {
			size: PtySize::new(width, height).unwrap(),
			events: events
				.lines()
				.map(|line| {
					json_ext::from_str::<(f64, char, String)>(line).unwrap()
				})
				.map(|(_, kind, data)| (kind, data))
				.collect(),
			screens: json_ext::from_str(screens).unwrap(),
		}
	}

	/// The size a resize event holds, ie `80x24`.
	pub fn size(data: &str) -> PtySize {
		let (width, height) = data.split_once('x').unwrap();
		PtySize::new(width.parse().unwrap(), height.parse().unwrap()).unwrap()
	}

	/// All that happened before the screen named `screen` was captured, after
	/// the size it began at, its queries answered long since.
	#[cfg(all(feature = "pty_view", feature = "pixel"))]
	pub fn until(&self, screen: &str) -> Vec<TerminalChange> {
		self.events
			.iter()
			.take_while(|(kind, data)| *kind != 'm' || data != screen)
			.filter_map(|(kind, data)| match kind {
				'o' => Some(TerminalChange::replayed(data.clone())),
				'r' => Some(TerminalChange::Resized(Self::size(data))),
				_ => None,
			})
			.collect()
	}
}
