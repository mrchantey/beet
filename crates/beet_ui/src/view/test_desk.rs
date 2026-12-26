//! [`Desk`], a terminal and a panel of pixels showing the two test subjects.
use super::*;
use crate::prelude::*;
use crate::render::test_host::TestHost;
use crate::style::material::MaterialStylePlugin;
use crate::style::properties::*;
use crate::style::*;
use beet_core::prelude::*;
use beet_scene::prelude::*;
use bevy::input::ButtonState;
use bevy::input::keyboard::Key;
use bevy::input::keyboard::KeyCode;
use bevy::input::keyboard::KeyboardInput;
use bevy::input::keyboard::NativeKey;
use bevy::input::mouse::MouseButton;
use bevy::input::mouse::MouseButtonInput;
use bevy::math::UVec2;
use bevy::math::Vec2;
use bevy::time::TimeUpdateStrategy;
use bevy::window::CursorMoved;

/// One world with a terminal, a panel of pixels and the two subjects, each
/// surface a session of its own.
pub(crate) struct Desk {
	pub(crate) host: TestHost,
	/// The panel.
	pub(crate) panel: Entity,
	pub(crate) echo: Entity,
	pub(crate) pattern: Entity,
}

/// Every input the subjects were sent.
#[derive(Default, Resource)]
pub(crate) struct Heard(pub(crate) Vec<SubjectInput>);

impl Desk {
	pub(crate) const TERMINAL: UVec2 = UVec2::new(50, 8);
	pub(crate) const PANEL: UVec2 = UVec2::new(240, 120);

	/// How long the world is told each frame took, past any transition's end.
	const FRAME: Duration = Duration::from_secs(1);

	/// Both surfaces, the package at each and the owner of both subjects.
	pub(crate) fn new() -> Self {
		let mut host = TestHost::sized(Self::TERMINAL);
		host.app
			.install_types::<(PixelPlugin, MaterialStylePlugin, TestSubjectPlugin)>(
			);
		host.app
			.insert_resource(TimeUpdateStrategy::ManualDuration(Self::FRAME));
		let world = host.app.world_mut();
		// a view is `100%` of its pane, a pane half its row and less tall
		// than the pattern
		world
			.global_mut()
			.get_or_init::<RuleSet>()
			.extend_rules(vec![
				Rule::class("halves").with_value(DisplayProp, Display::Flex),
				Rule::class("half")
					.with_value(Width, Length::Percent(50.))
					.with_value(Height, Length::Px(30.))
					.with_value(OverflowXProp, Overflow::Hidden)
					.with_value(OverflowYProp, Overflow::Hidden),
			]);
		world
			.entity_mut(host.host)
			.insert(SurfaceCaller(Caller::Package));
		let panel = world
			.spawn((
				PixelBuffer::new(Self::PANEL, PixelFormat::Rgb888),
				SurfaceRef::self_referential(),
				SurfaceCaller(Caller::Package),
			))
			.id();
		let subject = |key: &str| {
			(
				Subject::new(Rkey::parse(key).unwrap()),
				SubjectOwner(Caller::Package),
			)
		};
		let echo = world.spawn((EchoSubject::default(), subject("echo"))).id();
		let pattern = world.spawn((PatternSubject, subject("pattern"))).id();
		Self {
			host,
			panel,
			echo,
			pattern,
		}
	}

	/// Opens `markup` as a page of `surface`, settled.
	pub(crate) fn open(&mut self, surface: Entity, markup: &str) -> Entity {
		self.open_in(ChildOf(surface), markup)
	}

	/// Opens `markup` as a page tied to its surface by `place`, settled.
	pub(crate) fn open_in(
		&mut self,
		place: impl Bundle,
		markup: &str,
	) -> Entity {
		let world = self.host.app.world_mut();
		let body = BsxParser::body(world, markup).unwrap();
		let page = world.spawn(place).id();
		world.entity_mut(page).insert_template(body).unwrap();
		self.settle();
		page
	}

	/// The two surfaces.
	pub(crate) fn surfaces(&self) -> [Entity; 2] {
		[self.host.host, self.panel]
	}

	/// A frame for the input, one for what it moved and one to paint it.
	pub(crate) fn settle(&mut self) { (0..3).for_each(|_| self.host.step()); }

	pub(crate) fn world(&mut self) -> &mut World { self.host.app.world_mut() }

	/// The view of `subject` on `surface`.
	pub(crate) fn view(&mut self, surface: Entity, subject: Entity) -> Entity {
		self.world()
			.with_state::<(Query<(Entity, &SubjectRef)>, SurfaceQuery), _>(
				|(views, surfaces)| {
					views
						.iter()
						.find(|(view, shown)| {
							shown.subject() == subject
								&& surfaces.matches(*view, surface)
						})
						.map(|(view, _)| view)
						.unwrap()
				},
			)
	}

