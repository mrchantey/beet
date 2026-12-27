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
use bevy::math::UVec2;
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

	/// The two surfaces.
	pub(crate) fn surfaces(&self) -> [Entity; 2] {
		[self.host.host, self.panel]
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

	pub(crate) fn tab(&mut self, surface: Entity) {
		self.press(surface, KeyCode::Tab, Key::Tab, "\t");
	}

	/// `Ctrl+]`, each key an edge of its own.
	pub(crate) fn leave(&mut self, surface: Entity) {
		self.chord(surface, &[KeyCode::ControlLeft], KeyCode::BracketRight);
	}

	/// What the echo was typed.
	pub(crate) fn typed(&mut self) -> String {
		let echo = self.echo;
		self.world().get::<EchoSubject>(echo).unwrap().typed.clone()
	}
}
