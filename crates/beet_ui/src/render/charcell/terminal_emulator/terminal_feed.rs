use super::*;
use alloc::collections::VecDeque;
use beet_core::prelude::*;
use bytes::Bytes;

/// Feeds each [`TerminalEmulator`] what its [`TerminalFeed`] holds, every
/// [`Update`], so a program is answered whether or not anything shows it.
#[derive(Debug, Default, Clone, Copy)]
pub struct TerminalEmulatorPlugin;

impl Plugin for TerminalEmulatorPlugin {
	fn build(&self, app: &mut App) { app.add_systems(Update, feed_emulators); }
}

/// What a [`TerminalEmulator`] has yet to read, in the order it happened.
#[derive(Debug, Default, Clone, PartialEq, Eq, Deref, DerefMut, Component)]
pub struct TerminalFeed(VecDeque<TerminalChange>);

impl TerminalFeed {
	/// Adds a change after those it holds.
	pub fn with_change(mut self, change: TerminalChange) -> Self {
		self.push_back(change);
		self
	}
}

/// What happened to a terminal: a program wrote to it, or its size changed. A
/// program's screen is these replayed from the size it began at, a size being
/// part of the stream because the lines around it reflow.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TerminalChange {
	/// Bytes the program is writing now, its queries answered by a
	/// [`TerminalReply`].
	Output(Bytes),
	/// Bytes it wrote before, its queries answered then.
	Replayed(Bytes),
	/// It was given this size.
	Resized(PtySize),
}

impl TerminalChange {
	/// Bytes the program is writing now.
	pub fn output(bytes: impl Into<Bytes>) -> Self {
		Self::Output(bytes.into())
	}

	/// Bytes the program wrote before.
	pub fn replayed(bytes: impl Into<Bytes>) -> Self {
		Self::Replayed(bytes.into())
	}
}

/// What a terminal answers a program's query with, ie where its cursor is,
/// for whoever runs the program to write to it.
#[derive(Debug, Clone, PartialEq, Eq, EntityEvent)]
pub struct TerminalReply {
	/// The [`TerminalEmulator`] asked.
	pub entity: Entity,
	/// Every answer to one [`TerminalChange`], in the order asked.
	pub bytes: Bytes,
}

/// Text a program asked its terminal to write to the user's clipboard, for
/// whoever shows the terminal to copy there. Triggered only for an emulator
/// that [allows it](TerminalEmulator::with_clipboard_writes).
#[derive(Debug, Clone, PartialEq, Eq, EntityEvent)]
pub struct TerminalClipboardWrite {
	/// The [`TerminalEmulator`] asked.
	pub entity: Entity,
	/// The text asked to be copied.
	pub content: SmolStr,
}

/// ECS system: read each [`TerminalFeed`] into its [`TerminalEmulator`], then
/// what changed into its [`TerminalScreen`].
fn feed_emulators(
	mut emulators: Populated<
		(
			Entity,
			&mut TerminalEmulator,
			&mut TerminalFeed,
			&mut TerminalScreen,
		),
		Or<(Changed<TerminalFeed>, Changed<TerminalEmulator>)>,
	>,
	mut commands: Commands,
) {
	for (entity, mut emulator, mut feed, mut screen) in emulators.iter_mut() {
		// what follows is this change being taken up, not another
		let emulator = emulator.bypass_change_detection();
		for change in feed.bypass_change_detection().drain(..) {
			let effects = match change {
				TerminalChange::Output(bytes) => emulator.read(&bytes),
				TerminalChange::Replayed(bytes) => {
					emulator.replay(&bytes);
					continue;
				}
				TerminalChange::Resized(size) => {
					emulator.resize(size);
					continue;
				}
			};
			if !effects.reply.is_empty() {
				commands.trigger(TerminalReply {
					entity,
					bytes: effects.reply.into(),
				});
			}
			for content in effects.clipboard {
				commands.trigger(TerminalClipboardWrite { entity, content });
			}
		}
		if emulator.project(entity, screen.bypass_change_detection()) {
			screen.set_changed();
		}
	}
}

#[cfg(all(test, feature = "json"))]
mod tests {
	use super::super::super::*;
	use super::*;
	use serde::Deserialize;

