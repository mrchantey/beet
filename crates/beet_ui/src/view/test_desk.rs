//! [`Desk`], the two test subjects on a terminal and a panel of pixels.
use super::two_surfaces::TwoSurfaces;
use super::*;
use crate::prelude::*;
use crate::style::properties::*;
use crate::style::*;
use beet_core::prelude::*;
use bevy::input::ButtonState;
use bevy::input::keyboard::Key;
use bevy::input::keyboard::KeyCode;
use bevy::input::keyboard::NativeKey;
use bevy::math::UVec2;
use bevy::math::Vec2;
use bevy::time::TimeUpdateStrategy;

/// The two subjects on a bench of two surfaces, their owner at both.
#[derive(Deref, DerefMut)]
pub(crate) struct Desk {
	#[deref]
	surfaces: TwoSurfaces,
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
		let mut surfaces = TwoSurfaces::new(Self::TERMINAL, Self::PANEL);
		surfaces
			.host
			.app
			.install_types::<TestSubjectPlugin>()
			.insert_resource(TimeUpdateStrategy::ManualDuration(Self::FRAME));
		let world = surfaces.world();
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
		let subject = |key: &str| {
			(
				Subject::new(Rkey::parse(key).unwrap()),
				SubjectOwner(Caller::Package),
			)
		};
		let echo = world.spawn((EchoSubject::default(), subject("echo"))).id();
		let pattern = world.spawn((PatternSubject, subject("pattern"))).id();
		Self {
			surfaces,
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
		let page = self.spawn_page(place, markup);
		self.settle();
		page
	}

	/// The two surfaces.
	pub(crate) fn surfaces(&self) -> [Entity; 2] {
		[self.host.host, self.panel]
	}

	/// A frame for the input, one for what it moved and one to paint it.
	pub(crate) fn settle(&mut self) { (0..3).for_each(|_| self.host.step()); }

	/// The view of `subject` on `surface`.
	pub(crate) fn view(&mut self, surface: Entity, subject: Entity) -> Entity {
		self.find_where::<SubjectRef>(surface, |shown| {
			shown.subject() == subject
		})
		.unwrap()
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

	/// Moves the pointer of `surface` to `position` and presses the left
	/// button there, or releases it.
	pub(crate) fn point(
		&mut self,
		surface: Entity,
		position: Vec2,
		state: ButtonState,
	) {
		self.move_to(surface, position);
		self.button(surface, state);
		self.settle();
	}

	/// Moves the pointer of the panel to `position`.
	pub(crate) fn hover(&mut self, position: Vec2) {
		let panel = self.panel;
		self.move_to(panel, position);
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
		self.find::<Focus>(surface)
	}
}
