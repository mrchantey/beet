//! `Slider`: the ranged numeric control, an `<input type="range">` bound to
//! a document field.
//!
//! The browser draws its own range input, its track and thumb repainted in
//! the theme's colors by `browser_overrides.css`, so it wears the theme
//! rather than the browser's accent. A surface Beet paints draws it as a track
//! of characters with a thumb (the decorator's marker, as a checkbox's `[x]` is),
//! which the arrow keys and Home/End step while it is focused and a press or
//! a drag along the track sets ([`SliderPlugin`]).
//!
//! The value keeps its kind, as a [`NumberField`]'s does: an integer field
//! stays an integer, whichever surface moved it ([`RangeInput::write`]). Its
//! default [`WritePolicy`] is [`Input`](WritePolicy::Input), landing every
//! step of a drag so a preview follows it.
use crate::prelude::*;
use beet_core::prelude::*;
#[cfg(feature = "surface_input")]
use bevy::math::IVec2;

/// A ranged `<input type="range">`, optionally bound to a document field.
///
/// `min`, `max` and `step` are the browser's attributes, omitted when unset,
/// which a browser and the terminal both read as `0`, `100` and `1`. `write`
/// is when an edit lands in the bound field, [`Input`](WritePolicy::Input)
/// when unset, so a drag redraws whatever reads the field as it moves.
///
/// `<Slider field={FieldRef::new("gap")} min=0.0 max=0.5 step=0.005/>`
#[template]
pub fn Slider(
	name: Option<String>,
	field: Option<FieldRef>,
	write: Option<WritePolicy>,
	min: Option<f64>,
	max: Option<f64>,
	step: Option<f64>,
) -> impl Bundle {
	let number = |value: Option<f64>| value.map(|value| value.to_string());
	rsx! {
		<input
			type="range"
			{Classes::new([classes::SLIDER])}
			{SliderInput}
			{field}
			{write}
			{Attribute::bundle_option("name", name)}
			{Attribute::bundle_option("min", number(min))}
			{Attribute::bundle_option("max", number(max))}
			{Attribute::bundle_option("step", number(step))}
		/>
	}
}

/// Marks a [`Slider`]'s `<input>`, the control a painted surface's keys and
/// pointer drive. Never typed into: its keys step it.
#[derive(Debug, Default, Clone, Copy, Reflect, Component)]
#[reflect(Component, Default)]
#[require(NoTextEntry)]
pub struct SliderInput;

/// The terminal's slider interaction: the arrow keys and Home/End step a
/// focused [`SliderInput`], and a press on its track sets it to the cell
/// pressed, following the pointer until the release.
///
/// The browser's range input owns all of this natively, so the plugin is
/// the terminal's alone.
#[cfg(feature = "surface_input")]
#[derive(Default)]
pub struct SliderPlugin;

#[cfg(feature = "surface_input")]
impl Plugin for SliderPlugin {
	fn build(&self, app: &mut App) {
		app.install_types::<bevy::input::InputPlugin>()
			.add_observer(press_slider)
			.add_systems(
				Update,
				(step_focused_slider, drag_slider.after(PointerInputSet)),
			);
	}
}

/// A [`SliderInput`] following a held press, from the surface whose pointer
/// pressed it, along the line the press landed on.
#[cfg(feature = "surface_input")]
#[derive(Debug, Clone, Copy, Component)]
struct SliderDrag {
	/// The surface entity, whose [`Pointer`] is the one pressing.
	surface: Entity,
	/// The height the press landed at, on the line its track painted.
	height: i32,
}

/// The reads and writes every slider interaction shares: a slider's bounds,
/// where it painted, and the write of its new value.
#[cfg(feature = "surface_input")]
#[derive(SystemParam)]
struct SliderQuery<'w, 's> {
	params: ParamSet<
		'w,
		's,
		(
			SurfaceHit<'w, 's>,
			ElementQuery<'w, 's>,
			Query<'w, 's, &'static mut Value>,
		),
	>,
}

#[cfg(feature = "surface_input")]
impl SliderQuery<'_, '_> {
	/// The bounds of the range input `entity` is.
	fn bounds(&mut self, entity: Entity) -> Option<RangeInput> {
		self.params
			.p1()
			.get(entity)
			.ok()
			.and_then(|view| RangeInput::of(&view))
	}

	/// Set `entity` to the value under `point` of its track, on the line of it
	/// painted at that height of `surface`.
	fn set_at(&mut self, surface: Entity, entity: Entity, point: IVec2) {
		let Some(bounds) = self.bounds(entity) else {
			return;
		};
		let Some((track, thumb)) =
			self.params.p0().text_line_at(surface, entity, point.y)
		else {
			return;
		};
		// the thumb is a character wide, its middle where the pointer is
		let travel = track.width() - thumb as i32;
		let fraction = match travel > 0 {
			true => {
				let along = (point.x - track.min.x) as f64 + 0.5;
				(along - thumb as f64 / 2.) / travel as f64
			}
			false => 0.,
		};
		if let Ok(value) = self.params.p2().get_mut(entity) {
			bounds.write(value, bounds.at_fraction(fraction));
		};
	}

