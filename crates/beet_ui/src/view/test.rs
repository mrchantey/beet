//! Views of the two test subjects on a terminal and a pixel surface: painted
//! where their boxes are, typed into through the lease, watched from another
//! surface and found again by a new page.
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
use bevy::input::mouse::MouseButton;
use bevy::input::mouse::MouseButtonInput;
use bevy::math::IRect;
use bevy::math::URect;
use bevy::math::UVec2;
use bevy::math::Vec2;
use bevy::window::CursorMoved;


/// Two panes in a row, each clipping what it holds, then a button.
const PANES: &str = r#"
<div class="panes">
	<div class="pane"><EchoView {View{subject:"echo"}}/></div>
	<div class="pane"><PatternView aria-label="pattern" {View{subject:"pattern"}}>gone</PatternView></div>
</div>
<button>after</button>
"#;

/// One world with a terminal, a panel of pixels and the two subjects, each
/// surface a session of its own.
struct Desk {
	host: TestHost,
	/// The panel.
	panel: Entity,
	echo: Entity,
	pattern: Entity,
}

/// Every input the subjects were sent.
#[derive(Default, Resource)]
struct Heard(Vec<SubjectInput>);

impl Desk {
	const TERMINAL: UVec2 = UVec2::new(50, 8);
	const PANEL: UVec2 = UVec2::new(240, 120);

