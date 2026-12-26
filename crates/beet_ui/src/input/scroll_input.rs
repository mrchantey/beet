//! Scrolling every surface Beet paints, by its wheel and its keys, like a
//! browser.
use crate::prelude::*;
use crate::render::layout::CharcellQuery;
use crate::render::layout::CharcellTree;
use crate::render::layout::scrollable_extent;
use crate::style::Length;
use beet_core::prelude::*;
// bevy's same-named ui types arrive through `beet_core::prelude` under
// `bevy_default`
use crate::prelude::Pointer;
use crate::prelude::ScrollPosition;
use bevy::input::ButtonState;
use bevy::input::keyboard::KeyCode;
use bevy::input::keyboard::KeyboardInput;
use bevy::input::mouse::MouseScrollUnit;
use bevy::input::mouse::MouseWheel;
use bevy::math::IVec2;
use bevy::math::Vec2;

/// Lines of text a wheel's notch scrolls.
const WHEEL_SCROLL_LINES: f32 = 3.;
/// Lines of text an arrow key scrolls.
const KEY_SCROLL_LINES: i32 = 1;
/// Lines of text a page key scrolls.
const PAGE_SCROLL_LINES: i32 = 10;

/// ECS system: scroll on wheel and on the keyboard
/// (arrows/PageUp/PageDown/Home/End), like a browser.
///
/// The target container is resolved in priority order, mirroring the DOM:
/// 1. the nearest scrollable ancestor of the hovered element (a wheel sets its
///    own hover the same frame, so a wheel always lands here),
/// 2. else the nearest scrollable ancestor of the focused element (so the
///    keyboard scrolls the focused scrollable with nothing under the pointer),
/// 3. else the outermost scroll container of a buffer-root tree (the page
///    scrollport), so arrow/page keys scroll the document by default.
///
/// A focused text control keeps the horizontal arrows (see [`is_text_control`]):
/// they are caret keys while typing, so scrolling the page sideways under the
/// typist is not an option. A focused slider keeps every arrow and Home/End
/// ([`is_slider`]), which step it. Up/Down keep scrolling either way, so a long form
/// stays readable without leaving the field.
///
/// Steps are lines of the surface's text, a terminal's row or a panel's glyph
/// height, and a wheel that says its pixels, a trackpad's, moves by them exactly,
/// the fraction of a unit carried to its next.
pub(crate) fn scroll_input(
	mut wheel: MessageReader<MouseWheel>,
	mut keys: MessageReader<KeyboardInput>,
	pointers: Query<&Pointer>,
	focused: Query<Entity, With<Focus>>,
	// the focused element's tag, to leave a text field its own arrow keys.
	elements: ElementQuery,
	// the shared per-surface resolver, so the focused element consulted for a
	// key is the one on the key's own surface.
	surfaces: SurfaceQuery,
	// the ancestor walk (crossing `Portal` transclusion) that resolves which
	// container a hovered/focused element scrolls.
	render_tree: RenderTreeQuery,
	// the page scrollport fallback, the first scrollable node of the flow.
	tree: CharcellTree,
	contexts: SurfaceContexts,
	entities: Query<Entity>,
	// `CharcellQuery` (p0) reads `ScrollPosition`, so it can't coexist with the
	// `&mut ScrollPosition` writer (p1) outside a `ParamSet`.
	mut params: ParamSet<(CharcellQuery, Query<&mut ScrollPosition>)>,
	// the fraction of a unit each surface's wheel is owed
	mut owed: Local<HashMap<Entity, Vec2>>,
	// the surfaces whose alt is down, pressed frames before the key it modifies
	// at a window and beside it at a terminal
	mut alt_held: Local<HashSet<Entity>>,
) {
	owed.retain(|surface, _| entities.contains(*surface));
	alt_held.retain(|surface| entities.contains(*surface));
	// this frame's scroll per surface (window) in its units, so each session
	// scrolls only its own page.
	let mut deltas = HashMap::<Entity, IVec2>::default();
	for ev in wheel.read() {
		let Some(surface) = contexts.get(ev.window) else {
			continue;
		};
		let units = match ev.unit {
			MouseScrollUnit::Line => surface.line() * WHEEL_SCROLL_LINES,
			MouseScrollUnit::Pixel => surface.metrics.units_per_screen_px(),
		};
		// wheel y is positive up (content scrolls up), so the offset moves opposite;
		// wheel x is positive right (content scrolls right), so the offset follows it.
		let owed = owed.entry(ev.window).or_default();
		*owed += Vec2::new(ev.x, -ev.y) * units;
		let whole = owed.trunc();
		*owed -= whole;
		*deltas.entry(ev.window).or_default() += whole.as_ivec2();
	}
	// this frame's pressed keys by their surface, alt+arrows left to history
	// navigation (back/forward)
	let mut keys_by_surface = HashMap::<Entity, Vec<KeyCode>>::default();
	for key in keys.read() {
		let alt = matches!(key.key_code, KeyCode::AltLeft | KeyCode::AltRight);
		match key.state {
			ButtonState::Pressed if alt => {
				alt_held.insert(key.window);
			}
			ButtonState::Released if alt => {
				alt_held.remove(&key.window);
			}
			ButtonState::Pressed
				if !alt_held.contains(&key.window)
					|| !matches!(
						key.key_code,
						KeyCode::ArrowLeft | KeyCode::ArrowRight
					) =>
			{
				keys_by_surface
					.entry(key.window)
					.or_default()
					.push(key.key_code)
			}
			_ => {}
		}
	}
	for (surface, pressed) in &keys_by_surface {
		let Some(line) = contexts
			.get(*surface)
			.map(|surface| surface.line().as_ivec2())
		else {
			continue;
		};
		// this surface is being typed into: its horizontal arrows are the field's,
		// and a slider's every arrow and Home/End step it
		let typing = focused
			.iter()
			.filter(|entity| surfaces.matches(*entity, *surface))
			.any(|entity| is_text_control(entity, &elements));
		let sliding = focused
			.iter()
			.filter(|entity| surfaces.matches(*entity, *surface))
			.any(|entity| is_slider(entity, &elements));
		let delta = deltas.entry(*surface).or_default();
		for key in pressed {
			let mut step = IVec2::ZERO;
			match key {
				KeyCode::ArrowLeft | KeyCode::ArrowRight if typing => {}
				KeyCode::ArrowUp
				| KeyCode::ArrowDown
				| KeyCode::Home
				| KeyCode::End
					if sliding => {}
				KeyCode::ArrowDown => step.y += KEY_SCROLL_LINES * line.y,
				KeyCode::ArrowUp => step.y -= KEY_SCROLL_LINES * line.y,
				KeyCode::ArrowRight => step.x += KEY_SCROLL_LINES * line.x,
				KeyCode::ArrowLeft => step.x -= KEY_SCROLL_LINES * line.x,
				KeyCode::PageDown => step.y += PAGE_SCROLL_LINES * line.y,
				KeyCode::PageUp => step.y -= PAGE_SCROLL_LINES * line.y,
				// Home/End jump to the top/bottom; the clamp settles the huge offset.
				KeyCode::Home => delta.y = ScrollPosition::START,
				KeyCode::End => delta.y = ScrollPosition::END,
				_ => {}
			}
			*delta = delta.saturating_add(step);
		}
	}

	// resolve and apply the scroll for each surface independently.
	for (surface, delta) in deltas {
		if delta == IVec2::ZERO {
			continue;
		}
		// the surface's own context, so the box model resolves the
		// same way layout did and the scrollable-extent check matches the geometry.
		let Some(surface_cx) = contexts.get(surface) else {
			continue;
		};

		// resolve the container to scroll, in DOM priority order, scoped to this
		// surface, skipping any container that can't scroll on the delta's axis — so
		// the wheel falls through a pinned/zero-extent inner container to the real
		// scrollport beneath it, like a browser.
		let container = {
			let charcell = params.p0();
			// whether `entity` is a scroll container that can move on the delta axis.
			let can_scroll = |entity: Entity| {
				scrollable_extent(entity, &charcell, surface_cx).is_some_and(
					|max| {
						(delta.y != 0 && max.y > 0)
							|| (delta.x != 0 && max.x > 0)
					},
				)
			};
			// the nearest visual ancestor (self-inclusive) that can scroll the delta
			// axis, so a pinned/zero-extent inner container falls through.
			let scrollable_ancestor = |start: Entity| {
				render_tree
					.iter_ancestors_inclusive(start)
					.find(|entity| can_scroll(*entity))
			};
			pointers
				.get(surface)
				.ok()
				.and_then(|pointer| pointer.hover)
				.and_then(scrollable_ancestor)
				.or_else(|| {
					focused
						.iter()
						.find(|entity| surfaces.matches(*entity, surface))
						.and_then(scrollable_ancestor)
				})
				// the page scrollport: the outermost scrollable container reachable
				// from this surface's tree (first scrollable pre-order).
				.or_else(|| {
					tree.pre_order(surface)
						.into_iter()
						.find(|entity| can_scroll(*entity))
				})
		};
		let Some(container) = container else { continue };
		if let Ok(mut scroll) = params.p1().get_mut(container) {
			// the clamp_scroll_positions system settles this into range next frame.
			// saturating so the Home/End sentinel deltas can't overflow.
			let next = IVec2::new(
				scroll.offset.x.saturating_add(delta.x).max(0),
				scroll.offset.y.saturating_add(delta.y).max(0),
			);
			if next != scroll.offset {
				scroll.offset = next;
			}
		}
	}
}

/// Whether `entity` is a text control: an `<input>` other than a checkbox, a
/// `<textarea>`, or a table cell a person may type in. These are the elements whose keyboard *is* text entry, so the
/// horizontal arrows belong to their caret rather than to the page scroll.
fn is_text_control(entity: Entity, elements: &ElementQuery) -> bool {
	elements.get(entity).is_ok_and(|view| match view.tag() {
		"input" => view.attribute_string("type") != "checkbox",
		"textarea" => true,
		tag => {
			TableGrid::is_cell_tag(tag) && view.content_editable() == Some(true)
		}
	})
}

/// Whether `entity` is a slider, an `<input type="range">`, whose arrow and
/// Home/End keys step its value rather than scroll the page.
fn is_slider(entity: Entity, elements: &ElementQuery) -> bool {
	elements
		.get(entity)
		.is_ok_and(|view| RangeInput::of(&view).is_some())
}


impl SurfaceContext {
	/// The units a column and a line of the page's text take, the step a scroll
	/// moves by.
	fn line(&self) -> Vec2 {
		self.text
			.cell(self.text.scale(Length::Rem(1.), &self.metrics))
			.as_vec2()
	}
}
