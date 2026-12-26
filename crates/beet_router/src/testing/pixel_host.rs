//! [`PixelHost`]: an entry booted onto a surface of pixels and driven with the
//! messages a window writes.
use super::*;
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_ui::prelude::*;
use bevy::input::ButtonState;
use bevy::input::keyboard::Key;
use bevy::input::keyboard::KeyboardInput;
use bevy::input::mouse::MouseButton;
use bevy::input::mouse::MouseButtonInput;
use bevy::math::IRect;
use bevy::math::IVec2;
use bevy::window::CursorMoved;

/// A booted page of pixels: an entry built into a router root ([`EntryHost`]),
/// a page host over a [`PixelBuffer`] and an in-world navigator, driven by the
/// input messages a window writes, so the page a `--server=window` boot shows
/// runs with no window, display or gpu.
///
/// Its text is read from what was painted, the runs of glyphs in the frame's
/// [`DisplayList`], so what is scrolled or clipped away is not shown.
#[derive(Deref, DerefMut)]
pub struct PixelHost {
	#[deref]
	entry: EntryHost,
	/// The viewport in css px.
	size: UVec2,
}

/// A run of text as it was painted.
#[derive(Debug, Clone)]
struct TextRun {
	text: String,
	/// Its rectangle on the surface, a cell of its face for each character.
	rect: IRect,
	color: Rgba8,
}

impl TextRun {
	/// The width of one character.
	fn cell(&self) -> i32 {
		self.rect.width() / (self.text.chars().count().max(1) as i32)
	}
}

/// The runs that share a line, left to right, and the text they read as.
struct TextLine {
	runs: Vec<TextRun>,
	text: String,
	/// The position each character of `text` is painted at.
	positions: Vec<(usize, IVec2)>,
}

impl PixelHost {
	/// The device pixels to the css px, not one so no case passes by reading
	/// one as the other.
	const SCALE: f32 = 2.;

	/// Boot the entry at `entry` within `store` on a `size` css px viewport.
	pub async fn boot(store: BlobStore, entry: &str, size: UVec2) -> Self {
		let mut entry =
			EntryHost::load(store, entry, "window", |app: &mut App| {
				app.install_types::<(
					PixelPlugin,
					RealtimeParsePlugin,
					DocumentUiPlugin,
					SurfaceInputPlugin,
				)>();
			})
			.await;
		entry.open((
			PageHost::bundle(PixelBuffer::new(
				(size.as_vec2() * Self::SCALE).as_uvec2(),
				PixelFormat::Bgra8888,
			)),
			PixelBuffer::metrics(Self::SCALE),
		));
		Self { entry, size }
	}

	/// The last frame painted.
	pub fn buffer(&self) -> &PixelBuffer {
		self.app.world().get::<PixelBuffer>(self.host).unwrap()
	}

	/// The painted text, a line per line, runs apart by the spaces between
	/// them.
	pub fn frame(&self) -> String {
		self.lines()
			.into_iter()
			.map(|line| line.text)
			.collect::<Vec<_>>()
			.join("\n")
	}

	/// Every run of text painted within its clip, in paint order.
	fn runs(&self) -> Vec<TextRun> {
		self.buffer()
			.painted()
			.into_iter()
			.flat_map(DisplayList::items)
			.flat_map(|(_, paints)| paints)
			.filter_map(|paint| match &paint.primitive {
				Primitive::Glyphs { text, color, .. } => Some(TextRun {
					text: text.replace('\u{a0}', " "),
					rect: paint.primitive.bounds(),
					color: *color,
				}),
				_ => None,
			})
			.collect()
	}

	/// The painted lines, top to bottom.
	fn lines(&self) -> Vec<TextLine> {
		let mut runs = self.runs();
		runs.sort_by_key(|run| (run.rect.min.y, run.rect.min.x));
		let mut lines = Vec::<Vec<TextRun>>::new();
		for run in runs {
			match lines.last_mut() {
				Some(line) if line[0].rect.min.y == run.rect.min.y => {
					line.push(run)
				}
				_ => lines.push(vec![run]),
			}
		}
		lines
			.into_iter()
			.map(|runs| {
				let mut text = String::new();
				let mut positions = Vec::new();
				let mut end = 0;
				for run in &runs {
					let gap = (run.rect.min.x - end).max(0) / run.cell().max(1);
					text.extend(core::iter::repeat_n(' ', gap as usize));
					for (column, glyph) in run.text.chars().enumerate() {
						let position = run.rect.min
							+ IVec2::new(column as i32 * run.cell(), 0);
						positions.push((text.len(), position));
						text.push(glyph);
					}
					end = run.rect.max.x;
				}
				TextLine {
					runs,
					text,
					positions,
				}
			})
			.collect()
	}

