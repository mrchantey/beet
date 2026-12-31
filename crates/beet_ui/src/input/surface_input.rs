use super::disclosure::*;
use super::pointer_input::place_pointer;
use super::pointer_input::pointer_input;
use super::scroll_input::scroll_by_intent;
use super::scroll_input::scroll_input;
use super::scrollbar_input::scrollbar_input;
use crate::prelude::*;
use beet_core::prelude::*;

/// What a page on a surface Beet paints needs to be used, a terminal's cells
/// and a window's pixels alike: focus and typing, the pointer, the wheel and
/// the scrollbars, and what a browser gives a page by itself, a form's submit,
/// a select's options, a slider's track and a disclosure's fold.
///
/// Every surface is an entity, and its driver, the terminal's bridge, a window
/// or a display's touch controller, writes bevy's own input messages with that
/// entity as their `window`, its pointer's by a [`PointerWriter`]. A surface
/// with a pointer carries a [`Pointer`].
/// The browser's native controls own all of this, so a page in one installs
/// none of it.
#[derive(Default)]
pub struct SurfaceInputPlugin;

/// The [`Update`] systems placing each surface's [`Pointer`] and resolving its
/// buttons, before what scrolls by where it is.
#[derive(Debug, Clone, PartialEq, Eq, Hash, SystemSet)]
pub struct PointerInputSet;

impl Plugin for SurfaceInputPlugin {
	fn build(&self, app: &mut App) {
		app.install_types::<(
			// `ButtonInput` and the input message types, whoever writes them
			bevy::input::InputPlugin,
			FocusPlugin,
			// pointer-driven `:hover` element state for the style cascade
			PointerStatePlugin,
			SelectPlugin,
		)>()
		// a window message, which no `WindowPlugin` need be there to register
		.add_message::<bevy_window::CursorMoved>()
		// the pointer first, so a wheel scrolls what this frame's own move
		// hovered
		.add_systems(
			Update,
			(
				pointer_input.in_set(PointerInputSet),
				scroll_input.after(PointerInputSet),
			),
		)
		.add_observer(place_pointer)
		.add_observer(scroll_by_intent)
		.add_observer(scrollbar_input)
		.add_observer(toggle_details_on_click)
		.add_observer(toggle_aria_controls_on_click);
		app.install_types::<ScrollIntents>();
		KeyBindings::declare(app.world_mut(), ScrollIntents::bind(Rule::new()));
		#[cfg(feature = "controls")]
		app.install_types::<FormPlugin>();
		// a page's native twins of the scripts its served form carries, after
		// the viewport sync so a resize seeds the frame its width rules resolve,
		// and before the cascade so an entry hidden leaves the layout with it
		#[cfg(feature = "template")]
		app.add_systems(
			PostParseTree,
			(
				crate::widgets::sync_sidebar_breakpoint,
				crate::widgets::narrow_lists,
			)
				.after(SyncSurfaceSet)
				.before(crate::style::ResolveStylesSet),
		);
	}
}

/// A page on a surface of pixels, worked by the messages a window writes. The
/// terminal's cases beside each system hold the same behavior in cells.
#[cfg(all(test, feature = "pixel", feature = "template"))]
mod test {
	use crate::prelude::*;
	use crate::style::Length;
	use crate::style::Overflow;
	use crate::style::properties;
	use beet_core::prelude::*;
	use bevy::ecs::system::RunSystemOnce;
	use bevy::input::ButtonState;
	use bevy::input::mouse::MouseButton;
	use bevy::input::mouse::MouseScrollUnit;
	use bevy::input::mouse::MouseWheel;
	use bevy::math::IVec2;
	use bevy::math::UVec2;

	/// The device pixels to the css px of every page here, so no case passes
	/// by reading one as the other.
	const SCALE: f32 = 2.;

	/// `page` on a 400 by 200 css px surface, `app` stepped until laid out.
	fn pixel_app(page: impl Bundle) -> (App, Entity) {
		let mut app = App::new();
		app.add_plugins((
			MinimalPlugins,
			PixelSurfacePlugin,
			BsxDefaultsPlugin,
		));
		app.world_mut()
			.global_mut()
			.get_or_init::<RuleSet>()
			.extend_rules([Rule::class("scroller")
				.with_value(properties::Height, Length::Px(100.))
				.with_value(properties::OverflowYProp, Overflow::Scroll)]);
		let surface = app
			.world_mut()
			.spawn((
				PixelBuffer::new(UVec2::new(800, 400), PixelFormat::Bgra8888),
				PixelBuffer::metrics(SCALE),
				crate::prelude::Pointer::default(),
				SurfaceRef::self_referential(),
				page,
			))
			.id();
		app.update();
		app.update();
		(app, surface)
	}