	/// Move `entity` as `key` says: by steps, or to an end.
	fn step(&mut self, entity: Entity, key: SliderKey) {
		let Some(bounds) = self.bounds(entity) else {
			return;
		};
		let mut values = self.params.p2();
		let Ok(value) = values.get_mut(entity) else {
			return;
		};
		let number = match key {
			SliderKey::Step(steps) => bounds.stepped(Some(&value), steps),
			SliderKey::Min => bounds.min,
			SliderKey::Max => bounds.max,
		};
		bounds.write(value, number);
	}
}

/// What a key does to a focused slider.
#[cfg(feature = "surface_input")]
#[derive(Debug, Clone, Copy)]
enum SliderKey {
	/// Move by this many steps.
	Step(i32),
	/// Jump to the track's start.
	Min,
	/// Jump to the track's end.
	Max,
}

#[cfg(feature = "surface_input")]
impl SliderKey {
	/// The slider key `key` is, as a browser's range input reads it: the
	/// arrows step, Home and End jump to the ends.
	fn of(key: &bevy::input::keyboard::Key) -> Option<Self> {
		use bevy::input::keyboard::Key;
		match key {
			Key::ArrowRight | Key::ArrowUp => Some(Self::Step(1)),
			Key::ArrowLeft | Key::ArrowDown => Some(Self::Step(-1)),
			Key::Home => Some(Self::Min),
			Key::End => Some(Self::Max),
			_ => None,
		}
	}
}

/// System: a slider key pressed on a surface steps the slider focused there.
#[cfg(feature = "surface_input")]
fn step_focused_slider(
	mut keys: MessageReader<bevy::input::keyboard::KeyboardInput>,
	focused: Query<Entity, (With<Focus>, With<SliderInput>)>,
	surfaces: SurfaceQuery,
	mut sliders: SliderQuery,
) {
	let pressed = keys
		.read()
		.filter(|key| key.state == bevy::input::ButtonState::Pressed)
		.filter_map(|key| {
			SliderKey::of(&key.logical_key).map(|step| (key.window, step))
		})
		.collect::<Vec<_>>();
	for entity in focused.iter() {
		for (_, key) in pressed
			.iter()
			.filter(|(window, _)| surfaces.matches(entity, *window))
		{
			sliders.step(entity, *key);
		}
	}
}

/// Observer: a pointer pressing a slider's track sets it to the point pressed
/// and holds it, so the drag that follows moves it. An activation with no
/// pointer position (Enter, which presses with the control itself) sets
/// nothing.
#[cfg(feature = "surface_input")]
fn press_slider(
	ev: On<PointerDown>,
	sliders_marked: Query<(), With<SliderInput>>,
	pointers: Query<&crate::input::Pointer>,
	mut sliders: SliderQuery,
	mut commands: Commands,
) {
	let entity = ev.event_target();
	if !sliders_marked.contains(entity) {
		return;
	}
	let Some(point) = pointers
		.get(ev.pointer)
		.ok()
		.and_then(|pointer| pointer.position)
		.map(|position| position.as_ivec2())
	else {
		return;
	};
	sliders.set_at(ev.pointer, entity, point);
	commands.entity(entity).insert(SliderDrag {
		surface: ev.pointer,
		height: point.y,
	});
}

