//! The pointer of every surface Beet paints: a window's cursor and buttons
//! resolved to the entity under them, fired as the renderer-agnostic
//! [`Pointer*`](PointerDown) events.
//!
//! A driver, the terminal's bridge, a window or a display's touch controller,
//! writes bevy's [`WindowEvent`] with the surface as its `window`
//! ([`PointerWriter`]), and nothing past it knows which it was. That stream
//! alone keeps a move and a press in the order they happened, so a press lands
//! where the pointer was when the button went down, however far it went on
//! before the frame. The position becomes the surface's own units
//! ([`SurfaceMetrics::units_at`]) and resolves through [`SurfaceHit`], the
//! scroll transform, clip and stacking order the paint applied, so a press
//! lands where the paint drew.
use crate::prelude::*;
use beet_core::prelude::*;
// bevy's same-named picking types arrive through `beet_core::prelude` under
// `bevy_default`
use crate::prelude::Pointer;
use crate::prelude::PointerOut;
use crate::prelude::PointerOver;
use bevy::ecs::system::SystemParam;
use bevy::input::ButtonState;
use bevy::input::mouse::MouseButton;
use bevy::input::mouse::MouseButtonInput;
use bevy::input::mouse::MouseWheel;
use bevy::math::IVec2;
use bevy::math::Vec2;
use bevy_window::CursorLeft;
use bevy_window::CursorMoved;
use bevy_window::WindowEvent;

/// How far in css px a pointer may stray from where it pressed and still
/// complete the press where it landed, as a hand on a mouse or a finger on
/// glass does: within a terminal's cell, a few pixels on a display.
const PRESS_SLOP_PX: f32 = 4.;

/// Writes what a surface's pointer did as a window does: each message in the
/// stream of its own kind, and in the [`WindowEvent`] keeping their order.
#[derive(SystemParam)]
pub struct PointerWriter<'w> {
	events: MessageWriter<'w, WindowEvent>,
	moves: MessageWriter<'w, CursorMoved>,
	buttons: MessageWriter<'w, MouseButtonInput>,
	wheels: MessageWriter<'w, MouseWheel>,
}

impl PointerWriter<'_> {
	/// The pointer of `surface` moved to `position`, in its logical pixels, a
	/// terminal's cells.
	pub fn moved(&mut self, surface: Entity, position: Vec2) -> &mut Self {
		let moved = CursorMoved {
			window: surface,
			position,
			delta: None,
		};
		self.events.write(moved.clone().into());
		self.moves.write(moved);
		self
	}

	/// The pointer of `surface` pressed or released `button`.
	pub fn button(
		&mut self,
		surface: Entity,
		button: MouseButton,
		state: ButtonState,
	) -> &mut Self {
		let button = MouseButtonInput {
			button,
			state,
			window: surface,
		};
		self.events.write(button.into());
		self.buttons.write(button);
		self
	}

	/// The pointer left `surface`, a finger lifted off its glass, so it is
	/// over nothing there.
	pub fn left(&mut self, surface: Entity) -> &mut Self {
		self.events.write(CursorLeft { window: surface }.into());
		self
	}

	/// The wheel turned over the surface `wheel` names.
	pub fn wheel(&mut self, wheel: MouseWheel) -> &mut Self {
		self.events.write(wheel.into());
		self.wheels.write(wheel);
		self
	}
}

/// One thing a surface's pointer did, told to the surface in the order it
/// happened, so what follows a press by position, a scrollbar's thumb or a
/// slider's, reads each where it was.
#[derive(Debug, Clone, EntityEvent)]
pub(crate) struct PointerChanged {
	/// The surface the pointer is on.
	#[event_target]
	pub surface: Entity,
	/// Where the pointer was, in the surface's units.
	pub position: IVec2,
	pub change: PointerChange,
}

impl PointerChanged {
	/// The `change` of a pointer at `position`, its surface deferred.
	fn new(
		position: IVec2,
		change: PointerChange,
	) -> impl FnOnce(Entity) -> Self {
		move |surface| Self {
			surface,
			position,
			change,
		}
	}
}

/// What a pointer did, see [`PointerChanged`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PointerChange {
	Moved,
	/// The primary button went down.
	Pressed,
	/// The primary button went up.
	Released,
}

/// The press a surface's pointer holds.
#[derive(Debug, Clone, Copy)]
pub(crate) struct HeldPress {
	/// Where it landed, in the surface's units.
	point: IVec2,
	/// The entity it landed on.
	target: Entity,
}