	/// Move the pointer of `surface` to `point`, in device pixels.
	fn move_to(app: &mut App, surface: Entity, point: IVec2) {
		app.world_mut()
			.with_state::<PointerWriter, _>(|mut writer| {
				// a window gives its logical pixels
				writer.moved(surface, point.as_vec2() / SCALE);
			});
		app.update();
	}

	/// Press or release the primary button.
	fn button(app: &mut App, surface: Entity, state: ButtonState) {
		app.world_mut()
			.with_state::<PointerWriter, _>(|mut writer| {
				writer.button(surface, MouseButton::Left, state);
			});
		app.update();
		app.update();
	}

	/// The middle of the first element with `tag`, in device pixels.
	fn middle(app: &mut App, tag: &str) -> (Entity, IVec2) {
		let entity = crate::widgets::test_ext::element_in(app.world_mut(), tag);
		let rect = app.world().get::<LayoutRect>(entity).unwrap().0;
		(entity, rect.center())
	}

	fn offset(app: &mut App) -> i32 {
		let (scroller, _) = middle(app, "div");
		app.world()
			.get::<crate::prelude::ScrollPosition>(scroller)
			.unwrap()
			.offset
			.y
	}

	/// Forty lines in a hundred css px, scrolling.
	fn scroller() -> (App, Entity) {
		let lines = (0..40)
			.map(|line| format!("line {line}"))
			.collect::<Vec<_>>()
			.join("\n");
		pixel_app(rsx! {
			<main><div class="scroller"><pre>{lines}</pre></div></main>
		})
	}

	/// A wheel's notch scrolls three lines of the text it is over, a
	/// trackpad's pixels exactly those, a fraction carried until it is one.
	#[beet_core::test]
	fn a_wheel_scrolls_by_lines_or_pixels() {
		let (mut app, surface) = scroller();
		let (_, point) = middle(&mut app, "div");
		move_to(&mut app, surface, point);
		let mut wheel = |unit, y| {
			app.world_mut()
				.with_state::<PointerWriter, _>(|mut writer| {
					writer.wheel(MouseWheel {
						unit,
						x: 0.,
						y,
						window: surface,
						phase: bevy::input::touch::TouchPhase::Moved,
					});
				});
			app.update();
			offset(&mut app)
		};
		// the face is twenty pixels tall, set twice as large at this scale
		wheel(MouseScrollUnit::Line, -1.).xpect_eq(3 * 40);
		wheel(MouseScrollUnit::Pixel, -7.).xpect_eq(127);
		wheel(MouseScrollUnit::Pixel, -0.5).xpect_eq(127);
		wheel(MouseScrollUnit::Pixel, -0.5).xpect_eq(128);
	}

	/// A bar is as wide as its gutter, and its thumb follows the drag that
	/// holds it anywhere across.
	#[beet_core::test]
	fn a_thumb_drags_across_its_gutter() {
		let (mut app, surface) = scroller();
		let (scroller, _) = middle(&mut app, "div");
		let rect = app.world().get::<LayoutRect>(scroller).unwrap().0;
		// the far edge of an eight pixel gutter
		let grip = IVec2::new(rect.max.x - 1, rect.min.y + 2);
		move_to(&mut app, surface, grip);
		button(&mut app, surface, ButtonState::Pressed);
		move_to(&mut app, surface, IVec2::new(grip.x, rect.max.y));
		let dragged = offset(&mut app);
		button(&mut app, surface, ButtonState::Released);
		let scroll = app
			.world()
			.get::<crate::prelude::ScrollPosition>(scroller)
			.unwrap();
		(dragged > 0).xpect_true();
		dragged.xpect_eq(scroll.max.y);
	}