/// System: a held slider follows its pointer along its track until the
/// release, which lets it go.
#[cfg(feature = "surface_input")]
fn drag_slider(
	mut buttons: MessageReader<bevy::input::mouse::MouseButtonInput>,
	drags: Populated<(Entity, &SliderDrag)>,
	moved: Query<&crate::input::Pointer, Changed<crate::input::Pointer>>,
	mut sliders: SliderQuery,
	mut commands: Commands,
) {
	let released = buttons
		.read()
		.filter(|button| button.state == bevy::input::ButtonState::Released)
		.map(|button| button.window)
		.collect::<HashSet<_>>();
	for (entity, drag) in drags.iter() {
		if let Some(position) = moved
			.get(drag.surface)
			.ok()
			.and_then(|pointer| pointer.position)
		{
			let point = IVec2::new(position.x as i32, drag.height);
			sliders.set_at(drag.surface, entity, point);
		}
		if released.contains(&drag.surface) {
			commands.entity(entity).try_remove::<SliderDrag>();
		}
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use crate::widgets::test_ext;
	use beet_core::prelude::*;

	/// The control carries only the bounds it is given, as a browser's range.
	#[beet_core::test]
	fn renders_a_range_with_its_bounds() {
		test_ext::render_html(
			rsx! { <Slider name="gap" min=0.0 max=0.5 step=0.01/> },
		)
		.xpect_contains("type=\"range\"")
		.xpect_contains("min=\"0\"")
		.xpect_contains("max=\"0.5\"")
		.xpect_contains("step=\"0.01\"");
	}

	/// The bound value is the served value, so a browser's thumb starts
	/// where the document says.
	#[beet_core::test]
	fn serves_the_bound_value() {
		let mut world = test_ext::form_world();
		let root = world
			.spawn_template(rsx! {
				<div><Slider field={FieldRef::new("gap")} max=10.0/></div>
			})
			.unwrap()
			.id();
		world
			.entity_mut(root)
			.insert(Record::inline(value!({ "gap": 3 })));
		world.update_local();
		test_ext::render_world(&mut world, root).xpect_contains("value=\"3\"");
	}

	/// The terminal paints the value as a thumb along a track.
	#[beet_core::test]
	fn paints_a_track_with_a_thumb() {
		let render = |value: i64| {
			test_ext::render_charcell(
				40,
				Record::inline(value!({ "gap": value })),
				rsx! { <div><Slider field={FieldRef::new("gap")}/></div> },
			)
		};
		render(0).xpect_contains("●───");
		render(100).xpect_contains("━━━●");
	}

	#[cfg(feature = "tui")]
	mod tui {
		use crate::prelude::*;
		use crate::render::charcell::test_host::TestHost;
		use crate::widgets::test_ext;
		use beet_core::prelude::*;
		use bevy::ecs::system::RunSystemOnce;

		/// A slider over `{ "gap": 50 }` in steps of 10, focused on a live
		/// `App`, returning `(app, window, document root, slider)`.
		fn focused() -> (App, Entity, Entity, Entity) {
			let mut app = test_ext::form_app();
			let root = app
				.world_mut()
				.spawn_template(rsx! {
					<div><Slider field={FieldRef::new("gap")} step=10.0/></div>
				})
				.unwrap()
				.id();
			app.world_mut()
				.entity_mut(root)
				.insert(Record::inline(value!({ "gap": 50 })));
			app.update();
			let (window, slider) = test_ext::focus_element(&mut app, "input");
			(app, window, root, slider)
		}

		fn gap(app: &App, root: Entity) -> Value {
			app.world()
				.get::<Record>(root)
				.unwrap()
				.value
				.get("gap")
				.unwrap()
				.clone()
		}

		/// The arrows step a focused slider and Home/End jump to its ends,
		/// keeping the integer it holds; a typed digit is no edit.
		#[beet_core::test]
		fn keys_step_the_bound_value() {
			use bevy::input::keyboard::Key;
			let (mut app, window, root, _) = focused();
			test_ext::press_key(&mut app, window, Key::ArrowRight);
			gap(&app, root).xpect_eq(Value::Int(60));
			test_ext::press_key(&mut app, window, Key::ArrowDown);
			test_ext::press_key(&mut app, window, Key::ArrowDown);
			gap(&app, root).xpect_eq(Value::Int(40));
			test_ext::type_text(&mut app, window, "7");
			gap(&app, root).xpect_eq(Value::Int(40));
			test_ext::press_key(&mut app, window, Key::End);
			gap(&app, root).xpect_eq(Value::Int(100));
			test_ext::press_key(&mut app, window, Key::Home);
			gap(&app, root).xpect_eq(Value::Int(0));
		}

		/// A press on the track sets the value at the cell pressed, and a
		/// drag carries it along until the release lets it go.
		#[beet_core::test]
		fn a_press_and_drag_set_the_value() {
			let mut host = TestHost::sized(bevy::math::UVec2::new(40, 4));
			host.spawn_content((
				Record::inline(value!({ "gap": 50 })),
				rsx! { <div><Slider field={FieldRef::new("gap")} step=10.0/></div> },
			));
			host.step();
			host.step();
			let surface = host.host;
			let (slider, (start, end)) = host
				.app
				.world_mut()
				.run_system_once(
					move |elements: ElementQuery, hit: SurfaceHit| {
						let slider = elements
							.iter()
							.find(|view| view.tag() == "input")
							.map(|view| view.entity)
							.unwrap();
						let (track, _) =
							hit.text_line_at(surface, slider, 0).unwrap();
						(slider, (track.min.x, track.max.x - 1))
					},
				)
				.unwrap();
			let gap = |host: &TestHost| {
				host.app
					.world()
					.get::<Record>(surface)
					.unwrap()
					.value
					.get("gap")
					.unwrap()
					.clone()
			};
			// an SGR mouse event at the 0-indexed cell: a press, a drag or a
			// release of the left button
			let mouse = |code: u32, column: i32, end: char| {
				format!("\x1b[<{code};{};1{end}", column + 1).into_bytes()
			};
			host.send_input(&mouse(0, start, 'M'));
			host.step();
			host.step();
			gap(&host).xpect_eq(Value::Int(0));
			host.send_input(&mouse(32, end, 'M'));
			host.step();
			host.step();
			gap(&host).xpect_eq(Value::Int(100));
			host.send_input(&mouse(0, end, 'm'));
			host.step();
			host.app
				.world()
				.entity(slider)
				.contains::<super::super::SliderDrag>()
				.xpect_false();
		}
	}
}