/// ECS system: dispatch [`PointerChanged`] and the
/// [`Pointer*`](PointerDown) events from each surface's cursor and buttons,
/// maintaining its [`Pointer`], from what [`SurfaceEvents`] left the page.
///
/// A move updates the hover (firing [`PointerOver`] and [`PointerOut`] on enter
/// and leave) and the primary button fires [`PointerDown`] and [`PointerUp`] on
/// the entity under it. The events auto-propagate up the tree, so a click on
/// text inside an `<a>` reaches the `<a>` observer.
///
/// A release where it was pressed ([`PRESS_SLOP_PX`]) goes to the entity that
/// took the press, not to whatever is there now: the press itself can reflow the
/// page under a still cursor (a focus ring growing a box above it, a disclosure
/// opening), and a stationary click is one target. A release elsewhere (a drag)
/// goes to the nearest box holding both ends, as a browser's click does, so one
/// ending on a button it did not begin on presses nothing.
pub(crate) fn pointer_input(
	events: Res<SurfaceEvents>,
	hit: SurfaceHit,
	surfaces: SurfaceContexts,
	entities: Query<Entity>,
	render_tree: RenderTreeQuery,
	mut pointers: Query<&mut Pointer>,
	mut pressed: Local<HashMap<Entity, HeldPress>>,
	mut commands: Commands,
) {
	// state outside the world outlives the surface it belongs to, so a closed
	// session (an ssh client disconnecting) is pruned by hand
	pressed.retain(|surface, _| entities.contains(*surface));
	// where each pointer went in these events, its `Pointer` told as they apply
	let mut moved_to = HashMap::<Entity, IVec2>::default();

	for event in events.iter() {
		match event {
			WindowEvent::CursorMoved(moved) => {
				let surface = moved.window;
				let (Ok(mut pointer), Some(context)) =
					(pointers.get_mut(surface), surfaces.get(surface))
				else {
					continue;
				};
				let position = context.metrics.units_at(moved.position);
				moved_to.insert(surface, position);
				commands.entity(surface).try_trigger_target(
					PointerChanged::new(position, PointerChange::Moved),
				);
				let target = hit.entity_at(surface, position);
				hover(&mut commands, &mut pointer, surface, target);
			}
			// a cursor off the surface is over nothing on it
			WindowEvent::CursorLeft(left) => {
				if let Ok(mut pointer) = pointers.get_mut(left.window) {
					hover(&mut commands, &mut pointer, left.window, None);
				}
			}
			WindowEvent::MouseButtonInput(button)
				if button.button == MouseButton::Left =>
			{
				let surface = button.window;
				let (Ok(pointer), Some(context)) =
					(pointers.get(surface), surfaces.get(surface))
				else {
					continue;
				};
				let Some(point) = moved_to
					.get(&surface)
					.copied()
					.or(pointer.position.map(|position| position.as_ivec2()))
				else {
					continue;
				};
				let change = match button.state {
					ButtonState::Pressed => PointerChange::Pressed,
					ButtonState::Released => PointerChange::Released,
				};
				commands
					.entity(surface)
					.try_trigger_target(PointerChanged::new(point, change));
				match button.state {
					ButtonState::Pressed => {
						let Some(target) = hit.entity_at(surface, point) else {
							continue;
						};
						pressed.insert(surface, HeldPress { point, target });
						commands
							.entity(target)
							.trigger(PointerDown::new(surface));
					}
					ButtonState::Released => {
						let slop =
							context.metrics.size.x.quantize(PRESS_SLOP_PX);
						let held = pressed
							.remove(&surface)
							.filter(|held| entities.contains(held.target));
						let end = || hit.entity_at(surface, point);
						let target = match held {
							// the held press completes where it landed
							Some(held)
								if (held.point - point).abs().max_element()
									<= slop =>
							{
								Some(held.target)
							}
							Some(held) => end().and_then(|end| {
								render_tree.shared(held.target, end)
							}),
							// the pressed entity is gone since, ie a page
							// repainted
							None => end(),
						};
						let Some(target) = target else {
							continue;
						};
						commands
							.entity(target)
							.trigger(PointerUp::new(surface));
					}
				}
			}
			_ => {}
		}
	}
}

/// Observer: places a surface's [`Pointer`] where it just moved to, so what a
/// press or a release triggers next reads where that one was.
pub(crate) fn place_pointer(
	ev: On<PointerChanged>,
	mut pointers: Query<&mut Pointer>,
) {
	if ev.change == PointerChange::Moved
		&& let Ok(mut pointer) = pointers.get_mut(ev.surface)
	{
		pointer.position = Some(ev.position.as_vec2());
	}
}

/// Move `surface`'s `pointer` over `target`, or over nothing.
fn hover(
	commands: &mut Commands,
	pointer: &mut Mut<Pointer>,
	surface: Entity,
	target: Option<Entity>,
) {
	if pointer.hover == target {
		return;
	}
	if let Some(left) = pointer.hover {
		commands.entity(left).trigger(PointerOut::new(surface));
	}
	if let Some(entered) = target {
		commands.entity(entered).trigger(PointerOver::new(surface));
	}
	pointer.hover = target;
}

#[cfg(all(test, feature = "tui"))]
mod test {
	use super::*;
	use crate::render::charcell::test_host::TestHost;
	use crate::style::*;
	use bevy::math::UVec2;

	/// Records the entities that received each pointer event, by an observer the
	/// tests attach, to assert which entity a click/hover resolved to.
	#[derive(Resource, Default)]
	struct PointerLog {
		down: Vec<Entity>,
		up: Vec<Entity>,
		over: Vec<Entity>,
		out: Vec<Entity>,
	}

	/// An SGR mouse sequence: button `b` at 1-indexed cell `(col+1, row+1)`,
	/// pressed (`M`) or released (`m`).
	fn sgr(b: u32, col: u32, row: u32, pressed: bool) -> Vec<u8> {
		let m = if pressed { 'M' } else { 'm' };
		format!("\x1b[<{b};{};{}{m}", col + 1, row + 1).into_bytes()
	}