	/// A slider reads where along its track a pointer is, the thumb's middle
	/// at either end being its bounds.
	#[beet_core::test]
	fn a_slider_follows_its_track() {
		let (mut app, surface) = pixel_app((
			Record::inline(value!({ "gap": 50 })),
			rsx! { <div><Slider field={FieldRef::new("gap")} step=10.0/></div> },
		));
		let (slider, _) = middle(&mut app, "input");
		let height =
			app.world().get::<LayoutRect>(slider).unwrap().0.center().y;
		let (track, thumb) = app
			.world_mut()
			.run_system_once(move |hit: SurfaceHit| {
				hit.text_line_at(surface, slider, height)
			})
			.unwrap()
			.unwrap();
		thumb.xpect_eq(20);
		let gap = |app: &App| {
			app.world()
				.get::<Record>(surface)
				.unwrap()
				.value
				.get("gap")
				.unwrap()
				.clone()
		};
		move_to(&mut app, surface, track.min + IVec2::splat(4));
		button(&mut app, surface, ButtonState::Pressed);
		gap(&app).xpect_eq(Value::Int(0));
		// past the track's end, and off its line
		move_to(&mut app, surface, track.max + IVec2::splat(30));
		app.update();
		gap(&app).xpect_eq(Value::Int(100));
		move_to(&mut app, surface, track.center());
		app.update();
		gap(&app).xpect_eq(Value::Int(50));
		button(&mut app, surface, ButtonState::Released);
		move_to(&mut app, surface, track.min);
		app.update();
		gap(&app).xpect_eq(Value::Int(50));
	}

	/// The finger on `surface` through `points`, in device pixels, then
	/// lifted, all within one frame.
	fn finger(app: &mut App, surface: Entity, points: &[IVec2]) {
		let mut finger = Finger::default();
		let metrics = PixelBuffer::metrics(SCALE);
		app.world_mut()
			.with_state::<PointerWriter, _>(|mut writer| {
				for point in points {
					let position = point.as_vec2() / SCALE;
					finger.touch(
						surface,
						&metrics,
						Some(position),
						&mut writer,
					);
				}
				finger.touch(surface, &metrics, None, &mut writer);
			});
		app.update();
		app.update();
	}

	/// Each of a finger's taps clicks what it landed on, however many fall in
	/// a frame, and lifted it hovers nothing.
	#[beet_core::test]
	fn a_finger_taps() {
		let (mut app, surface) = pixel_app(rsx! {
			<main><button>"Go"</button></main>
		});
		let clicks = Store::<Vec<Entity>>::default();
		let seen = clicks.clone();
		app.add_observer(move |ev: On<PointerUp>| {
			if ev.event_target() == ev.original_event_target() {
				seen.push(ev.event_target());
			}
		});
		let (button, point) = middle(&mut app, "button");
		// a tap strays a little
		finger(&mut app, surface, &[point, point + IVec2::splat(6)]);
		clicks.get().xpect_eq(vec![button]);
		app.world_mut()
			.with_state::<PointerWriter, _>(|mut writer| {
				let mut finger = Finger::default();
				let metrics = PixelBuffer::metrics(SCALE);
				for _ in 0..3 {
					let position = Some(point.as_vec2() / SCALE);
					finger.touch(surface, &metrics, position, &mut writer);
					finger.touch(surface, &metrics, None, &mut writer);
				}
			});
		app.update();
		app.update();
		clicks.len().xpect_eq(4);
		app.world()
			.get::<ElementStateMap>(button)
			.is_some_and(|states| states.contains(&ElementState::Hovered))
			.xpect_false();
	}

	/// A finger that travels scrolls what it landed on, which follows it, and
	/// presses nothing.
	#[beet_core::test]
	fn a_finger_scrolls() {
		let (mut app, surface) = scroller();
		let clicks = Store::<Vec<Entity>>::default();
		let seen = clicks.clone();
		app.add_observer(move |ev: On<PointerUp>| {
			seen.push(ev.event_target());
		});
		let (_, point) = middle(&mut app, "div");
		let up = |by: i32| point - IVec2::new(0, by);
		finger(&mut app, surface, &[point, up(16), up(30), up(50)]);
		// not the sixteen it travelled before it was scrolling
		offset(&mut app).xpect_eq(34);
		finger(&mut app, surface, &[up(50), up(20), up(0)]);
		offset(&mut app).xpect_eq(0);
		clicks.len().xpect_eq(0);
	}

