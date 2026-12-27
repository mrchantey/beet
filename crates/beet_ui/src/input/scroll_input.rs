//! Scrolling every surface Beet paints, by its wheel and by intent, like a
//! browser.
use crate::prelude::*;
use crate::render::layout::CharcellQuery;
use crate::render::layout::CharcellTree;
use crate::render::layout::scrollable_extent;
use crate::style::Length;
use beet_core::prelude::*;
use bevy::ecs::system::SystemParam;
// bevy's same-named ui types arrive through `beet_core::prelude` under
// `bevy_default`
use crate::prelude::Pointer;
use crate::prelude::ScrollPosition;
use bevy::input::mouse::MouseScrollUnit;
use bevy::input::mouse::MouseWheel;
use bevy::math::IVec2;
use bevy::math::Vec2;

/// Lines of text a step scrolls.
const STEP_LINES: i32 = 1;
/// Lines of text a page scrolls.
const PAGE_LINES: i32 = 10;

/// Declares each scrolling intent, the [`KeyScroll`] it asks for and the key
/// meaning it.
macro_rules! scroll_intents {
	($($(#[$meta:meta])* $intent:ident, $name:literal, $scroll:expr, $key:literal;)*) => {
		$(crate::intent!($(#[$meta])* $intent, $name);)*

		impl KeyScroll {
			/// The scroll `edge` asks for, `None` where its intent is none.
			fn of(edge: &IntentEdge) -> Option<Self> {
				$(if edge.is::<$intent>() { return Some($scroll); })*
				None
			}
		}

		/// Installs the scrolling intents and the keys meaning each on a page.
		pub(super) fn install_scroll_intents(app: &mut App) {
			$(app.install_types::<$intent>();)*
			KeyBindings::declare(
				app.world_mut(),
				Rule::new()$(.with_value($intent, ControlBinding::new($key)))*,
			);
		}
	};
}

/// How far an intent scrolls.
#[derive(Debug, Clone, Copy)]
enum KeyScroll {
	/// This many lines each way.
	Lines(i32, i32),
	/// To an end, one of [`ScrollPosition`]'s.
	End(i32),
}

scroll_intents! {
	/// Scrolls up a line.
	ScrollUp, "scroll-up", KeyScroll::Lines(0, -STEP_LINES), "ArrowUp";
	/// Scrolls down a line.
	ScrollDown, "scroll-down", KeyScroll::Lines(0, STEP_LINES), "ArrowDown";
	/// Scrolls left a column.
	ScrollLeft, "scroll-left", KeyScroll::Lines(-STEP_LINES, 0), "ArrowLeft";
	/// Scrolls right a column.
	ScrollRight, "scroll-right", KeyScroll::Lines(STEP_LINES, 0), "ArrowRight";
	/// Scrolls up a page.
	ScrollPageUp, "scroll-page-up", KeyScroll::Lines(0, -PAGE_LINES), "PageUp";
	/// Scrolls down a page.
	ScrollPageDown, "scroll-page-down", KeyScroll::Lines(0, PAGE_LINES), "PageDown";
	/// Scrolls to the top.
	ScrollToTop, "scroll-to-top", KeyScroll::End(ScrollPosition::START), "Home";
	/// Scrolls to the bottom.
	ScrollToBottom, "scroll-to-bottom", KeyScroll::End(ScrollPosition::END), "End";
}

/// Observer: a scrolling intent scrolls its claimant's surface.
pub(super) fn scroll_by_intent(
	ev: On<IntentEdge>,
	surfaces: SurfaceQuery,
	mut scroller: SurfaceScroller,
) {
	if ev.pressed
		&& let Some(scroll) = KeyScroll::of(&ev)
		&& let Some(surface) = surfaces.surface_of(ev.entity)
		&& let Some(line) = scroller.line(surface)
	{
		let delta = match scroll {
			KeyScroll::Lines(x, y) => IVec2::new(x, y) * line,
			KeyScroll::End(end) => IVec2::new(0, end),
		};
		scroller.scroll(surface, delta);
	}
}

/// System: scrolls each surface by its wheel.
///
/// A wheel that says its pixels, a trackpad's, moves by them exactly, the
/// fraction of a unit carried to its next.
pub(crate) fn scroll_input(
	mut wheel: MessageReader<MouseWheel>,
	entities: Query<Entity>,
	mut scroller: SurfaceScroller,
	// the fraction of a unit each surface's wheel is owed
	mut owed: Local<HashMap<Entity, Vec2>>,
) {
	owed.retain(|surface, _| entities.contains(*surface));
	// this frame's scroll of each surface in its units
	let mut deltas = HashMap::<Entity, IVec2>::default();
	for ev in wheel.read() {
		let Some(surface) = scroller.contexts.get(ev.window) else {
			continue;
		};
		let units = match ev.unit {
			MouseScrollUnit::Line => {
				surface.line() * ScrollPosition::NOTCH_LINES as f32
			}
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
	for (surface, delta) in deltas {
		scroller.scroll(surface, delta);
	}
}

/// Scrolls a surface as a browser does, by its wheel or an intent alike.
#[derive(SystemParam)]
pub(crate) struct SurfaceScroller<'w, 's> {
	pointers: Query<'w, 's, &'static Pointer>,
	focused: Query<'w, 's, Entity, With<Focus>>,
	surfaces: SurfaceQuery<'w, 's>,
	// the ancestor walk (crossing `Portal` transclusion) that resolves which
	// container a hovered/focused element scrolls.
	render_tree: RenderTreeQuery<'w, 's>,
	// the page scrollport fallback, the first scrollable node of the flow.
	tree: CharcellTree<'w, 's>,
	contexts: SurfaceContexts<'w, 's>,
	// `CharcellQuery` (p0) reads `ScrollPosition`, so it can't coexist with the
	// `&mut ScrollPosition` writer (p1) outside a `ParamSet`.
	params: ParamSet<
		'w,
		's,
		(
			CharcellQuery<'w, 's>,
			Query<'w, 's, &'static mut ScrollPosition>,
		),
	>,
}

impl SurfaceScroller<'_, '_> {
	/// The units a column and a line of `surface`'s text take, a terminal's
	/// cell or a panel's glyph.
	fn line(&self, surface: Entity) -> Option<IVec2> {
		self.contexts
			.get(surface)
			.map(|surface| surface.line().as_ivec2())
	}

	/// Scrolls `surface` by `delta` of its units.
	///
	/// The container scrolled is, as in the DOM:
	/// 1. the nearest scrollable ancestor of the hovered element (a wheel sets
	///    its own hover the same frame, so a wheel always lands here),
	/// 2. else the nearest scrollable ancestor of the focused element (so the
	///    keyboard scrolls the focused scrollable with nothing under the
	///    pointer),
	/// 3. else the outermost scroll container of the surface's tree (the page
	///    scrollport), so a key scrolls the document by default.
	///
	/// One that cannot move the way `delta` goes is passed over, so a wheel
	/// falls through a pinned inner container to the scrollport beneath it.
	fn scroll(&mut self, surface: Entity, delta: IVec2) {
		if delta == IVec2::ZERO {
			return;
		}
		// the surface's own context, so the box model resolves the same way
		// layout did and the scrollable extent matches the geometry.
		let Some(surface_cx) = self.contexts.get(surface) else {
			return;
		};
		let container = {
			let charcell = self.params.p0();
			// whether `entity` is a scroll container that can move on the delta axis.
			let can_scroll = |entity: Entity| {
				scrollable_extent(entity, &charcell, surface_cx).is_some_and(
					|max| {
						(delta.y != 0 && max.y > 0)
							|| (delta.x != 0 && max.x > 0)
					},
				)
			};
			let scrollable_ancestor = |start: Entity| {
				self.render_tree
					.iter_ancestors_inclusive(start)
					.find(|entity| can_scroll(*entity))
			};
			self.pointers
				.get(surface)
				.ok()
				.and_then(|pointer| pointer.hover)
				.and_then(scrollable_ancestor)
				.or_else(|| {
					self.focused
						.iter()
						.find(|entity| self.surfaces.matches(*entity, surface))
						.and_then(scrollable_ancestor)
				})
				.or_else(|| {
					self.tree
						.pre_order(surface)
						.into_iter()
						.find(|entity| can_scroll(*entity))
				})
		};
		let Some(container) = container else { return };
		if let Ok(mut scroll) = self.params.p1().get_mut(container) {
			// the clamp_scroll_positions system settles this into range next frame.
			// saturating so the end sentinels can't overflow.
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

impl SurfaceContext {
	/// The units a column and a line of the page's text take, the step a scroll
	/// moves by.
	fn line(&self) -> Vec2 {
		self.text
			.cell(self.text.scale(Length::Rem(1.), &self.metrics))
			.as_vec2()
	}
}