	/// Focus brackets a button in its own padding, moving no cell of the page.
	#[beet_core::test]
	fn a_focus_ring_moves_no_text() {
		let mut host = TestHost::sized(UVec2::new(24, 4));
		host.app
			.install_types::<style::material::MaterialStylePlugin>();
		host.spawn_content(rsx! {
			<div><button class="btn btn-filled">"Go"</button><p>"after"</p></div>
		});
		host.step();
		host.step();
		let at_rest = host.frame_plain();
		at_rest.contains('[').xpect_false();
		let world = host.app.world_mut();
		let button = world
			.query::<(Entity, &Element)>()
			.iter(world)
			.find(|(_, element)| element.tag() == "button")
			.map(|(entity, _)| entity)
			.unwrap();
		world.entity_mut(button).insert(Focus);
		host.step();
		host.step();
		let focused = host.frame_plain();
		focused.contains('[').xpect_true();
		focused
			.replace(['[', ']'], " ")
			.trim_end()
			.xpect_eq(at_rest.trim_end());
	}

	/// A fill-less deeper box wins the hit-test over the painted ancestor showing
	/// through it: a full-width `display:block` child with no background of its own
	/// sits over a container that paints the row, yet a cell past the child's text
	/// resolves to the child (its box covers the row), not the container. This is
	/// the hover-flicker fix — a hovered sidebar row whose hover has no background
	/// (dark scheme) stops painting its fill, but its cells must stay the link, not
	/// leak to the rail behind them.
	#[beet_core::test]
	fn deeper_box_wins_over_painted_ancestor() {
		let mut host = TestHost::sized(UVec2::new(20, 4));
		host.app
			.world_mut()
			.global_mut()
			.get_or_init::<RuleSet>()
			.extend_rules(vec![
				// the rail: a full-width container that paints a background
				Rule::class("rail").with_value(
					style::properties::BackgroundColor,
					Color::srgb(0.1, 0.1, 0.1),
				),
				// the link: a full-width block child with no background of its own,
				// so the rail's fill shows through its empty cells
				Rule::class("link")
					.with_value(style::properties::DisplayProp, Display::Block),
			]);
		host.spawn_content(rsx! {
			<div class="rail"><a class="link" href="/x">"hi"</a></div>
		});
		host.step();
		host.step();
		let surface = host.host;
		let (link, rail) = host
			.app
			.world_mut()
			.run_system_once(|elements: ElementQuery| {
				let find = |tag: &str| {
					elements
						.iter()
						.find(|view| view.tag() == tag)
						.map(|view| view.entity)
						.unwrap()
				};
				(find("a"), find("div"))
			})
			.unwrap();
		// premise: the cell past the 2-char label is actually painted by the rail
		// (the link has no fill of its own), so the reconciliation is exercised.
		host.app
			.world()
			.get::<DoubleBuffer>(surface)
			.unwrap()
			.front_buffer()
			.get(UVec2::new(8, 0))
			.and_then(|cell| cell.entity)
			.xpect_eq(Some(rail));
		// yet the hit-test resolves the deeper link box, not the painted rail.
		host.app
			.world_mut()
			.run_system_once(move |hit: SurfaceHit| {
				hit.entity_at(surface, IVec2::new(8, 0))
			})
			.unwrap()
			.xpect_eq(Some(link));
	}

	/// Boot a host with the pointer-logging observers attached.
	fn logging_host() -> TestHost {
		let mut host = TestHost::new();
		host.app.init_resource::<PointerLog>();
		host.app.add_observer(
			|ev: On<PointerDown>, mut log: ResMut<PointerLog>| {
				log.down.push(ev.event_target());
			},
		);
		host.app.add_observer(
			|ev: On<PointerUp>, mut log: ResMut<PointerLog>| {
				log.up.push(ev.event_target());
			},
		);
		host.app.add_observer(
			|ev: On<PointerOver>, mut log: ResMut<PointerLog>| {
				log.over.push(ev.event_target());
			},
		);
		host.app.add_observer(
			|ev: On<PointerOut>, mut log: ResMut<PointerLog>| {
				log.out.push(ev.event_target());
			},
		);
		host
	}

	/// A click resolves to (and auto-propagates to) the element under the cell.
	#[beet_core::test]
	fn click_fires_pointer_down_on_target() {
		let mut host = logging_host();
		// a labelled box; observe PointerDown on the box entity
		let target =
			host.app.world_mut().spawn(rsx! { <div>"hello"</div> }).id();
		host.app.world_mut().entity_mut(host.host).add_child(target);
		host.step();
		// click the first cell, where "hello" begins
		host.send_input(&sgr(0, 0, 0, true));
		host.step();
		let log = host.app.world().resource::<PointerLog>();
		// the click propagated up to the div (the text node's ancestor)
		log.down.contains(&target).xpect_true();
	}