	/// Every occurrence of `text`: the run its first character is in, and the
	/// middle of that character.
	fn occurrences(&self, text: &str) -> Vec<(TextRun, IVec2)> {
		self.lines()
			.into_iter()
			.flat_map(|line| {
				line.text
					.match_indices(text)
					.filter_map(|(index, _)| {
						let position = line
							.positions
							.iter()
							.find(|(start, _)| *start == index)?
							.1;
						let run = line.runs.iter().find(|run| {
							run.rect.min.x <= position.x
								&& position.x < run.rect.max.x
						})?;
						let middle =
							IVec2::new(run.cell(), run.rect.height()) / 2;
						Some((run.clone(), position + middle))
					})
					.collect::<Vec<_>>()
			})
			.collect()
	}

	/// The `nth` (0-based) occurrence of `text`, stepping frames until it
	/// paints.
	fn occurrence(&mut self, text: &str, nth: usize) -> (TextRun, IVec2) {
		for _ in 0..EntryHost::MAX_FRAMES {
			if let Some(found) = self.occurrences(text).get(nth) {
				return found.clone();
			}
			self.app.update();
		}
		panic!(
			"text {text:?} is painted fewer than {} times in frame:\n{}",
			nth + 1,
			self.frame()
		);
	}

	/// Click `point`, in device pixels.
	pub fn click(&mut self, point: IVec2) {
		let window = self.host;
		self.app.world_mut().write_message(CursorMoved {
			window,
			position: point.as_vec2() / Self::SCALE,
			delta: None,
		});
		for state in [ButtonState::Pressed, ButtonState::Released] {
			self.app.world_mut().write_message(MouseButtonInput {
				button: MouseButton::Left,
				state,
				window,
			});
			self.app.update();
		}
	}

	/// Click the last occurrence of `text`.
	fn click_last(&mut self, text: &str) {
		let count = self.occurrences(text).len();
		let (_, point) = self.occurrence(text, count.saturating_sub(1));
		self.click(point);
	}

	/// Press and release `key`, which types `text`.
	fn key(&mut self, key_code: KeyCode, logical_key: Key, text: Option<&str>) {
		let window = self.host;
		for state in [ButtonState::Pressed, ButtonState::Released] {
			self.app.world_mut().write_message(KeyboardInput {
				key_code,
				logical_key: logical_key.clone(),
				state,
				text: text.map(Into::into),
				repeat: false,
				window,
			});
		}
	}

	/// The border of each form control a person types into or opens, a
	/// slider's track and a checkbox having none to type in.
	fn controls(&mut self) -> Vec<IRect> {
		let bordered = self
			.buffer()
			.painted()
			.into_iter()
			.flat_map(DisplayList::items)
			.filter_map(|(entity, paints)| {
				paints
					.iter()
					.any(|paint| {
						matches!(paint.primitive, Primitive::Ring { .. })
					})
					.then(|| (*entity, paints[0].primitive.bounds()))
			})
			.collect::<Vec<_>>();
		self.app
			.world_mut()
			.run_system_once_with(
				|bordered: In<Vec<(Entity, IRect)>>, elements: ElementQuery| {
					bordered
						.iter()
						.filter(|(entity, _)| {
							elements.get(*entity).is_ok_and(|element| {
								matches!(
									element.tag(),
									"input" | "textarea" | "select"
								) && element.checkbox().is_none()
							})
						})
						.map(|(_, rect)| *rect)
						.collect::<Vec<_>>()
				},
				bordered,
			)
			.unwrap()
	}

	/// Advance frames until one passes `done`, else fail naming `waiting`.
	async fn step_until_frame(
		&mut self,
		waiting: &str,
		mut done: impl FnMut(&str) -> bool,
	) {
		for _ in 0..EntryHost::MAX_FRAMES {
			AsyncRunner::step(&mut self.app).await;
			if done(&self.frame()) {
				return;
			}
		}
		panic!("{waiting}, frame:\n{}", self.frame());
	}
}

impl SurfaceHost for PixelHost {
	type Focus = Entity;
	const KIND: SurfaceKind = SurfaceKind::Pixels;

	async fn goto(&mut self, path: &str) { self.entry.goto(path).await }

	async fn reload(&mut self) {
		let location = self.current_url();
		*self = Self::boot(
			self.store.clone(),
			self.entry.entry().as_str(),
			self.size,
		)
		.await;
		if location.path_and_query() != "/" {
			self.goto(&location.path_and_query()).await;
		}
	}

	async fn back(&mut self) { self.entry.back().await }

	async fn location(&mut self) -> String { self.entry.location() }

	async fn click_text(&mut self, text: &str) {
		let (_, point) = self.occurrence(text, 0);
		self.click(point);
		self.settle(4);
	}

