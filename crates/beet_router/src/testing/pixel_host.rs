//! [`PixelHost`]: an entry booted onto a surface of pixels and driven with the
//! messages a window writes.
use super::*;
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_ui::exports::bevy_window::CursorMoved;
use beet_ui::prelude::*;
use bevy::input::ButtonState;
use bevy::input::keyboard::Key;
use bevy::input::keyboard::KeyboardInput;
use bevy::input::mouse::MouseButton;
use bevy::input::mouse::MouseButtonInput;
use bevy::math::IRect;
use bevy::math::IVec2;

/// A booted page of pixels: an entry built into a router root ([`EntryHost`]),
/// a page host over a [`PixelBuffer`] and an in-world navigator, driven by the
/// input messages a window writes, so the page a `--server=window` boot shows
/// runs with no window, display or gpu.
///
/// Its text is read from what was painted, the glyphs of the frame's
/// [`DisplayList`] an element at a time as a tab reads it, so what is scrolled
/// or clipped away is not shown and a line that wraps reads on.
#[derive(Deref, DerefMut)]
pub struct PixelHost {
	#[deref]
	entry: EntryHost,
	/// The viewport in css px.
	size: UVec2,
}

/// The text of one element as it was painted, its lines read on as one.
struct TextBlock {
	/// The text with its spaces [dropped](TextBlock::squeeze), a line having
	/// lost its own where it wrapped.
	text: String,
	/// The rectangle and color of each character of `text`.
	glyphs: Vec<PaintedGlyph>,
	/// Its lines, for a failure to print.
	lines: Vec<String>,
}

/// One character as it was painted.
#[derive(Debug, Clone, Copy)]
struct PaintedGlyph {
	rect: IRect,
	color: Rgba8,
}

impl TextBlock {
	/// The text `paints` set, each beside its clip, `None` where they set
	/// none.
	fn new<'a>(
		paints: impl Iterator<Item = (&'a Primitive, IRect)>,
	) -> Option<Self> {
		let mut block = Self {
			text: String::new(),
			glyphs: Vec::new(),
			lines: Vec::new(),
		};
		for (primitive, clip) in paints {
			let Primitive::Glyphs { text, color, .. } = primitive else {
				continue;
			};
			let bounds = primitive.bounds();
			let cell = bounds.width() / (text.chars().count().max(1) as i32);
			for (column, glyph) in text.chars().enumerate() {
				let min = bounds.min + IVec2::new(column as i32 * cell, 0);
				let rect = IRect::from_corners(
					min,
					min + IVec2::new(cell, bounds.height()),
				);
				if glyph.is_whitespace() || clip.intersect(rect).is_empty() {
					continue;
				}
				block.text.push(glyph);
				block.glyphs.push(PaintedGlyph {
					rect,
					color: *color,
				});
			}
			block.lines.push(text.clone());
		}
		(!block.glyphs.is_empty()).then_some(block)
	}

	/// `text` with its spaces dropped, as a block holds it.
	fn squeeze(text: &str) -> String {
		text.chars()
			.filter(|glyph| !glyph.is_whitespace())
			.collect()
	}

	/// The first character of each occurrence of the squeezed `text`.
	fn occurrences(&self, text: &str) -> Vec<PaintedGlyph> {
		self.text
			.match_indices(text)
			.map(|(index, _)| self.glyphs[self.text[..index].chars().count()])
			.collect()
	}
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

	/// The painted text, for a failure to print: each element's lines, in
	/// paint order.
	pub fn frame(&self) -> String {
		self.blocks()
			.into_iter()
			.flat_map(|block| block.lines)
			.collect::<Vec<_>>()
			.join("\n")
	}

	/// The painted text a needle is [squeezed](TextBlock::squeeze) to match,
	/// a line for each element.
	fn squeezed_frame(&self) -> String {
		self.blocks()
			.into_iter()
			.map(|block| block.text)
			.collect::<Vec<_>>()
			.join("\n")
	}

	/// The text of every element that painted some, in paint order.
	fn blocks(&self) -> Vec<TextBlock> {
		self.buffer()
			.painted()
			.into_iter()
			.flat_map(DisplayList::items)
			.filter_map(|(_, paints)| {
				TextBlock::new(
					paints.iter().map(|paint| (&paint.primitive, paint.clip)),
				)
			})
			.collect()
	}

	/// The first character of every occurrence of `text`.
	fn occurrences(&self, text: &str) -> Vec<PaintedGlyph> {
		let text = TextBlock::squeeze(text);
		self.blocks()
			.into_iter()
			.flat_map(|block| block.occurrences(&text))
			.collect()
	}

	/// The `nth` (0-based) occurrence of `text`, stepping frames until it
	/// paints.
	fn occurrence(&mut self, text: &str, nth: usize) -> PaintedGlyph {
		for _ in 0..EntryHost::MAX_FRAMES {
			if let Some(found) = self.occurrences(text).get(nth) {
				return *found;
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
		let glyph = self.occurrence(text, count.saturating_sub(1));
		self.click(glyph.rect.center());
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

	/// Advance frames until the [squeezed](Self::squeezed_frame) text of one
	/// passes `done`, else fail naming `waiting`.
	async fn step_until_frame(
		&mut self,
		waiting: &str,
		mut done: impl FnMut(&str) -> bool,
	) {
		for _ in 0..EntryHost::MAX_FRAMES {
			AsyncRunner::step(&mut self.app).await;
			if done(&self.squeezed_frame()) {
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
		let glyph = self.occurrence(text, 0);
		self.click(glyph.rect.center());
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
			let held = self
				.occurrences(value)
				.into_iter()
				.map(|glyph| glyph.rect.center())
				.find(|point| {
					controls.iter().any(|rect| rect.contains(*point))
				});
			if let Some(point) = held {
				self.click(point);
				self.settle(4);
				return;
			}
			AsyncRunner::step(&mut self.app).await;
		}
		panic!("no control holds {value:?} in frame:\n{}", self.frame());
	}

	async fn click_control_of(&mut self, label: &str, nth: usize) {
		let label_start = self.occurrence(label, nth).rect;
		// the first control below the label, at or right of its start
		let rect = self
			.controls()
			.into_iter()
			.filter(|rect| {
				rect.min.y >= label_start.center().y
					&& rect.max.x > label_start.min.x
			})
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
		let squeezed = TextBlock::squeeze(text);
		self.step_until_frame(
			&format!("the frame never showed {text:?} {count} times"),
			|frame| frame.matches(&squeezed).count() >= count,
		)
		.await;
	}

	async fn wait_for_in_order(&mut self, texts: &[&str]) {
		let squeezed = texts
			.iter()
			.map(|text| TextBlock::squeeze(text))
			.collect::<Vec<_>>();
		let squeezed = squeezed.iter().map(String::as_str).collect::<Vec<_>>();
		self.step_until_frame(
			&format!("the frame never showed {texts:?} in order"),
			|frame| shows_in_order(frame, &squeezed),
		)
		.await;
	}

	async fn wait_for_absence(&mut self, text: &str) {
		let squeezed = TextBlock::squeeze(text);
		self.step_until_frame(
			&format!("the frame kept showing {text:?}"),
			|frame| !frame.contains(&squeezed),
		)
		.await;
	}

	async fn count_text(&mut self, text: &str) -> usize {
		self.occurrences(text).len()
	}

	async fn color_of(&mut self, text: &str) -> Option<Color> {
		let [red, green, blue, alpha] = self.occurrence(text, 0).color.0;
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