	/// A full-width `display: block` interactive *without* a background (the
	/// sidebar row model) is hit across its whole width — clicking well past the
	/// end of its text still resolves to it via the geometric rect fallback, so
	/// the row needs no fill to be fully clickable.
	#[beet_core::test]
	fn full_width_block_is_hit_past_its_text() {
		let mut host = logging_host();
		host.app
			.world_mut()
			.global_mut()
			.get_or_init::<RuleSet>()
			.extend_rules(vec![
				Rule::class("row")
					.with_value(style::properties::DisplayProp, Display::Block),
			]);
		let row = host
			.app
			.world_mut()
			.spawn(rsx! { <div class="row">"Hi"</div> })
			.id();
		host.app.world_mut().entity_mut(host.host).add_child(row);
		host.step();
		// click far to the right of the 2-char text, still on the row's first line.
		host.send_input(&sgr(0, 30, 0, true));
		host.step();
		host.app
			.world()
			.resource::<PointerLog>()
			.down
			.contains(&row)
			.xpect_true();
	}

	/// Moving the cursor across two stacked rows fires Over/Out with the right
	/// targets and tracks `Pointer::hover`.
	#[beet_core::test]
	fn hover_tracks_over_and_out() {
		let mut host = logging_host();
		let first = host.app.world_mut().spawn(rsx! { <div>"AAAA"</div> }).id();
		let second =
			host.app.world_mut().spawn(rsx! { <div>"BBBB"</div> }).id();
		host.app.world_mut().entity_mut(host.host).add_child(first);
		host.app.world_mut().entity_mut(host.host).add_child(second);
		host.step();
		// hover the first row, then the second (motion events, button 35)
		host.send_input(&sgr(35, 1, 0, true));
		host.step();
		host.send_input(&sgr(35, 1, 1, true));
		host.step();
		let log = host.app.world().resource::<PointerLog>();
		log.over.contains(&first).xpect_true();
		log.over.contains(&second).xpect_true();
		log.out.contains(&first).xpect_true();
		// hover now tracks the second row's entity (or its text child); the pointer
		// lives on the host surface (window) entity itself.
		let hover = host
			.app
			.world()
			.entity(host.host)
			.get::<Pointer>()
			.unwrap()
			.hover;
		hover.xpect_some();
	}

	/// Two surfaces hit-test independently: a click routed to surface A resolves to
	/// A's content and never B's (the multi-tenant pointer invariant the SSH TUI
	/// server relies on, since both surfaces share the 0-indexed cell grid).
	#[beet_core::test]
	fn click_routes_to_its_own_surface() {
		let mut app = App::new();
		app.add_plugins((MinimalPlugins, CharcellTuiPlugin));
		app.init_resource::<PointerLog>();
		app.add_observer(|ev: On<PointerDown>, mut log: ResMut<PointerLog>| {
			log.down.push(ev.event_target());
		});
		// spawn an independent surface (channel terminal + buffer) holding `label`.
		let spawn_surface = |app: &mut App, label: &str| -> (Entity, Entity) {
			let (channel, terminal) =
				ChannelTerminal::new(TerminalConfig::default());
			let content =
				app.world_mut().spawn(rsx! { <div>{label}</div> }).id();
			let host = app
				.world_mut()
				.spawn((
					channel,
					terminal,
					DoubleBuffer::new(UVec2::new(20, 4)),
				))
				.id();
			app.world_mut().entity_mut(host).add_child(content);
			(host, content)
		};
		let (host_a, content_a) = spawn_surface(&mut app, "AAAA");
		let (_host_b, content_b) = spawn_surface(&mut app, "BBBB");
		app.update();

		// click cell (0,0) on surface A's channel only
		app.world_mut()
			.get_mut::<ChannelTerminal>(host_a)
			.unwrap()
			.send_input(&sgr(0, 0, 0, true))
			.unwrap();
		app.update();

		let log = app.world().resource::<PointerLog>();
		log.down.contains(&content_a).xpect_true();
		log.down.contains(&content_b).xpect_false();
	}

	/// A wheel-down while hovering a scroll container increases its scroll offset.
	#[beet_core::test]
	fn wheel_scrolls_hovered_container() {
		let mut host = logging_host();
		host.app
			.world_mut()
			.global_mut()
			.get_or_init::<RuleSet>()
			.extend_rules(vec![
				Rule::class("scroller")
					.with_value(style::properties::Height, Length::Rem(3.))
					.with_value(
						style::properties::OverflowYProp,
						Overflow::Scroll,
					),
			]);
		let content = host
			.app
			.world_mut()
			.spawn(rsx! {
				<div class="scroller"><pre>"a\nb\nc\nd\ne\nf\ng\nh"</pre></div>
			})
			.id();
		host.app
			.world_mut()
			.entity_mut(host.host)
			.add_child(content);
		host.step();
		// hover over the scroller, then wheel down
		host.send_input(&sgr(35, 1, 1, true));
		host.step();
		host.send_input(&sgr(65, 1, 1, true)); // wheel down
		host.step();
		let offset_y = host
			.app
			.world_mut()
			.query::<&ScrollPosition>()
			.iter(host.app.world())
			.map(|s| s.offset.y)
			.max()
			.unwrap_or(0);
		(offset_y > 0).xpect_true();
	}

