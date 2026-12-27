//! [`PixelHost`]: an entry booted onto a surface of pixels and driven with the
//! messages a window writes.
use super::*;
use crate::prelude::*;
use beet_core::prelude::*;
use beet_ui::prelude::*;
use bevy::input::ButtonState;
use bevy::input::keyboard::Key;
use bevy::input::keyboard::KeyboardInput;
use bevy::input::mouse::MouseButton;
use bevy::math::IRect;
use bevy::math::IVec2;
use bevy::math::URect;
use bevy::reflect::enums::DynamicEnum;

/// A booted page of pixels: an entry on a [`PixelBuffer`] ([`EntryHost`]), so
/// the page a `--server=window` boot shows runs with no window, display or gpu.
pub type PixelHost = EntryHost<PixelSurface>;

/// The surface of a [`PixelHost`], read as the text painted and driven with the
/// input messages a window writes.
///
/// Its text is the glyphs of the frame's [`DisplayList`] an element at a time as
/// a tab reads it, so what is scrolled or clipped away is not shown and a line
/// that wraps reads on.
pub struct PixelSurface;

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
			match primitive {
				Primitive::Glyphs { text, color, .. } => {
					let bounds = primitive.bounds();
					let count = text.chars().count().max(1) as i32;
					let size =
						IVec2::new(bounds.width() / count, bounds.height());
					for (column, ch) in text.chars().enumerate() {
						let min =
							bounds.min + IVec2::new(column as i32 * size.x, 0);
						let rect = IRect::from_corners(min, min + size);
						block.push(ch, rect, *color, clip);
					}
					block.lines.push(text.clone());
				}
				Primitive::Cells(sheet) => {
					for (y, row) in (0..).zip(sheet.rows()) {
						// a wide character once, over every column it takes
						let cells =
							(0..).zip(row).filter(|(_, cell)| cell.column == 0);
						for (x, cell) in cells.clone() {
							let end = x + cell.columns as u32;
							let rect = sheet.rect(URect::new(x, y, end, y + 1));
							block.push(cell.symbol, rect, cell.ink, clip);
						}
						block
							.lines
							.push(cells.map(|(_, cell)| cell.symbol).collect());
					}
				}
				_ => {}
			}
		}
		(!block.glyphs.is_empty()).then_some(block)
	}

	/// Add `ch`, painted over `rect` in `color`, where `clip` shows it.
	fn push(&mut self, ch: char, rect: IRect, color: Rgba8, clip: IRect) {
		if !ch.is_whitespace() && !clip.intersect(rect).is_empty() {
			self.text.push(ch);
			self.glyphs.push(PaintedGlyph { rect, color });
		}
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

impl PixelSurface {
	/// The device pixels to the css px, not one so no case passes by reading
	/// one as the other.
	const SCALE: f32 = 2.;
}

impl PixelHost {
	/// The last frame painted.
	fn buffer(&self) -> &PixelBuffer {
		self.app.world().get::<PixelBuffer>(self.host).unwrap()
	}

	/// What is painted once nothing is loading, every transition over.
	pub async fn picture(&mut self) -> Raster {
		self.settle_tasks().await;
		self.settle(60);
		let buffer = self.buffer();
		Raster::from_rgba(buffer.size(), &buffer.to_rgba()).unwrap()
	}

	/// The text of every element that painted some, in paint order.
	fn blocks(&self) -> Vec<TextBlock> {
		self.buffer()
			.display_list()
			.into_iter()
			.flat_map(DisplayList::items)
			.filter_map(|(_, paints)| {
				TextBlock::new(
					paints.iter().map(|paint| (&paint.primitive, paint.clip)),
				)
			})
			.collect()
	}

	/// Press and release `key`, which types `text`.
	fn key(&mut self, key_code: KeyCode, logical_key: Key, text: Option<&str>) {
		for state in [ButtonState::Pressed, ButtonState::Released] {
			self.key_edge(key_code, logical_key.clone(), state, text);
		}
	}

	/// One edge of `key`, which types `text`.
	fn key_edge(
		&mut self,
		key_code: KeyCode,
		logical_key: Key,
		state: ButtonState,
		text: Option<&str>,
	) {
		let window = self.host;
		self.app.world_mut().write_message(KeyboardInput {
			key_code,
			logical_key,
			state,
			text: text.map(Into::into),
			repeat: false,
			window,
		});
	}

	/// The border of each form control a person types into or opens, a
	/// slider's track and a checkbox having none to type in.
	fn controls(&mut self) -> Vec<IRect> {
		let bordered = self
			.buffer()
			.display_list()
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
}

impl PaintedSurface for PixelSurface {
	const KIND: SurfaceKind = SurfaceKind::Pixels;
	const FEATURE: &'static str = "window";

	fn plugin() -> impl Plugin { PixelSurfacePlugin }

	fn bundle(size: UVec2) -> impl Bundle {
		(
			PageHost::bundle(PixelBuffer::new(
				(size.as_vec2() * Self::SCALE).as_uvec2(),
				PixelFormat::Bgra8888,
			)),
			PixelBuffer::metrics(Self::SCALE),
			Keyboard,
		)
	}

	/// Each element's lines, in paint order.
	fn frame(host: &PixelHost) -> String {
		host.blocks()
			.into_iter()
			.flat_map(|block| block.lines)
			.collect::<Vec<_>>()
			.join("\n")
	}

	/// A line for each element, its spaces [dropped](TextBlock::squeeze).
	fn text(host: &PixelHost) -> String {
		host.blocks()
			.into_iter()
			.map(|block| block.text)
			.collect::<Vec<_>>()
			.join("\n")
	}

	fn needle(text: &str) -> String { TextBlock::squeeze(text) }

	fn points_of(host: &PixelHost, text: &str) -> Vec<IVec2> {
		let needle = Self::needle(text);
		host.blocks()
			.into_iter()
			.flat_map(|block| block.occurrences(&needle))
			.map(|glyph| glyph.rect.center())
			.collect()
	}

	fn control_holding(host: &mut PixelHost, value: &str) -> Option<IVec2> {
		let controls = host.controls();
		Self::points_of(host, value).into_iter().find(|point| {
			controls.iter().any(|control| control.contains(*point))
		})
	}

	fn control_below(host: &mut PixelHost, label: IVec2) -> Option<IVec2> {
		host.controls()
			.into_iter()
			.filter(|control| {
				control.min.y >= label.y && control.max.x > label.x
			})
			.min_by_key(|control| (control.min.y, control.min.x))
			.map(|control| control.center())
	}

	fn color_at(host: &PixelHost, point: IVec2) -> Option<Color> {
		host.blocks()
			.into_iter()
			.flat_map(|block| block.glyphs)
			.find(|glyph| glyph.rect.contains(point))
			.map(|glyph| glyph.color.into())
	}

	fn click(host: &mut PixelHost, point: IVec2) {
		let window = host.host;
		host.app
			.world_mut()
			.with_state::<PointerWriter, _>(|mut writer| {
				writer.moved(window, point.as_vec2() / Self::SCALE);
			});
		for state in [ButtonState::Pressed, ButtonState::Released] {
			host.app.world_mut().with_state::<PointerWriter, _>(
				|mut writer| {
					writer.button(window, MouseButton::Left, state);
				},
			);
			host.app.update();
		}
	}

	fn type_text(host: &mut PixelHost, text: &str) {
		for glyph in text.chars() {
			let text = glyph.to_string();
			// a window names the physical key, which typing never reads
			host.key(
				KeyCode::Unidentified(
					bevy::input::keyboard::NativeKeyCode::Unidentified,
				),
				Key::Character(text.as_str().into()),
				Some(&text),
			);
		}
	}

	fn press(host: &mut PixelHost, key: &Key) {
		host.key(Self::key_code(key), key.clone(), None);
	}

	fn chord(host: &mut PixelHost, held: &[Key], key: &Key) {
		let edges = held
			.iter()
			.chain([key])
			.map(|key| (Self::key_code(key), key.clone()))
			.collect::<Vec<_>>();
		for (key_code, key) in edges.iter().cloned() {
			host.key_edge(key_code, key, ButtonState::Pressed, None);
		}
		for (key_code, key) in edges.into_iter().rev() {
			host.key_edge(key_code, key, ButtonState::Released, None);
		}
	}
}

impl PixelSurface {
	/// The physical key a window names beside `key`.
	fn key_code(key: &Key) -> KeyCode {
		match key {
			Key::Enter => KeyCode::Enter,
			Key::Tab => KeyCode::Tab,
			Key::Escape => KeyCode::Escape,
			Key::Backspace => KeyCode::Backspace,
			Key::End => KeyCode::End,
			Key::Home => KeyCode::Home,
			Key::ArrowUp => KeyCode::ArrowUp,
			Key::ArrowDown => KeyCode::ArrowDown,
			Key::ArrowLeft => KeyCode::ArrowLeft,
			Key::ArrowRight => KeyCode::ArrowRight,
			Key::PageUp => KeyCode::PageUp,
			Key::PageDown => KeyCode::PageDown,
			Key::Shift => KeyCode::ShiftLeft,
			Key::Control => KeyCode::ControlLeft,
			Key::Alt => KeyCode::AltLeft,
			Key::Character(letter) => KeyCode::from_reflect(&DynamicEnum::new(
				format!("Key{}", letter.to_uppercase()),
				(),
			))
			.unwrap_or_else(|| panic!("no key code for {letter:?}")),
			other => panic!("no key code for {other:?}"),
		}
	}
}