	async fn activate(&mut self, text: &str) { self.entry.activate(text) }

	async fn click_link(&mut self, text: &str) {
		if !self.entry.click_link(text).await {
			panic!("no link reads {text:?} in frame:\n{}", self.frame());
		}
	}

	async fn click_control(&mut self, value: &str) {
		for _ in 0..EntryHost::MAX_FRAMES {
			let controls = self.controls();
			let held =
				self.occurrences(value).into_iter().find(|(_, point)| {
					controls.iter().any(|rect| rect.contains(*point))
				});
			if let Some((_, point)) = held {
				self.click(point);
				self.settle(4);
				return;
			}
			AsyncRunner::step(&mut self.app).await;
		}
		panic!("no control holds {value:?} in frame:\n{}", self.frame());
	}

	async fn click_control_of(&mut self, label: &str, nth: usize) {
		let (run, point) = self.occurrence(label, nth);
		// the first control below the label, at or right of its start
		let rect = self
			.controls()
			.into_iter()
			.filter(|rect| rect.min.y >= point.y && rect.max.x > run.rect.min.x)
			.min_by_key(|rect| (rect.min.y, rect.min.x))
			.unwrap_or_else(|| {
				panic!(
					"no control below occurrence {nth} of {label:?} in \
					 frame:\n{}",
					self.frame()
				)
			});
		self.click(rect.center());
		self.settle(4);
	}

	async fn choose(&mut self, current: &str, option: &str) {
		self.click_last(&format!("{current} \u{25be}"));
		self.settle(8);
		self.click_last(option);
		self.settle(8);
	}

	async fn choose_of(&mut self, label: &str, option: &str) {
		self.click_control_of(label, 0).await;
		self.type_text(option).await;
		self.press(Key::Enter).await;
	}

	async fn set_color(&mut self, current: &str, next: &str) {
		// the hex text field beside the swatch, its caret at the end
		self.click_control(current).await;
		for _ in current.chars() {
			self.press(Key::Backspace).await;
		}
		self.type_text(next).await;
		// the field writes as its focus leaves
		self.press(Key::Tab).await;
	}

	async fn type_text(&mut self, text: &str) {
		for glyph in text.chars() {
			let text = glyph.to_string();
			// a window names the physical key, which typing never reads
			self.key(
				KeyCode::Unidentified(
					bevy::input::keyboard::NativeKeyCode::Unidentified,
				),
				Key::Character(text.as_str().into()),
				Some(&text),
			);
		}
		self.settle(8);
	}

	async fn press(&mut self, key: Key) {
		let key_code = match &key {
			Key::Enter => KeyCode::Enter,
			Key::Tab => KeyCode::Tab,
			Key::Escape => KeyCode::Escape,
			Key::Backspace => KeyCode::Backspace,
			Key::End => KeyCode::End,
			Key::Home => KeyCode::Home,
			Key::ArrowUp => KeyCode::ArrowUp,
			Key::ArrowDown => KeyCode::ArrowDown,
			Key::Character(text) => {
				let text = text.to_string();
				return self.type_text(&text).await;
			}
			other => panic!("no key code for {other:?}"),
		};
		self.key(key_code, key, None);
		self.settle(8);
	}

	async fn wait_for_count(&mut self, text: &str, count: usize) {
		self.step_until_frame(
			&format!("the frame never showed {text:?} {count} times"),
			|frame| frame.matches(text).count() >= count,
		)
		.await;
	}

	async fn wait_for_in_order(&mut self, texts: &[&str]) {
		self.step_until_frame(
			&format!("the frame never showed {texts:?} in order"),
			|frame| shows_in_order(frame, texts),
		)
		.await;
	}

	async fn wait_for_absence(&mut self, text: &str) {
		self.step_until_frame(
			&format!("the frame kept showing {text:?}"),
			|frame| !frame.contains(text),
		)
		.await;
	}

	async fn count_text(&mut self, text: &str) -> usize {
		self.frame().matches(text).count()
	}

	async fn color_of(&mut self, text: &str) -> Option<Color> {
		let [red, green, blue, alpha] = self.occurrence(text, 0).0.color.0;
		Color::srgba_u8(red, green, blue, alpha).xsome()
	}

	async fn count_tag(&mut self, tag: &str) -> usize {
		self.entry.count_tag(tag)
	}

	async fn picture(&mut self, alt: &str) -> String { self.entry.picture(alt) }

	async fn wait_for_tags(&mut self, tag: &str, count: usize) {
		self.entry.wait_for_tags(tag, count).await
	}

	async fn focused(&mut self) -> Entity { self.entry.focused() }

	async fn stored(&self, path: &str) -> SeedDocument {
		ExampleStore::document(&self.store, path).await
	}

	async fn close(self) {}
}