	/// A click inside a scrolled container hits the scroll-translated entity, not
	/// the one at the unscrolled position (proves the shared transform): the same
	/// cell resolves to a different row before and after scrolling.
	#[beet_core::test]
	fn click_in_scrolled_container_uses_transform() {
		let mut host = logging_host();
		host.app
			.world_mut()
			.global_mut()
			.get_or_init::<RuleSet>()
			.extend_rules(vec![
				Rule::class("scroller")
					.with_value(style::properties::Height, Length::Rem(3.))
					.with_value(
						style::properties::OverflowYProp,
						Overflow::Scroll,
					),
			]);
		let scroller = host
			.app
			.world_mut()
			.spawn(rsx! {
				<div class="scroller">
					<div>"R0"</div>
					<div>"R1"</div>
					<div>"R2"</div>
					<div>"R3"</div>
					<div>"R4"</div>
				</div>
			})
			.id();
		host.app
			.world_mut()
			.entity_mut(host.host)
			.add_child(scroller);
		host.step();
		// click the top-left cell unscrolled, recording the deepest hit row.
		host.send_input(&sgr(0, 0, 0, true));
		host.step();
		let unscrolled_hit = host
			.app
			.world()
			.resource::<PointerLog>()
			.down
			.first()
			.copied();
		host.app
			.world_mut()
			.resource_mut::<PointerLog>()
			.down
			.clear();

		// scroll down by 2 so a different row sits at the top, then click the same
		// cell again.
		let scroll_entity = host
			.app
			.world_mut()
			.query_filtered::<Entity, With<ScrollPosition>>()
			.single(host.app.world())
			.unwrap();
		host.app
			.world_mut()
			.entity_mut(scroll_entity)
			.insert(ScrollPosition::new(IVec2::new(0, 2)));
		host.step();
		host.send_input(&sgr(0, 0, 0, true));
		host.step();
		let scrolled_hit = host
			.app
			.world()
			.resource::<PointerLog>()
			.down
			.first()
			.copied();

		// the same cell resolved to a different entity after scrolling: the hit-test
		// applied the scroll transform, not the unscrolled rect.
		unscrolled_hit.xpect_some();
		scrolled_hit.xpect_some();
		(unscrolled_hit != scrolled_hit).xpect_true();
	}

	/// The maximum scroll offset across every container, on the given axis.
	fn max_offset(host: &mut TestHost, axis: impl Fn(IVec2) -> i32) -> i32 {
		host.app
			.world_mut()
			.query::<&ScrollPosition>()
			.iter(host.app.world())
			.map(|scroll| axis(scroll.offset))
			.max()
			.unwrap_or(0)
	}

	/// A keyboard scroll (ArrowDown, then PageDown) scrolls the page scrollport with
	/// nothing hovered: the fallback resolves the outermost buffer-root scroll
	/// container, like a browser scrolling the document.
	#[beet_core::test]
	fn key_scrolls_page_without_hover() {
		let mut host = TestHost::new();
		// the host itself is the page scrollport: a viewport-height scroll container
		// whose content overflows. No pointer ever moves, so nothing is hovered.
		host.app
			.world_mut()
			.global_mut()
			.get_or_init::<RuleSet>()
			.extend_rules(vec![
				Rule::class("page")
					.with_value(style::properties::Height, Length::Rem(4.))
					.with_value(
						style::properties::OverflowYProp,
						Overflow::Scroll,
					),
			]);
		let body: String = (0..30)
			.map(|i| format!("r{i}"))
			.collect::<Vec<_>>()
			.join("\n");
		host.spawn_content(rsx! { <div class="page"><pre>{body}</pre></div> });
		host.step();
		max_offset(&mut host, |offset| offset.y).xpect_eq(0);

		// ArrowDown (CSI B) with no hover: the page scrolls via the fallback.
		host.send_input(b"\x1b[B");
		host.step();
		let after_arrow = max_offset(&mut host, |offset| offset.y);
		(after_arrow > 0).xpect_true();

		// PageDown (CSI 6 ~) scrolls the height of the window further, but for
		// the lines it keeps in view.
		host.send_input(b"\x1b[6~");
		host.step();
		let after_page = max_offset(&mut host, |offset| offset.y);
		(after_page - after_arrow)
			.xpect_eq(TestHost::DEFAULT_SIZE.y as i32 - 2);

		// End jumps to the bottom (the clamp settles the huge offset to the max),
		// across every escape form a terminal may send it as.
		for end in [&b"\x1b[F"[..], &b"\x1bOF"[..], &b"\x1b[4~"[..]] {
			// reset to the top first so each form's jump is observable.
			host.send_input(b"\x1b[1~"); // Home
			host.step();
			max_offset(&mut host, |offset| offset.y).xpect_eq(0);
			host.send_input(end);
			host.step();
			let bottom = max_offset(&mut host, |offset| offset.y);
			(bottom > after_page).xpect_true();
			// Home returns to the top.
			host.send_input(b"\x1b[H");
			host.step();
			max_offset(&mut host, |offset| offset.y).xpect_eq(0);
		}
	}