	/// A program's recorded output in the asciicast format, `o` its bytes,
	/// `r` a size applied and `m` a moment its screen was captured.
	struct Recording {
		size: PtySize,
		events: Vec<(char, String)>,
		screens: Vec<RecordedScreen>,
	}

	/// What another terminal, tmux, showed at one moment of a [`Recording`].
	#[derive(Deserialize)]
	struct RecordedScreen {
		name: String,
		cursor: UVec2,
		alternate_screen: bool,
		app_cursor: bool,
		mouse: bool,
		sgr_mouse: bool,
		/// Each row's text and the sequences styling it.
		rows: Vec<String>,
	}

	impl Recording {
		/// A shell's prompt, a progress bar, long output, an editor resized
		/// while open, and the prompt again with its lines rewrapped.
		fn shell() -> Self {
			Self::parse(
				include_str!("fixtures/shell.cast"),
				include_str!("fixtures/shell.screens.json"),
			)
		}

		fn nano() -> Self {
			Self::parse(
				include_str!("fixtures/nano.cast"),
				include_str!("fixtures/nano.screens.json"),
			)
		}

		fn less() -> Self {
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

		/// Feeds an emulator every event, its bytes in chunks of `chunk`,
		/// comparing it with each captured screen, and answers with its
		/// replies.
		fn compare(
			&self,
			chunk: usize,
			change: fn(Bytes) -> TerminalChange,
		) -> Vec<Bytes> {
			let mut world = TerminalEmulatorPlugin::world();
			let replies = Store::new(Vec::new());
			let entity = world
				.spawn(TerminalEmulator::new(self.size))
				.observe_any(move |reply: On<TerminalReply>| {
					replies.push(reply.bytes.clone());
				})
				.id();
			let mut screens = self.screens.iter();
			for (kind, data) in &self.events {
				let mut emulator = world.entity_mut(entity);
				let mut feed = emulator.get_mut::<TerminalFeed>().unwrap();
				match kind {
					'o' => feed.extend(
						data.as_bytes()
							.chunks(chunk)
							.map(Bytes::copy_from_slice)
							.map(change),
					),
					'r' => {
						let (width, height) = data.split_once('x').unwrap();
						feed.push_back(TerminalChange::Resized(
							PtySize::new(
								width.parse().unwrap(),
								height.parse().unwrap(),
							)
							.unwrap(),
						));
					}
					'm' => {
						world.update_local();
						let screen = screens.next().unwrap();
						screen.name.as_str().xpect_eq(data.as_str());
						screen.compare(
							world.get::<TerminalScreen>(entity).unwrap(),
						);
					}
					_ => unreachable!(),
				}
			}
			screens.next().is_none().xpect_true();
			replies.get()
		}
	}

	impl RecordedScreen {
		fn compare(&self, screen: &TerminalScreen) {
			let size = screen.cells.size();
			// its rows, each drawn at its place on a terminal of its own
			let mut captured = TerminalEmulator::new(
				PtySize::new(size.x as u16, size.y as u16).unwrap(),
			);
			for (i, row) in self.rows.iter().enumerate() {
				captured.replay(
					format!("\x1b[{};1H\x1b[0m{row}", i + 1).as_bytes(),
				);
			}
			let captured = captured.rows(Entity::PLACEHOLDER, 0..size.y as i32);
			let view = |buffer: &Buffer| {
				CharcellView::from_cells(
					buffer.cells(),
					size.x as usize,
					size.y as usize,
				)
			};
			let delta = view(&captured).diff(&view(&screen.cells));
			(self.name.as_str(), delta)
				.xpect_eq((self.name.as_str(), CharcellDelta::default()));
			// a cursor past the last column is held at it
			let cursor = self.cursor.min(size - UVec2::ONE);
			screen
				.cursor
				.map(|cursor| cursor.position)
				.xpect_eq(Some(cursor));
			for (mode, shown) in [
				(TerminalModes::ALTERNATE_SCREEN, self.alternate_screen),
				(TerminalModes::SS3_ARROWS, self.app_cursor),
				(TerminalModes::MOUSE, self.mouse),
				(TerminalModes::SGR_MOUSE, self.sgr_mouse),
			] {
				(mode, screen.modes.intersects(mode)).xpect_eq((mode, shown));
			}
		}
	}