	/// Focuses the view of `subject` on `surface` and presses `Enter`, which
	/// takes its lease for the owner.
	pub(crate) fn take(&mut self, surface: Entity, subject: Entity) -> Entity {
		let view = self.view(surface, subject);
		self.world().entity_mut(view).insert(Focus);
		self.settle();
		self.press(surface, KeyCode::Enter, Key::Enter, "\n");
		view
	}

	/// The view holding the lease of `subject`.
	pub(crate) fn holder(&mut self, subject: Entity) -> Option<Entity> {
		self.world()
			.get::<LeaseHolder>(subject)
			.map(LeaseHolder::view)
	}

	/// Moves the pointer of `surface` to `position` and presses the left
	/// button there, or releases it.
	pub(crate) fn point(
		&mut self,
		surface: Entity,
		position: Vec2,
		state: ButtonState,
	) {
		self.world().write_message(CursorMoved {
			window: surface,
			position,
			delta: None,
		});
		self.world().write_message(MouseButtonInput {
			button: MouseButton::Left,
			state,
			window: surface,
		});
		self.settle();
	}

	/// Moves the pointer of the panel to `position`.
	pub(crate) fn hover(&mut self, position: Vec2) {
		let window = self.panel;
		self.world().write_message(CursorMoved {
			window,
			position,
			delta: None,
		});
		self.settle();
	}

	/// The input the echo and the pattern are sent from here on.
	pub(crate) fn listen(&mut self) {
		self.world().init_resource::<Heard>();
		self.host.app.add_observer(
			|ev: On<SubjectInput>, mut heard: ResMut<Heard>| {
				heard.0.push(ev.event().clone());
			},
		);
	}

	/// Takes the edges of keys heard since the last call.
	pub(crate) fn heard_keys(
		&mut self,
	) -> Vec<(KeyCode, ButtonState, Modifiers)> {
		core::mem::take(&mut self.world().resource_mut::<Heard>().0)
			.into_iter()
			.filter_map(|heard| match heard.input {
				SubjectInputKind::Key(key) => {
					Some((key.key_code, key.state, key.modifiers))
				}
				_ => None,
			})
			.collect()
	}

	/// Writes the edge of a key of `surface`, `text` what it types.
	pub(crate) fn key(
		&mut self,
		surface: Entity,
		key_code: KeyCode,
		logical_key: Key,
		text: &str,
		state: ButtonState,
	) {
		self.world().write_message(KeyboardInput {
			key_code,
			logical_key,
			state,
			text: (!text.is_empty()).then(|| text.into()),
			repeat: false,
			window: surface,
		});
	}

	/// Presses and releases a key of `surface`, settled.
	pub(crate) fn press(
		&mut self,
		surface: Entity,
		key_code: KeyCode,
		logical_key: Key,
		text: &str,
	) {
		for state in [ButtonState::Pressed, ButtonState::Released] {
			self.key(surface, key_code, logical_key.clone(), text, state);
		}
		self.settle();
	}

	pub(crate) fn tab(&mut self, surface: Entity) {
		self.press(surface, KeyCode::Tab, Key::Tab, "\t");
	}

	/// `Ctrl+]`, each key an edge of its own.
	pub(crate) fn leave(&mut self, surface: Entity) {
		self.chord(surface, &[KeyCode::ControlLeft], KeyCode::BracketRight);
	}

	/// Presses `key` of `surface` with each of `held` down, each an edge of its
	/// own, settled.
	pub(crate) fn chord(
		&mut self,
		surface: Entity,
		held: &[KeyCode],
		key: KeyCode,
	) {
		let codes = held.iter().chain([&key]);
		let edges = codes
			.clone()
			.map(|code| (*code, ButtonState::Pressed))
			.chain(codes.rev().map(|code| (*code, ButtonState::Released)))
			.collect::<Vec<_>>();
		for (code, state) in edges {
			let logical_key = match code {
				KeyCode::ControlLeft => Key::Control,
				KeyCode::AltLeft => Key::Alt,
				KeyCode::ShiftLeft => Key::Shift,
				_ => Key::Unidentified(NativeKey::Unidentified),
			};
			self.key(surface, code, logical_key, "", state);
		}
		self.settle();
	}

	/// What the echo was typed.
	pub(crate) fn typed(&mut self) -> String {
		let echo = self.echo;
		self.world().get::<EchoSubject>(echo).unwrap().typed.clone()
	}

	/// The focused element of `surface`.
	pub(crate) fn focused(&mut self, surface: Entity) -> Option<Entity> {
		self.world()
			.with_state::<(Query<Entity, With<Focus>>, SurfaceQuery), _>(
				|(focused, surfaces)| {
					focused
						.iter()
						.find(|entity| surfaces.matches(*entity, surface))
				},
			)
	}

	/// The panel as a picture.
	pub(crate) fn picture(&mut self) -> Raster {
		let panel = self.panel;
		let buffer = self.world().get::<PixelBuffer>(panel).unwrap();
		Raster::from_rgba(buffer.size(), &buffer.to_rgba()).unwrap()
	}
}