	/// A focused text field keeps the horizontal arrows: Left/Right are caret
	/// keys while typing, so they must not scroll the page sideways under the
	/// typist. Up/Down still scroll, so a long form is readable without leaving
	/// the field.
	#[beet_core::test]
	fn focused_field_keeps_horizontal_arrows() {
		let mut host = TestHost::sized(UVec2::new(20, 6));
		host.app
			.world_mut()
			.global_mut()
			.get_or_init::<RuleSet>()
			.extend_rules(vec![
				// a page scrollport that can move on both axes
				Rule::class("page")
					.with_value(style::properties::Width, Length::Rem(10.))
					.with_value(style::properties::Height, Length::Rem(3.))
					.with_value(
						style::properties::OverflowXProp,
						Overflow::Scroll,
					)
					.with_value(
						style::properties::OverflowYProp,
						Overflow::Scroll,
					),
			]);
		// long unbroken rows, so the page overflows on both axes.
		let row: String =
			('a'..='z').chain('A'..='Z').cycle().take(78).collect();
		let body = (0..30)
			.map(|i| format!("r{i}{row}"))
			.collect::<Vec<_>>()
			.join("\n");
		host.spawn_content(rsx! {
			<div class="page">
				<input {Value::str("hi")}/>
				<input type="checkbox"/>
				<pre>{body}</pre>
			</div>
		});
		host.step();

		// Tab into the field.
		host.send_input(b"\t");
		host.step();
		// both controls are `<input>` and `ElementQuery` yields archetype order,
		// so the text one is named by its lack of a `type`, not by being first.
		let text_field = host
			.app
			.world_mut()
			.run_system_once(|elements: ElementQuery| {
				elements
					.iter()
					.find(|view| {
						view.tag() == "input"
							&& view.attribute("type").is_none()
					})
					.map(|view| view.entity)
			})
			.unwrap()
			.unwrap();
		host.app
			.world()
			.entity(text_field)
			.contains::<Focus>()
			.xpect_true();

		// wheel the page sideways (a wheel is never a caret key), so a stolen
		// arrow is detectable in either direction. Focus has already scrolled its
		// own field into view, so this is the baseline the arrows must not move.
		host.send_input(&sgr(35, 1, 1, true));
		host.step();
		for _ in 0..3 {
			host.send_input(&sgr(67, 1, 1, true));
			host.step();
		}
		let scrolled_x = max_offset(&mut host, |offset| offset.x);
		(scrolled_x > 0).xpect_true();

		// the arrows now belong to the caret: one at the end of the text leaves
		// the page, and one that moves it brings the page back to it.
		host.send_input(b"\x1b[C");
		host.step();
		max_offset(&mut host, |offset| offset.x).xpect_eq(scrolled_x);
		host.send_input(b"\x1b[D");
		host.step();
		(max_offset(&mut host, |offset| offset.x) < scrolled_x).xpect_true();

		// ...but the vertical arrows still scroll, so the form stays readable.
		let scrolled_y = max_offset(&mut host, |offset| offset.y);
		host.send_input(b"\x1b[B");
		host.step();
		(max_offset(&mut host, |offset| offset.y) > scrolled_y).xpect_true();

		// Tab on to the checkbox, which has no caret to feed: the horizontal
		// arrows are the page's again. Focusing it scrolls it into view, so take
		// a fresh baseline.
		host.send_input(b"\t");
		host.step();
		let checkbox_x = max_offset(&mut host, |offset| offset.x);
		host.send_input(b"\x1b[C");
		host.step();
		(max_offset(&mut host, |offset| offset.x) > checkbox_x).xpect_true();
	}

	/// Hovering a link plays the hover tokens through the whole chain: the
	/// hit-test fires `PointerOver`, the `:hover` state re-resolves the cascade
	/// (the material `hover_dim` opacity), and a [`VisualTransition`] eases the
	/// displayed style toward the dimmed target over the motion-token duration.
	#[beet_core::test]
	fn link_hover_dim_animates() {
		let mut host = TestHost::new();
		host.app
			.add_plugins(crate::style::material::MaterialStylePlugin::default());
		// a long duration holds the transition mid-flight however slow the step
		host.app
			.world_mut()
			.global_mut()
			.get_or_init::<RuleSet>()
			.extend_rules(vec![
				Rule::new().with_selector(Selector::tag("a")).with_value(
					style::properties::TransitionDurationProp,
					Duration::from_secs(60),
				),
			]);
		host.spawn_content(rsx! { <div><a href="/x">"link"</a></div> });
		host.step();
		let link = host
			.app
			.world_mut()
			.query::<(Entity, &Element)>()
			.iter(host.app.world())
			.find(|(_, element)| element.tag() == "a")
			.map(|(entity, _)| entity)
			.unwrap();
		let resting = host
			.app
			.world()
			.get::<VisualStyle>(link)
			.unwrap()
			.foreground;

		// hover the link's first glyph (any-motion event at cell 0,0)
		host.send_input(&sgr(35, 0, 0, true));
		host.step();
		host.step();

		// the hover state landed and re-resolved a dimmed target
		host.app
			.world()
			.get::<ElementStateMap>(link)
			.is_some_and(|map| map.contains(&ElementState::Hovered))
			.xpect_true();
		let target = host
			.app
			.world()
			.get::<VisualStyle>(link)
			.unwrap()
			.foreground;
		(target != resting).xpect_true();
		// the displayed style is easing toward it, not snapped
		let transition =
			host.app.world().get::<VisualTransition>(link).unwrap();
		transition.is_animating().xpect_true();
		(transition.current.foreground != target).xpect_true();
	}