	/// Both surfaces, the package at each and the owner of both subjects.
	fn new() -> Self {
		let mut host = TestHost::sized(Self::TERMINAL);
		host.app
			.install_types::<(PixelPlugin, MaterialStylePlugin, TestSubjectPlugin)>(
			);
		let world = host.app.world_mut();
		// a view is `100%` of its pane, a pane half its row and less tall
		// than the pattern
		world
			.global_mut()
			.get_or_init::<RuleSet>()
			.extend_rules(vec![
				Rule::class("panes").with_value(DisplayProp, Display::Flex),
				Rule::class("pane")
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
	fn open(&mut self, surface: Entity, markup: &str) -> Entity {
		self.open_in(ChildOf(surface), markup)
	}

	/// Opens `markup` as a page tied to its surface by `place`, settled.
	fn open_in(&mut self, place: impl Bundle, markup: &str) -> Entity {
		let world = self.host.app.world_mut();
		let body = BsxParser::body(world, markup).unwrap();
		let page = world.spawn(place).id();
		world.entity_mut(page).insert_template(body).unwrap();
		self.settle();
		page
	}

	/// The two surfaces.
	fn surfaces(&self) -> [Entity; 2] { [self.host.host, self.panel] }

	/// A frame for the input, one for what it moved and one to paint it.
	fn settle(&mut self) { (0..3).for_each(|_| self.host.step()); }

	fn world(&mut self) -> &mut World { self.host.app.world_mut() }

	/// The view of `subject` on `surface`.
	fn view(&mut self, surface: Entity, subject: Entity) -> Entity {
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
	fn take(&mut self, surface: Entity, subject: Entity) -> Entity {
		let view = self.view(surface, subject);
		self.world().entity_mut(view).insert(Focus);
		self.settle();
		self.press(surface, KeyCode::Enter, Key::Enter, "\n");
		view
	}

	/// The view holding the lease of `subject`.
	fn holder(&mut self, subject: Entity) -> Option<Entity> {
		self.world()
			.get::<LeaseHolder>(subject)
			.map(LeaseHolder::view)
	}

	/// Moves the pointer of `surface` to `position` and presses the left
	/// button there, or releases it.
	fn point(&mut self, surface: Entity, position: Vec2, state: ButtonState) {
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
	fn hover(&mut self, position: Vec2) {
		let window = self.panel;
		self.world().write_message(CursorMoved {
			window,
			position,
			delta: None,
		});
		self.settle();
	}

	/// The input the echo and the pattern are sent from here on.
	fn listen(&mut self) {
		self.world().init_resource::<Heard>();
		self.host.app.add_observer(
			|ev: On<SubjectInput>, mut heard: ResMut<Heard>| {
				heard.0.push(ev.event().clone());
			},
		);
	}

	/// Takes the edges of keys heard since the last call.
	fn heard_keys(&mut self) -> Vec<(KeyCode, ButtonState, Modifiers)> {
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
	fn key(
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
	fn press(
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

	fn tab(&mut self, surface: Entity) {
		self.press(surface, KeyCode::Tab, Key::Tab, "\t");
	}

	/// `Ctrl+]`, each key an edge of its own.
	fn leave(&mut self, surface: Entity) {
		let control = (KeyCode::ControlLeft, Key::Control);
		let bracket = (KeyCode::BracketRight, Key::Character("]".into()));
		let edges = [
			(&control, ButtonState::Pressed),
			(&bracket, ButtonState::Pressed),
			(&bracket, ButtonState::Released),
			(&control, ButtonState::Released),
		];
		for ((code, key), state) in edges {
			self.key(surface, *code, key.clone(), "", state);
		}
		self.settle();
	}

	/// What the echo was typed.
	fn typed(&mut self) -> String {
		let echo = self.echo;
		self.world().get::<EchoSubject>(echo).unwrap().typed.clone()
	}

	/// The focused element of `surface`.
	fn focused(&mut self, surface: Entity) -> Option<Entity> {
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
	fn picture(&mut self) -> Raster {
		let panel = self.panel;
		let buffer = self.world().get::<PixelBuffer>(panel).unwrap();
		Raster::from_rgba(buffer.size(), &buffer.to_rgba()).unwrap()
	}
}

/// Each view paints its subject in its own box, clipped by its pane: cells on
/// a terminal and as glyphs on a panel, pixels on a panel and, on a terminal
/// with no graphics, a line saying what is there.
#[beet_core::test]
fn paints_cells_and_pixels_on_both_surfaces() {
	let mut desk = Desk::new();
	for surface in desk.surfaces() {
		desk.open(surface, PANES);
	}
	let echo = desk.echo;
	desk.world().get_mut::<EchoSubject>(echo).unwrap().typed =
		"hello world, again".into();
	desk.settle();
	desk.host.frame_plain().xpect_snapshot();
	desk.picture().xpect_file_snapshot_as("panes");
}

/// `Tab` typed into the focused view holding the lease reaches its subject and
/// moves no focus, and `Ctrl+]` leaves the view, where `Tab` steps on past it.
#[beet_core::test]
fn takes_every_key_but_the_one_that_leaves() {
	let mut desk = Desk::new();
	for surface in desk.surfaces() {
		desk.open(surface, PANES);
	}
	for surface in desk.surfaces() {
		let echo = desk.echo;
		let view = desk.take(surface, echo);
		desk.holder(echo).xpect_eq(Some(view));
		// the press that took it was the page's
		desk.typed().xpect_eq("");
		desk.press(surface, KeyCode::KeyA, Key::Character("a".into()), "a");
		desk.tab(surface);
		desk.press(surface, KeyCode::Enter, Key::Enter, "\n");
		desk.typed().xpect_eq("a\\t\\n");
		desk.focused(surface).xpect_eq(Some(view));

		desk.leave(surface);
		desk.focused(surface).xpect_none();
		desk.holder(echo).xpect_eq(Some(view));
		desk.tab(surface);
		let next = desk.view(surface, desk.pattern);
		desk.focused(surface).xpect_eq(Some(next));
		desk.typed().xpect_eq("a\\t\\n");
		desk.world()
			.get_mut::<EchoSubject>(echo)
			.unwrap()
			.typed
			.clear();
	}
}

/// A document keeps what it claims on its views, ie the step to the next one,
/// and gives the subject back what it unbinds.
#[beet_core::test]
fn keeps_what_the_document_claims() {
	let mut desk = Desk::new();
	desk.world()
		.global_mut()
		.get_or_init::<RuleSet>()
		.extend_rules([Rule::new()
			.with_selector(Selector::state(View::HOLDS_LEASE))
			.with_value(FocusNext, ControlBinding::new("F6"))
			.with_value(LeaveView, Binding::default())]);
	let surface = desk.host.host;
	desk.open(surface, PANES);
	let (echo, pattern) = (desk.echo, desk.pattern);
	let view = desk.take(surface, echo);
	desk.listen();
	desk.leave(surface);
	desk.focused(surface).xpect_eq(Some(view));
	desk.heard_keys().xpect_eq(vec![
		(KeyCode::ControlLeft, ButtonState::Pressed, Modifiers::CTRL),
		(KeyCode::BracketRight, ButtonState::Pressed, Modifiers::CTRL),
		(
			KeyCode::BracketRight,
			ButtonState::Released,
			Modifiers::CTRL,
		),
		(
			KeyCode::ControlLeft,
			ButtonState::Released,
			Modifiers::empty(),
		),
	]);
	desk.press(surface, KeyCode::F6, Key::F6, "");
	desk.heard_keys().xpect_eq(vec![]);
	let next = desk.view(surface, pattern);
	desk.focused(surface).xpect_eq(Some(next));
}

/// Keys typed through a terminal's own bytes, `Ctrl+]` among them, and a
/// paste, which arrives whole.
#[beet_core::test]
fn a_terminal_types_and_pastes() {
	let mut desk = Desk::new();
	let surface = desk.host.host;
	desk.open(surface, PANES);
	let echo = desk.echo;
	desk.take(surface, echo);
	desk.host.send_input(b"ls\t");
	desk.settle();
	desk.host.send_input(b"\x1b[200~one\r\ntwo\x1b[201~");
	desk.settle();
	desk.typed().xpect_eq("ls\\tone\ntwo");
	// a paste keeps its place among the keys of the same read
	desk.host.send_input(b"a\x1b[200~b\x1b[201~c");
	desk.settle();
	desk.typed().xpect_eq("ls\\tone\ntwoabc");
	// what follows the key that leaves, in the same read, is the page's
	desk.host.send_input(b"\x1dq\x1b[200~pasted\x1b[201~");
	desk.settle();
	desk.typed().xpect_eq("ls\\tone\ntwoabc");
	desk.focused(surface).xpect_none();
}

/// A view on a second surface watches, whichever of the two surfaces it is:
/// it sends nothing, and only the owner takes the lease there, which moves it.
#[beet_core::test]
fn a_second_surface_watches() {
	let [terminal, panel] = [0, 1];
	watches(terminal, panel);
	watches(panel, terminal);
}

/// The surface numbered `second` watches the one numbered `first`.
fn watches(first: usize, second: usize) {
	let mut desk = Desk::new();
	let [first, second] = [first, second].map(|index| desk.surfaces()[index]);
	desk.world()
		.entity_mut(second)
		.insert(SurfaceCaller(Caller::Anonymous));
	for surface in desk.surfaces() {
		desk.open(surface, PANES);
	}
	let echo = desk.echo;
	let held = desk.take(first, echo);
	// focused, pressed and typed into, it stays a watcher
	let watching = desk.take(second, echo);
	desk.focused(second).xpect_eq(Some(watching));
	desk.listen();
	desk.press(second, KeyCode::KeyB, Key::Character("b".into()), "b");
	for input in crate::input::paste_inputs("pasted", second) {
		desk.world().write_message(input);
	}
	desk.point(second, Vec2::ONE, ButtonState::Pressed);
	desk.point(second, Vec2::ONE, ButtonState::Released);
	desk.world().resource::<Heard>().0.len().xpect_eq(0);
	desk.holder(echo).xpect_eq(Some(held));
	// refused where it is asked for, not where the control is drawn
	desk.world()
		.with_state::<LeaseQuery, _>(|mut leases| {
			leases.take(watching, &Caller::Anonymous)
		})
		.unwrap_err()
		.to_string()
		.xpect_contains("is its owner's");
	desk.settle();
	desk.holder(echo).xpect_eq(Some(held));

	// the owner there moves it, and both paint what it is typed
	desk.world()
		.entity_mut(second)
		.insert(SurfaceCaller(Caller::Package));
	desk.take(second, echo).xpect_eq(watching);
	desk.holder(echo).xpect_eq(Some(watching));
	desk.press(second, KeyCode::KeyB, Key::Character("b".into()), "b");
	desk.press(first, KeyCode::KeyC, Key::Character("c".into()), "c");
	desk.typed().xpect_eq("b");
	desk.host.frame_plain().xpect_starts_with("b");
}

/// A lease stands only while the owner is at its view's surface: another
/// caller there, the page shown on another surface and a surface closed each
/// free it before a key typed after reaches the subject.
#[beet_core::test]
fn a_lease_leaves_with_its_owner() {
	let mut desk = Desk::new();
	let [first, second] = desk.surfaces();
	let echo = desk.echo;
	desk.world()
		.entity_mut(second)
		.insert(SurfaceCaller(Caller::Anonymous));
	// a page of its own beside its surface, as a router binds one
	desk.world().entity_mut(first).remove::<SurfaceRef>();
	let page = desk.open_in(SurfaceRef(first), PANES);
	let view = desk.take(first, echo);
	desk.holder(echo).xpect_eq(Some(view));
	let size = desk.world().get::<OfferedSize>(echo).cloned();

	let types_nothing = |desk: &mut Desk, surface| {
		desk.key(
			surface,
			KeyCode::KeyA,
			Key::Character("a".into()),
			"a",
			ButtonState::Pressed,
		);
		desk.settle();
		desk.holder(echo).xpect_none();
		desk.typed().xpect_eq("");
		desk.world()
			.get::<OfferedSize>(echo)
			.cloned()
			.xpect_eq(size.clone());
	};
	// someone else signs in
	desk.world()
		.entity_mut(first)
		.insert(SurfaceCaller(Caller::Anonymous));
	types_nothing(&mut desk, first);

	// the page is shown to someone else
	desk.world()
		.entity_mut(first)
		.insert(SurfaceCaller(Caller::Package));
	desk.take(first, echo);
	desk.holder(echo).xpect_eq(Some(view));
	desk.world().entity_mut(second).remove::<SurfaceRef>();
	desk.world().entity_mut(page).insert(SurfaceRef(second));
	types_nothing(&mut desk, second);

	// the surface closes, its page left behind
	desk.world().entity_mut(page).insert(SurfaceRef(first));
	desk.settle();
	desk.take(first, echo);
	desk.holder(echo).xpect_eq(Some(view));
	desk.world().entity_mut(first).despawn();
	desk.settle();
	desk.world().get_entity(view).unwrap();
	desk.holder(echo).xpect_none();
}

/// A view named again, or a subject, keeps the lease it held.
#[beet_core::test]
fn naming_the_same_subject_keeps_the_lease() {
	let mut desk = Desk::new();
	let (surface, echo) = (desk.panel, desk.echo);
	desk.open(surface, PANES);
	let view = desk.take(surface, echo);
	let named = desk.world().get::<View>(view).unwrap().clone();
	desk.world().entity_mut(view).insert(named);
	let subject = desk.world().get::<Subject>(echo).unwrap().clone();
	desk.world().entity_mut(echo).insert(subject);
	desk.settle();
	desk.holder(echo).xpect_eq(Some(view));
}

/// Rules meant for every focused element, and the defaults of a page a view is
/// the whole of, keep no key from its subject.
#[beet_core::test]
fn takes_keys_no_claim_of_its_own_keeps() {
	let mut desk = Desk::new();
	desk.world()
		.global_mut()
		.get_or_init::<RuleSet>()
		.extend_rules([Rule::new()
			.with_selector(Selector::state(ElementState::Focused))
			.with_value(Activate, ControlBinding::new("Space"))]);
	let (surface, echo) = (desk.panel, desk.echo);
	desk.world().entity_mut(surface).remove::<SurfaceRef>();
	let view = desk
		.world()
		.spawn((
			EchoView,
			View::new(Rkey::parse("echo").unwrap()),
			SurfaceRef(surface),
			Focus,
		))
		.id();
	desk.settle();
	desk.press(surface, KeyCode::Space, Key::Space, " ");
	desk.holder(echo).xpect_eq(Some(view));
	desk.press(surface, KeyCode::Space, Key::Space, " ");
	desk.tab(surface);
	desk.typed().xpect_eq(" \\t");
	desk.focused(surface).xpect_eq(Some(view));
}

/// A modifier held through the key that leaves a view is held on the page too.
#[beet_core::test]
fn a_modifier_held_as_a_view_is_left_is_the_pages() {
	#[derive(Default, Resource)]
	struct Chords(Vec<String>);
	let mut desk = Desk::new();
	let (surface, echo) = (desk.panel, desk.echo);
	desk.open(surface, PANES);
	desk.take(surface, echo);
	desk.world().init_resource::<Chords>();
	desk.host.app.add_observer(
		|ev: On<KeyChord>, mut chords: ResMut<Chords>| {
			chords.0.push(ev.key.to_string());
		},
	);
	for (code, key) in [
		(KeyCode::ControlLeft, Key::Control),
		(KeyCode::BracketRight, Key::Character("]".into())),
		(KeyCode::KeyZ, Key::Character("z".into())),
	] {
		desk.key(surface, code, key, "", ButtonState::Pressed);
		desk.settle();
	}
	desk.world()
		.resource::<Chords>()
		.0
		.contains(&"z".to_string())
		.xpect_true();
	desk.typed().xpect_eq("");
}

/// Ending is the lease's right: the view holding it ends its subject and no
/// other does, and only its owner asks.
#[beet_core::test]
fn the_lease_ends_its_subject() {
	let mut desk = Desk::new();
	let (surface, echo) = (desk.panel, desk.echo);
	desk.open(surface, PANES);
	let view = desk.view(surface, echo);
	let end = |desk: &mut Desk, caller: Caller| {
		desk.world().with_state::<LeaseQuery, _>(|mut leases| {
			leases.end(view, &caller).map_err(|err| err.to_string())
		})
	};
	end(&mut desk, Caller::Package)
		.unwrap_err()
		.xpect_contains("holds no lease");
	desk.take(surface, echo);
	end(&mut desk, Caller::Anonymous)
		.unwrap_err()
		.xpect_contains("is its owner's");
	desk.world().get_entity(echo).unwrap();
	end(&mut desk, Caller::Package).unwrap();
	desk.settle();
	desk.world().get_entity(echo).is_err().xpect_true();
	desk.world().get_entity(view).unwrap();
}

/// A subject with nothing to show yet is offered a size in the unit its empty
/// content counts.
#[beet_core::test]
fn offers_a_size_before_there_is_content() {
	let mut desk = Desk::new();
	let (surface, pattern) = (desk.panel, desk.pattern);
	desk.world()
		.global_mut()
		.get_or_init::<RuleSet>()
		.extend_rules([Rule::new()
			.with_selector(Selector::state(View::ANY))
			.with_value(Height, Length::Percent(100.))]);
	desk.world()
		.entity_mut(pattern)
		.insert(PixelFrame::filled(UVec2::ZERO, [0; 4]));
	desk.open(surface, PANES);
	desk.take(surface, pattern);
	desk.world()
		.get::<OfferedSize>(pattern)
		.unwrap()
		.0
		.xpect_eq(UVec2::new(120, 30));
}

/// Despawning a page leaves its subjects running and frees their leases, and
/// a new page's views find them again, on either surface.
#[beet_core::test]
fn a_new_page_finds_the_subjects() {
	for index in [0, 1] {
		finds_again(index);
	}
}

/// A second page of the surface numbered `index` finds what the first showed.
fn finds_again(index: usize) {
	let mut desk = Desk::new();
	let (echo, pattern) = (desk.echo, desk.pattern);
	let surface = desk.surfaces()[index];
	let page = desk.open(surface, PANES);
	desk.take(surface, echo);
	desk.press(surface, KeyCode::KeyA, Key::Character("a".into()), "a");
	desk.world().entity_mut(page).despawn();
	desk.settle();
	desk.holder(echo).xpect_none();
	desk.world().get_entity(pattern).unwrap();
	desk.typed().xpect_eq("a");

	desk.open(surface, PANES);
	if index == 0 {
		desk.host.frame_plain().xpect_starts_with("a");
	}
	desk.view(surface, pattern);
	let view = desk.take(surface, echo);
	desk.holder(echo).xpect_eq(Some(view));
}

/// A view whose subject is gone says so, showing its own children, and finds
/// the subject that comes back under its key.
#[beet_core::test]
fn a_view_outlives_its_subject() {
	let mut desk = Desk::new();
	let (surface, pattern) = (desk.host.host, desk.pattern);
	desk.open(surface, PANES);
	let view = desk.take(surface, pattern);
	let is_gone = |desk: &mut Desk| {
		desk.world()
			.get::<ElementStateMap>(view)
			.unwrap()
			.contains(&View::NO_SUBJECT)
	};
	is_gone(&mut desk).xpect_false();
	desk.host.frame_plain().xpect_contains("[pixels]");
	desk.world().entity_mut(pattern).despawn();
	desk.settle();
	is_gone(&mut desk).xpect_true();
	desk.world()
		.entity(view)
		.contains::<LeaseHolderOf>()
		.xpect_false();
	desk.host
		.frame_plain()
		.xpect_contains("gone")
		.xnot()
		.xpect_contains("[pixels]");
	desk.world().spawn((
		PatternSubject,
		Subject::new(Rkey::parse("pattern").unwrap()),
	));
	desk.settle();
	is_gone(&mut desk).xpect_false();
	desk.host.frame_plain().xpect_contains("[pixels]");
}

/// The focus of a view whose subject goes passes to a live view of its own
/// surface, one holding its lease ahead of an older one, and stays put once
/// none is left.
#[beet_core::test]
fn focus_passes_from_a_gone_subject() {
	const THREE: &str = r#"
<PatternView {View{subject:"pattern"}}/>
<PatternView {View{subject:"other"}}/>
<EchoView {View{subject:"echo"}}/>
"#;
	let mut desk = Desk::new();
	let (surface, echo, pattern) = (desk.panel, desk.echo, desk.pattern);
	let other = desk
		.world()
		.spawn((
			PatternSubject,
			Subject::new(Rkey::parse("other").unwrap()),
			SubjectOwner(Caller::Package),
		))
		.id();
	for surface in desk.surfaces() {
		desk.open(surface, THREE);
	}
	let terminal = desk.host.host;
	let elsewhere = desk.view(terminal, other);
	desk.world().entity_mut(elsewhere).insert(Focus);
	let echo_view = desk.take(surface, echo);
	let other_view = desk.view(surface, other);
	let gone = desk.take(surface, pattern);
	desk.focused(surface).xpect_eq(Some(gone));

	desk.world().entity_mut(pattern).despawn();
	desk.settle();
	desk.focused(surface).xpect_eq(Some(echo_view));
	desk.focused(terminal).xpect_eq(Some(elsewhere));

	desk.world().entity_mut(echo).despawn();
	desk.settle();
	desk.focused(surface).xpect_eq(Some(other_view));

	desk.world().entity_mut(other).despawn();
	desk.settle();
	desk.focused(surface).xpect_eq(Some(other_view));
}

/// The box of the view holding the lease is offered in the subject's own
/// units, and a view without it offers nothing.
#[beet_core::test]
fn offers_the_leasing_box() {
	let mut desk = Desk::new();
	for surface in desk.surfaces() {
		desk.open(surface, PANES);
	}
	let (echo, pattern) = (desk.echo, desk.pattern);
	let [terminal, panel] = desk.surfaces();
	desk.world().get::<OfferedSize>(echo).xpect_none();
	let offered = |desk: &mut Desk, subject| {
		desk.world().get::<OfferedSize>(subject).unwrap().0
	};
	desk.take(terminal, echo);
	offered(&mut desk, echo).xpect_eq(UVec2::new(25, 3));
	desk.take(terminal, pattern);
	offered(&mut desk, pattern).xpect_eq(UVec2::new(250, 40));
	desk.take(panel, echo);
	offered(&mut desk, echo).xpect_eq(UVec2::new(12, 3));
	desk.take(panel, pattern);
	offered(&mut desk, pattern).xpect_eq(UVec2::new(120, 40));
}

/// A press on the subject lands on it in its own pixels, wherever its view
/// sits, and one beside it is the page's.
#[beet_core::test]
fn points_in_the_subjects_own_units() {
	let mut desk = Desk::new();
	for surface in desk.surfaces() {
		desk.open(surface, PANES);
	}
	let pattern = desk.pattern;
	let [terminal, panel] = desk.surfaces();
	let pixel = |desk: &mut Desk, x, y| {
		desk.world()
			.get::<PixelFrame>(pattern)
			.unwrap()
			.pixel(UVec2::new(x, y))
	};
	desk.take(panel, pattern);
	desk.world()
		.get_mut::<PixelBuffer>(panel)
		.unwrap()
		.take_damage();
	desk.point(panel, Vec2::new(125., 6.), ButtonState::Pressed);
	pixel(&mut desk, 5, 6).xpect_eq([255; 4]);
	// and that pixel is all the panel repaints
	desk.world()
		.get_mut::<PixelBuffer>(panel)
		.unwrap()
		.take_damage()
		.xpect_eq(vec![IRect::new(125, 6, 126, 7)]);
	// a drag that began on it goes on off its edge
	desk.listen();
	desk.point(panel, Vec2::new(110., 6.), ButtonState::Released);
	core::mem::take(&mut desk.world().resource_mut::<Heard>().0)
		.into_iter()
		.map(|heard| heard.input)
		.collect::<Vec<_>>()
		.xpect_eq(
			[
				PointerInputKind::Moved,
				PointerInputKind::Released(MouseButton::Left),
				PointerInputKind::Left,
			]
			.map(|kind| {
				SubjectInputKind::Pointer(PointerInput {
					position: Vec2::new(-10., 6.),
					modifiers: Modifiers::empty(),
					kind,
				})
			})
			.to_vec(),
		);

	// what it hovers over is told as it goes, by an edge and with the focus
	for leave in [
		|desk: &mut Desk| desk.hover(Vec2::new(110., 6.)),
		|desk: &mut Desk| {
			let panel = desk.panel;
			desk.leave(panel)
		},
	] {
		desk.take(panel, pattern);
		desk.hover(Vec2::new(125., 6.));
		desk.world().resource_mut::<Heard>().0.clear();
		leave(&mut desk);
		desk.world()
			.resource::<Heard>()
			.0
			.iter()
			.filter(|heard| {
				matches!(
					heard.input,
					SubjectInputKind::Pointer(PointerInput {
						kind: PointerInputKind::Left,
						..
					})
				)
			})
			.count()
			.xpect_eq(1);
	}
	desk.take(panel, pattern);

	// past the subject's edge is no part of it, though its view is there
	desk.world().resource_mut::<Heard>().0.clear();
	desk.point(panel, Vec2::new(200., 6.), ButtonState::Pressed);
	desk.point(panel, Vec2::new(200., 6.), ButtonState::Released);
	desk.world().resource::<Heard>().0.len().xpect_eq(0);

	// a terminal's pointer lands in the middle of its cell, the first press
	// only taking the view
	for _ in 0..2 {
		desk.host.send_input(b"\x1b[<0;27;1M\x1b[<0;27;1m");
		desk.settle();
	}
	let view = desk.view(terminal, pattern);
	desk.holder(pattern).xpect_eq(Some(view));
	pixel(&mut desk, 15, 10).xpect_eq([255; 4]);
}

/// A press on a surface of two pixels to the css px lands on the pixel under
/// the cursor, whose place a window gives in css px.
#[beet_core::test]
fn points_at_a_pixel_under_a_scale() {
	let mut desk = Desk::new();
	let (panel, pattern) = (desk.panel, desk.pattern);
	desk.world()
		.entity_mut(panel)
		.insert(PixelBuffer::metrics(2.));
	desk.open(panel, PANES);
	desk.take(panel, pattern);
	desk.point(panel, Vec2::new(62.5, 3.), ButtonState::Pressed);
	desk.world()
		.get::<PixelFrame>(pattern)
		.unwrap()
		.pixel(UVec2::new(5, 6))
		.xpect_eq([255; 4]);
}

/// A key held as the view loses its focus goes up in the subject, once.
#[beet_core::test]
fn releases_what_is_held() {
	let mut desk = Desk::new();
	let (surface, echo) = (desk.panel, desk.echo);
	desk.open(surface, PANES);
	let view = desk.take(surface, echo);
	desk.listen();
	let key = |state| (KeyCode::KeyA, Key::Character("a".into()), "a", state);
	let edge = |desk: &mut Desk, state| {
		let (code, logical, text, state) = key(state);
		desk.key(surface, code, logical, text, state);
		desk.settle();
	};
	edge(&mut desk, ButtonState::Pressed);
	desk.world().entity_mut(view).remove::<Focus>();
	edge(&mut desk, ButtonState::Released);
	desk.heard_keys().xpect_eq(vec![
		(KeyCode::KeyA, ButtonState::Pressed, Modifiers::empty()),
		(KeyCode::KeyA, ButtonState::Released, Modifiers::empty()),
	]);
}

/// A terminal with graphics is sent the frame once, and again only as its
/// subject writes another, the one before deleted once it stands.
#[beet_core::test]
fn draws_frames_on_a_terminal_with_graphics() {
	let mut desk = Desk::new();
	let (surface, pattern) = (desk.host.host, desk.pattern);
	desk.world()
		.entity_mut(surface)
		.insert(KittyGraphicsSupport { enabled: true });
	desk.open(surface, PANES);
	let sent = |desk: &mut Desk| {
		String::from_utf8_lossy(&desk.host.frame_ansi())
			.split("\x1b_G")
			.skip(1)
			.filter_map(|escape| escape.split(';').next())
			.map(|keys| keys.split('\x1b').next().unwrap_or(keys).to_string())
			.filter(|keys| keys.contains("i="))
			.collect::<Vec<_>>()
			.join("\n")
	};
	sent(&mut desk).xpect_snapshot();
	desk.settle();
	sent(&mut desk).xpect_eq("");
	desk.world()
		.get_mut::<PixelFrame>(pattern)
		.unwrap()
		.copy_from(URect::new(0, 0, 1, 1), &[0; 4])
		.unwrap();
	desk.settle();
	sent(&mut desk).xpect_snapshot();
	desk.host.frame_plain().xnot().xpect_contains("[pixels]");
}

/// A view larger than its pane is clipped by the pane on a terminal too, its
/// cells and its frame alike.
#[beet_core::test]
fn a_terminal_clips_as_the_pane_does() {
	let mut desk = Desk::new();
	desk.world()
		.global_mut()
		.get_or_init::<RuleSet>()
		.extend_rules([
			Rule::class("pane").with_value(Width, Length::Px(30.)),
			Rule::new()
				.with_selector(Selector::state(View::ANY))
				.with_value(Width, Length::Px(80.))
				.with_value(Height, Length::Px(100.)),
		]);
	let (surface, echo) = (desk.host.host, desk.echo);
	desk.world()
		.entity_mut(surface)
		.insert(KittyGraphicsSupport { enabled: true });
	desk.world().get_mut::<EchoSubject>(echo).unwrap().typed =
		"abcdefghijklmnopqrstuvwxyz".repeat(3);
	desk.open(surface, PANES);
	let placed = String::from_utf8_lossy(&desk.host.frame_ansi())
		.split("\x1b_G")
		.filter(|escape| escape.starts_with("a=p"))
		.map(|escape| escape.split('\x1b').next().unwrap().to_string())
		.collect::<Vec<_>>()
		.join("\n");
	format!("{}\n{placed}", desk.host.frame_plain()).xpect_snapshot();
}

/// A watcher scrolls what its box is too small for, by its own scroll.
#[beet_core::test]
fn a_watcher_scrolls_its_own_view() {
	let mut desk = Desk::new();
	desk.world()
		.global_mut()
		.get_or_init::<RuleSet>()
		.extend_rules([Rule::new()
			.with_selector(Selector::state(View::ANY))
			.with_value(Height, Length::Percent(100.))
			.with_value(OverflowYProp, Overflow::Scroll)]);
	let (surface, echo) = (desk.host.host, desk.echo);
	desk.world()
		.entity_mut(surface)
		.insert(SurfaceCaller(Caller::Anonymous));
	desk.open(surface, PANES);
	desk.world().get_mut::<EchoSubject>(echo).unwrap().typed =
		"a".repeat(12) + &"b".repeat(12) + &"c".repeat(12);
	desk.settle();
	desk.host
		.frame_plain()
		.xpect_contains("aaaa")
		.xnot()
		.xpect_contains("cccc");
	// the wheel turned down over it
	desk.host.send_input(b"\x1b[<65;2;1M");
	desk.settle();
	desk.host
		.frame_plain()
		.xpect_contains("cccc")
		.xnot()
		.xpect_contains("aaaa");
	desk.world().get::<OfferedSize>(echo).xpect_none();
}

/// The actions are refused by who is at the surface, whatever drew them.
#[cfg(feature = "action")]
#[beet_core::test]
async fn the_actions_ask_who_is_there() {
	use beet_action::prelude::*;
	let mut desk = Desk::new();
	let (surface, echo) = (desk.host.host, desk.echo);
	desk.open(surface, PANES);
	let view = desk.view(surface, echo);
	let button = desk
		.world()
		.spawn((TakeLease, ActionOf(view), ChildOf(surface)))
		.id();
	desk.world()
		.entity_mut(surface)
		.insert(SurfaceCaller(Caller::Anonymous));
	desk.world()
		.entity_mut(button)
		.call::<(), ()>(())
		.await
		.unwrap_err()
		.to_string()
		.xpect_contains("is its owner's");
	desk.world()
		.entity_mut(surface)
		.insert(SurfaceCaller(Caller::Package));
	desk.world()
		.entity_mut(button)
		.call::<(), ()>(())
		.await
		.unwrap();
	desk.holder(echo).xpect_eq(Some(view));
	// and one pressed on another surface is refused by who is there
	let panel = desk.panel;
	desk.world()
		.entity_mut(panel)
		.insert(SurfaceCaller(Caller::Anonymous));
	for elsewhere in [
		desk.world()
			.spawn((GiveUpLease, ActionOf(view), ChildOf(panel)))
			.id(),
		desk.world()
			.spawn((EndShownSubject, ActionOf(view), ChildOf(panel)))
			.id(),
		// a route is on no surface
		desk.world().spawn((GiveUpLease, ActionOf(view))).id(),
	] {
		desk.world()
			.entity_mut(elsewhere)
			.call::<(), ()>(())
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("is its owner's");
	}
	desk.holder(echo).xpect_eq(Some(view));
	desk.world().entity_mut(view).insert(GiveUpLease);
	desk.world()
		.entity_mut(view)
		.call::<(), ()>(())
		.await
		.unwrap();
	desk.holder(echo).xpect_none();
}