	#[beet_core::test]
	fn shows_what_another_terminal_shows() {
		for recording in
			[Recording::shell(), Recording::nano(), Recording::less()]
		{
			recording.compare(usize::MAX, TerminalChange::Output);
		}
	}

	/// However its bytes are split, a recording leaves the same screens and
	/// is answered the same, and replayed it is answered nothing.
	#[beet_core::test]
	fn a_recording_replays_from_fragments() {
		let shell = Recording::shell();
		let whole = shell.compare(usize::MAX, TerminalChange::Output).concat();
		// one reply to each query of the editor's, in the order asked: the
		// cursor's place twice, the terminal's version, its two colors and
		// whether the cursor blinks. What it asks of a keyboard mode the
		// terminal has none of, `CSI ? 4 m`, is left unanswered
		String::from_utf8(whole.clone()).unwrap().xpect_eq(
			[
				"\x1b[2;2R",
				"\x1b[3;1R",
				"\x1b[>0;2600;1c",
				"\x1b]10;rgb:e5e5/e5e5/e5e5\x07",
				"\x1b]11;rgb:0000/0000/0000\x07",
				"\x1b[?12;2$y",
			]
			.concat(),
		);
		shell
			.compare(1, TerminalChange::Output)
			.concat()
			.xpect_eq(whole);
		shell.compare(7, TerminalChange::Replayed).xpect_empty();
	}

	#[beet_core::test]
	fn a_query_is_answered_once_and_only_live() {
		let mut world = TerminalEmulatorPlugin::world();
		let replies = Store::new(Vec::new());
		let query = "beets\x1b[6n";
		let entity = world
			.spawn((
				TerminalEmulator::default(),
				TerminalFeed::default()
					.with_change(TerminalChange::replayed(query))
					.with_change(TerminalChange::output(query)),
			))
			.observe_any(move |reply: On<TerminalReply>| {
				replies.push((reply.entity, reply.bytes.clone()));
			})
			.id();
		world.update_local();
		world.update_local();
		replies
			.get()
			.xpect_eq(vec![(entity, Bytes::from_static(b"\x1b[1;11R"))]);
	}

	/// A screen is changed only by what shows on it.
	#[beet_core::test]
	fn an_unseen_change_leaves_the_screen() {
		#[derive(Default, Resource)]
		struct ScreenChanges(usize);
		let mut app = App::new();
		app.add_plugins(TerminalEmulatorPlugin)
			.init_resource::<ScreenChanges>()
			.add_systems(
				Last,
				|screens: Query<(), Changed<TerminalScreen>>,
				 mut changes: ResMut<ScreenChanges>| {
					changes.0 += screens.iter().count();
				},
			);
		let entity = app.world_mut().spawn(TerminalEmulator::default()).id();
		let mut changes_after = |bytes: &'static str| {
			app.world_mut()
				.get_mut::<TerminalFeed>(entity)
				.unwrap()
				.push_back(TerminalChange::output(bytes));
			app.update();
			let changes = app.world().resource::<ScreenChanges>().0;
			// a screen left alone stays unchanged
			app.update();
			app.world().resource::<ScreenChanges>().0.xpect_eq(changes);
			changes
		};
		changes_after("beets").xpect_eq(1);
		// a style with nothing drawn in it, and a query
		changes_after("\x1b[1m\x1b[6n").xpect_eq(1);
		changes_after("\x1b[0m\rbeets").xpect_eq(1);
		changes_after("!").xpect_eq(2);
	}

	#[beet_core::test]
	fn copies_only_where_allowed() {
		let copied = |emulator: TerminalEmulator| {
			let mut world = TerminalEmulatorPlugin::world();
			let copies = Store::new(Vec::new());
			world
				.spawn((
					emulator,
					// `beets`, then a read of what the user copied
					TerminalFeed::default().with_change(
						TerminalChange::output(
							"\x1b]52;c;YmVldHM=\x07\x1b]52;c;?\x07",
						),
					),
				))
				.observe_any(move |copy: On<TerminalClipboardWrite>| {
					copies.push(copy.content.to_string());
				})
				.observe_any(|_: On<TerminalReply>| unreachable!());
			world.update_local();
			copies.get()
		};
		copied(TerminalEmulator::default()).xpect_empty();
		copied(TerminalEmulator::default().with_clipboard_writes())
			.xpect_eq(vec!["beets".to_string()]);
	}
}