	/// The resolved background of the `.btn-text` button under `scheme` after the
	/// pointer has hovered it (the cascade + transition settled).
	fn hovered_button_background(scheme: ClassName) -> Option<Color> {
		use crate::style::material::classes;
		let mut host = TestHost::new();
		host.app
			.add_plugins(crate::style::material::MaterialStylePlugin::default());
		host.spawn_content(rsx! {
			<div {Classes::new([scheme])}>
				<button {Classes::new([classes::BTN_TEXT])}>"Go"</button>
			</div>
		});
		host.step();
		host.step();
		let button = host
			.app
			.world_mut()
			.query::<(Entity, &Element)>()
			.iter(host.app.world())
			.find(|(_, element)| element.tag() == "button")
			.map(|(entity, _)| entity)
			.unwrap();
		// no container at rest.
		host.app
			.world()
			.get::<VisualStyle>(button)
			.unwrap()
			.background
			.xpect_none();
		// hover the button, settle the cascade + transition.
		host.send_input(&sgr(35, 1, 0, true));
		for _ in 0..4 {
			host.step();
		}
		host.app
			.world()
			.get::<VisualStyle>(button)
			.unwrap()
			.background
	}

	/// A container-less interactive (text button) gains a *visible fill* on hover
	/// in the light scheme — the fix for the light-mode "no hover affordance"
	/// gap — but no fill in the dark scheme, where the hover reads as a text dim
	/// instead. Neither carries a background at rest.
	#[beet_core::test]
	fn backgroundless_button_hover_is_scheme_aware() {
		use crate::style::material::classes;
		// light: a hover fill appears.
		hovered_button_background(classes::LIGHT_SCHEME).xpect_some();
		// dark: no hover fill (the HoverSurface token is unset there).
		hovered_button_background(classes::DARK_SCHEME).xpect_none();
	}

	/// A wheel over content nested in a scroll container that *can't* scroll
	/// (its content fits) falls through to the outer scrollport that can, like a
	/// browser — so a pinned/zero-extent inner container never swallows the wheel.
	#[beet_core::test]
	fn wheel_falls_through_non_scrollable_inner_container() {
		let mut host = TestHost::new();
		host.app
			.world_mut()
			.global_mut()
			.get_or_init::<RuleSet>()
			.extend_rules(vec![
				// the outer page: short, scrollable, its content overflows.
				Rule::class("outer")
					.with_value(style::properties::Height, Length::Rem(4.))
					.with_value(
						style::properties::OverflowYProp,
						Overflow::Scroll,
					),
				// the inner box: tall enough to hold its content, also a scroll
				// container, but its own content fits so it can't scroll.
				Rule::class("inner")
					.with_value(style::properties::Height, Length::Rem(20.))
					.with_value(
						style::properties::OverflowYProp,
						Overflow::Auto,
					),
			]);
		let content = host
			.app
			.world_mut()
			.spawn(rsx! {
				<div class="outer">
					<div class="inner"><pre>"a\nb\nc"</pre></div>
					<pre>"d\ne\nf\ng\nh\ni\nj\nk"</pre>
				</div>
			})
			.id();
		host.app
			.world_mut()
			.entity_mut(host.host)
			.add_child(content);
		host.step();
		// hover the inner box (top-left), then wheel down.
		host.send_input(&sgr(35, 1, 1, true));
		host.step();
		host.send_input(&sgr(65, 1, 1, true));
		host.step();
		// the OUTER scrolled (the inner can't), so some container has a non-zero
		// offset that belongs to the outer page scrollport.
		let scrolled = host
			.app
			.world_mut()
			.query::<&ScrollPosition>()
			.iter(host.app.world())
			.any(|scroll| scroll.offset.y > 0);
		scrolled.xpect_true();
	}

	/// A horizontal wheel scrolls a wide container along its x axis (left then back
	/// right), proving every wheel direction is routed.
	#[beet_core::test]
	fn horizontal_wheel_scrolls_wide_container() {
		let mut host = TestHost::new();
		host.app
			.world_mut()
			.global_mut()
			.get_or_init::<RuleSet>()
			.extend_rules(vec![
				Rule::class("wide")
					.with_value(style::properties::Width, Length::Rem(8.))
					.with_value(
						style::properties::OverflowXProp,
						Overflow::Scroll,
					),
			]);
		let wide: String =
			('a'..='z').chain('A'..='Z').cycle().take(80).collect();
		host.spawn_content(rsx! { <div class="wide"><pre>{wide}</pre></div> });
		host.step();
		// hover the wide container, then wheel right (SGR button 67) to scroll x.
		host.send_input(&sgr(35, 1, 1, true));
		host.step();
		host.send_input(&sgr(67, 1, 1, true));
		host.step();
		let after_right = max_offset(&mut host, |offset| offset.x);
		(after_right > 0).xpect_true();
		// wheel left (SGR button 66) scrolls back toward the start.
		host.send_input(&sgr(66, 1, 1, true));
		host.step();
		(max_offset(&mut host, |offset| offset.x) < after_right).xpect_true();
	}