	/// A hand that strays a few pixels between the press and the release has
	/// still clicked what it pressed, and only the primary button clicks.
	#[beet_core::test]
	fn a_click_survives_a_little_stray() {
		let (mut app, surface) = pixel_app(rsx! {
			<main><button>"Go"</button><p>"after"</p></main>
		});
		let clicks = Store::<Vec<Entity>>::default();
		let seen = clicks.clone();
		app.add_observer(move |ev: On<PointerUp>| {
			if ev.event_target() == ev.original_event_target() {
				seen.push(ev.event_target());
			}
		});
		let (button_entity, _) = middle(&mut app, "button");
		let rect = app.world().get::<LayoutRect>(button_entity).unwrap().0;
		let edge = IVec2::new(rect.min.x + 1, rect.max.y - 1);
		move_to(&mut app, surface, edge);
		app.world_mut()
			.with_state::<PointerWriter, _>(|mut writer| {
				writer.button(
					surface,
					MouseButton::Right,
					ButtonState::Released,
				);
			});
		app.update();
		clicks.len().xpect_eq(0);
		button(&mut app, surface, ButtonState::Pressed);
		// off the button's edge, within four css px of the press
		move_to(&mut app, surface, edge + IVec2::new(0, 6));
		button(&mut app, surface, ButtonState::Released);
		clicks.len().xpect_eq(1);
		app.world()
			.get::<crate::prelude::Pointer>(surface)
			.unwrap()
			.position
			.xpect_eq(Some((edge + IVec2::new(0, 6)).as_vec2()));
	}
	/// A press lands where the pointer was as the button went down, whatever
	/// it did before and after within the frame: on what it pressed, at the
	/// point along a track, and on the thumb that point was on.
	#[beet_core::test]
	fn a_press_lands_where_the_button_went_down() {
		let (mut app, surface) =
			pixel_app((Record::inline(value!({ "gap": 50 })), rsx! {
				<main>
					<button>"Go"</button>
					<Slider field={FieldRef::new("gap")} step=10.0/>
				</main>
			}));
		let clicks = Store::<Vec<Entity>>::default();
		let seen = clicks.clone();
		app.add_observer(move |ev: On<PointerUp>| {
			if ev.event_target() == ev.original_event_target() {
				seen.push(ev.event_target());
			}
		});
		// press at one point, let go at another and be gone from both, all
		// before the page hears of any
		let sweep = |app: &mut App, from: IVec2, to: IVec2| {
			let position = |point: IVec2| point.as_vec2() / SCALE;
			app.world_mut()
				.with_state::<PointerWriter, _>(|mut writer| {
					writer
						.moved(surface, position(from))
						.button(
							surface,
							MouseButton::Left,
							ButtonState::Pressed,
						)
						.moved(surface, position(to))
						.button(
							surface,
							MouseButton::Left,
							ButtonState::Released,
						)
						.moved(surface, position(IVec2::new(790, 390)));
				});
			app.update();
			app.update();
		};
		let (button, point) = middle(&mut app, "button");
		sweep(&mut app, point, point);
		clicks.get().xpect_eq(vec![button]);

		let (slider, _) = middle(&mut app, "input");
		let height =
			app.world().get::<LayoutRect>(slider).unwrap().0.center().y;
		let (track, _) = app
			.world_mut()
			.run_system_once(move |hit: SurfaceHit| {
				hit.text_line_at(surface, slider, height)
			})
			.unwrap()
			.unwrap();
		sweep(&mut app, track.center(), track.min + IVec2::splat(4));
		app.world()
			.get::<Record>(surface)
			.unwrap()
			.value
			.get("gap")
			.unwrap()
			.clone()
			.xpect_eq(Value::Int(0));

		let (mut app, surface) = scroller();
		let (scroller, _) = middle(&mut app, "div");
		let rect = app.world().get::<LayoutRect>(scroller).unwrap().0;
		let grip = IVec2::new(rect.max.x - 1, rect.min.y + 2);
		app.world_mut()
			.with_state::<PointerWriter, _>(|mut writer| {
				let position = |point: IVec2| point.as_vec2() / SCALE;
				writer
					.moved(surface, position(grip))
					.button(surface, MouseButton::Left, ButtonState::Pressed)
					.moved(surface, position(IVec2::new(grip.x, rect.max.y)))
					.button(surface, MouseButton::Left, ButtonState::Released)
					.moved(surface, position(grip));
			});
		app.update();
		app.update();
		let scroll = app
			.world()
			.get::<crate::prelude::ScrollPosition>(scroller)
			.unwrap();
		scroll.offset.y.xpect_eq(scroll.max.y);
	}
}