	/// A text control inside a labelled, centered content column is hit where its
	/// value is *painted*, which is the shape every generated form takes: a
	/// `<main>` centring its children, a `<label>` stacking its key above its
	/// control, and a bordered `<input>` inside that.
	///
	/// Regression for a click landing on the label rather than the control: the
	/// only cell a test (or a person) can aim at is the one the value is drawn
	/// in, so the hit-test must resolve the control from it however deeply the
	/// cascade has inset the box.
	#[beet_core::test]
	fn painted_value_cell_hits_its_control() {
		let mut host = TestHost::sized(UVec2::new(60, 12));
		host.app
			.add_plugins(crate::style::material::MaterialStylePlugin::default());
		host.app.init_resource::<PointerLog>();
		host.app.add_observer(
			|ev: On<PointerDown>, mut log: ResMut<PointerLog>| {
				log.down.push(ev.event_target());
			},
		);
		host.spawn_content(rsx! {
			<main>
				<label>"label"<TextField {Value::new("buy milk")}/></label>
			</main>
		});
		host.step();
		host.step();

		// the cell the value is painted in, found the way a user finds it
		let frame = host.frame_plain();
		let (row, col) = frame
			.lines()
			.enumerate()
			.find_map(|(row, line)| {
				line.chars()
					.collect::<Vec<_>>()
					.windows(8)
					.position(|window| {
						window.iter().collect::<String>() == "buy milk"
					})
					.map(|col| (row as u32, col as u32))
			})
			.unwrap_or_else(|| panic!("value never painted:\n{frame}"));

		let input = host
			.app
			.world_mut()
			.run_system_once(|elements: ElementQuery| {
				elements
					.iter()
					.find(|view| view.tag() == "input")
					.map(|view| view.entity)
			})
			.unwrap()
			.unwrap();
		host.send_input(&sgr(0, col, row, true));
		host.step();
		host.send_input(&sgr(0, col, row, false));
		host.step();
		host.app
			.world()
			.resource::<PointerLog>()
			.down
			.contains(&input)
			.xpect_true();
		// ...and focuses it, so the next keystroke is an edit of this value
		host.app
			.world()
			.entity(input)
			.contains::<Focus>()
			.xpect_true();
	}

	/// The row (0-indexed) of the first frame line containing `needle`.
	fn row_of(host: &TestHost, needle: &str) -> usize {
		let frame = host.frame_plain();
		frame
			.lines()
			.position(|line| line.contains(needle))
			.unwrap_or_else(|| panic!("{needle:?} not in frame:\n{frame}"))
	}

	/// A press that reflows the page under a still cursor still delivers its
	/// release to what was pressed. A theme may ring its focused button with
	/// a border, so pressing a link below a focused button moves the focus, drops
	/// the ring and pulls the link up two rows before the release arrives; re-resolving the release against the new
	/// geometry would land it two rows lower in the content.
	///
	/// Regression for the narrow-layout sidebar overlay: every click in it opened
	/// the page two rows below the one clicked, the hamburger that opened it
	/// losing its ring on the press.
	#[beet_core::test]
	fn release_lands_on_the_pressed_entity_after_a_reflow() {
		let mut host = logging_host();
		host.app
			.world_mut()
			.global_mut()
			.get_or_init::<RuleSet>()
			.extend_rules(vec![
				// one control per row
				Rule::new()
					.with_selector(
						Selector::tag("button").merge_any(Selector::tag("a")),
					)
					.with_value(style::properties::DisplayProp, Display::Block),
				// the focus ring: a border growing the focused button a row each side
				Rule::new()
					.with_selector(Selector::AllOf(vec![
						Selector::tag("button"),
						Selector::state(ElementState::Focused),
					]))
					.with_value(style::properties::BorderWidth, Length::Rem(1.))
					.with_value(
						style::properties::BorderColorProp,
						Color::srgb(1., 1., 1.),
					),
			]);
		host.spawn_content(rsx! {
			<div>
				<button>"menu"</button>
				<a href="/a">"A"</a>
				<a href="/b">"B"</a>
				<a href="/c">"C"</a>
			</div>
		});
		host.step();
		let link_b = host
			.app
			.world_mut()
			.run_system_once(|elements: ElementQuery| {
				elements
					.iter()
					.find(|view| view.attribute_string("href") == "/b")
					.map(|view| view.entity)
			})
			.unwrap()
			.unwrap();
		// click the button: it takes focus and rings, pushing B down to row 4
		host.send_input(&sgr(0, 0, 0, true));
		host.step();
		host.send_input(&sgr(0, 0, 0, false));
		host.step();
		row_of(&host, "B").xpect_eq(4);
		// press B there: focus moves, the ring drops, B rises to row 2 (the
		// focus state lands a frame after the press, the cascade the frame after)...
		host.send_input(&sgr(0, 0, 4, true));
		host.step();
		host.step();
		row_of(&host, "B").xpect_eq(2);
		// ...yet the release on the pressed cell reaches B, not what now sits there
		host.send_input(&sgr(0, 0, 4, false));
		host.step();
		host.app
			.world()
			.resource::<PointerLog>()
			.up
			.contains(&link_b)
			.xpect_true();
	}
}
