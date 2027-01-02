//! Views of the two test subjects on a terminal and a pixel surface: painted
//! where their boxes are, typed into through the lease, watched from another
//! surface and found again by a new page.
use super::test_desk::*;
use super::*;
use crate::prelude::*;
use crate::style::properties::*;
use crate::style::*;
use beet_core::prelude::*;
use bevy::input::ButtonState;
use bevy::input::keyboard::Key;
use bevy::input::keyboard::KeyCode;
use bevy::input::mouse::MouseButton;
use bevy::math::IRect;
use bevy::math::URect;
use bevy::math::UVec2;
use bevy::math::Vec2;


/// Two panes in a row, each clipping what it holds, then a button.
const PANES: &str = r#"
<div class="halves">
	<div class="half"><EchoView {View{subject:"echo"}}/></div>
	<div class="half"><PatternView aria-label="pattern" {View{subject:"pattern"}}>gone</PatternView></div>
</div>
<button>after</button>
"#;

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
		desk.holder_of(echo).xpect_eq(Some(view));
		// the press that took it was the page's
		desk.typed().xpect_eq("");
		desk.press(surface, KeyCode::KeyA, Key::Character("a".into()), "a");
		desk.tab(surface);
		desk.press(surface, KeyCode::Enter, Key::Enter, "\n");
		desk.typed().xpect_eq("a\\t\\n");
		desk.focused(surface).xpect_eq(Some(view));

		desk.leave(surface);
		desk.focused(surface).xpect_none();
		desk.holder_of(echo).xpect_eq(Some(view));
		desk.tab(surface);
		let pattern = desk.pattern;
		let next = desk.view(surface, pattern);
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

/// A key the document claims is claimed each time it is pressed, though it was
/// let go and pressed again before the next frame.
#[beet_core::test]
fn keeps_each_press_of_what_is_claimed() {
	crate::intent!(
		/// Counts.
		CountPress,
		"count-press"
	);
	#[derive(Default, Resource)]
	struct Counted(usize);
	let mut desk = Desk::new();
	desk.host
		.app
		.init_resource::<Counted>()
		.install_types::<CountPress>()
		.add_observer(|ev: On<IntentEdge>, mut counted: ResMut<Counted>| {
			if ev.pressed && ev.is::<CountPress>() {
				counted.0 += 1;
			}
		});
	desk.world()
		.global_mut()
		.get_or_init::<RuleSet>()
		.extend_rules([Rule::new()
			.with_selector(Selector::state(View::HOLDS_LEASE))
			.with_value(CountPress, ControlBinding::new("F6"))]);
	let (surface, echo) = (desk.panel, desk.echo);
	desk.open(surface, PANES);
	desk.take(surface, echo);
	desk.listen();
	for _ in 0..3 {
		for state in [ButtonState::Pressed, ButtonState::Released] {
			desk.key(surface, KeyCode::F6, Key::F6, "", state);
		}
	}
	desk.settle();
	desk.settle();
	desk.world().resource::<Counted>().0.xpect_eq(3);
	desk.heard_keys().xpect_eq(vec![]);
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

/// Each key read at once acts on what the one before it did, past the view the
/// first of them leaves: `Tab` steps to the next, whose lease `Enter` takes.
#[beet_core::test]
fn keys_past_the_one_that_leaves_act_in_turn() {
	let mut desk = Desk::new();
	let surface = desk.host.host;
	desk.open(surface, PANES);
	let (echo, pattern) = (desk.echo, desk.pattern);
	desk.take(surface, echo);
	desk.host.send_input(b"\x1d\t\r");
	desk.settle();
	desk.settle();
	let next = desk.view(surface, pattern);
	desk.focused(surface).xpect_eq(Some(next));
	desk.holder_of(pattern).xpect_eq(Some(next));
	desk.typed().xpect_eq("");
}

/// A key pressed on one surface as a view on the other takes one acts once.
#[beet_core::test]
fn a_key_beside_a_views_acts_once() {
	let mut desk = Desk::new();
	let [first, second] = desk.surfaces();
	for surface in [first, second] {
		desk.open(surface, PANES);
	}
	let echo = desk.echo;
	desk.take(first, echo);
	let press = ButtonState::Pressed;
	desk.key(first, KeyCode::KeyX, Key::Character("x".into()), "x", press);
	desk.key(second, KeyCode::Tab, Key::Tab, "\t", press);
	desk.host.step();
	desk.key(second, KeyCode::Tab, Key::Tab, "\t", ButtonState::Released);
	desk.press(second, KeyCode::Enter, Key::Enter, "\n");
	desk.typed().xpect_eq("x");
	let view = desk.view(second, echo);
	desk.focused(second).xpect_eq(Some(view));
	desk.holder_of(echo).xpect_eq(Some(view));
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
	desk.holder_of(echo).xpect_eq(Some(held));
	// refused where it is asked for, not where the control is drawn
	desk.world()
		.with_state::<LeaseQuery, _>(|mut leases| {
			leases.take(watching, &Caller::Anonymous)
		})
		.unwrap_err()
		.to_string()
		.xpect_contains("is its owner's");
	desk.settle();
	desk.holder_of(echo).xpect_eq(Some(held));

	// the owner there moves it, and both paint what it is typed
	desk.world()
		.entity_mut(second)
		.insert(SurfaceCaller(Caller::Package));
	desk.take(second, echo).xpect_eq(watching);
	desk.holder_of(echo).xpect_eq(Some(watching));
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
	desk.holder_of(echo).xpect_eq(Some(view));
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
		desk.holder_of(echo).xpect_none();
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
	desk.holder_of(echo).xpect_eq(Some(view));
	desk.world().entity_mut(second).remove::<SurfaceRef>();
	desk.world().entity_mut(page).insert(SurfaceRef(second));
	types_nothing(&mut desk, second);

	// the surface closes, its page left behind
	desk.world().entity_mut(page).insert(SurfaceRef(first));
	desk.settle();
	desk.take(first, echo);
	desk.holder_of(echo).xpect_eq(Some(view));
	desk.world().entity_mut(first).despawn();
	desk.settle();
	desk.world().get_entity(view).unwrap();
	desk.holder_of(echo).xpect_none();
}

/// A view named again, or a subject, keeps the lease it held, one its owner
/// alone may watch as any other.
#[beet_core::test]
fn naming_the_same_subject_keeps_the_lease() {
	for is_private in [false, true] {
		let mut desk = Desk::new();
		let (surface, echo) = (desk.panel, desk.echo);
		if is_private {
			desk.world().entity_mut(echo).insert(PrivateSubject);
		}
		desk.open(surface, PANES);
		let view = desk.take(surface, echo);
		let named = desk.world().get::<View>(view).unwrap().clone();
		desk.world().entity_mut(view).insert(named);
		let subject = desk.world().get::<Subject>(echo).unwrap().clone();
		desk.world().entity_mut(echo).insert(subject);
		desk.settle();
		desk.holder_of(echo).xpect_eq(Some(view));
	}
}

/// A drag presses nothing it did not begin on: a view it ends on takes no
/// lease.
#[beet_core::test]
fn a_drag_onto_a_view_takes_no_lease() {
	let mut desk = Desk::new();
	let (panel, echo, pattern) = (desk.panel, desk.echo, desk.pattern);
	desk.world().get_mut::<EchoSubject>(echo).unwrap().typed = "beets".into();
	desk.open(panel, PANES);
	desk.point(panel, Vec2::new(125., 6.), ButtonState::Pressed);
	desk.point(panel, Vec2::new(5., 6.), ButtonState::Released);
	desk.holder_of(echo).xpect_none();
	desk.holder_of(pattern).xpect_none();
	// within one it is still a click
	desk.point(panel, Vec2::new(125., 6.), ButtonState::Pressed);
	desk.point(panel, Vec2::new(145., 6.), ButtonState::Released);
	desk.holder_of(pattern).is_some().xpect_true();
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
	desk.holder_of(echo).xpect_eq(Some(view));
	desk.press(surface, KeyCode::Space, Key::Space, " ");
	desk.tab(surface);
	desk.typed().xpect_eq(" \\t");
	desk.focused(surface).xpect_eq(Some(view));
}

/// A modifier held through the key that leaves a view is held on the page too.
#[beet_core::test]
fn a_modifier_held_as_a_view_is_left_is_the_pages() {
	crate::intent!(
		/// Asked of the page around the view.
		Asked,
		"test-asked-of-page"
	);
	#[derive(Default, Resource)]
	struct Asks(usize);
	let mut desk = Desk::new();
	let (surface, echo) = (desk.panel, desk.echo);
	desk.host.app.install_types::<Asked>();
	KeyBindings::declare(
		desk.world(),
		Rule::new().with_value(Asked, Binding::parse("Control+KeyZ").unwrap()),
	);
	desk.open(surface, PANES);
	desk.take(surface, echo);
	desk.world().init_resource::<Asks>();
	desk.host
		.app
		.add_observer(|ev: On<IntentEdge>, mut asks: ResMut<Asks>| {
			asks.0 += (ev.pressed && ev.is::<Asked>()) as usize;
		});
	for (code, key) in [
		(KeyCode::ControlLeft, Key::Control),
		(KeyCode::BracketRight, Key::Character("]".into())),
		(KeyCode::KeyZ, Key::Character("z".into())),
	] {
		desk.key(surface, code, key, "", ButtonState::Pressed);
		desk.settle();
	}
	desk.world().resource::<Asks>().0.xpect_eq(1);
	desk.typed().xpect_eq("");
}

/// A modifier the page heard let go is held by no key read with it, ie the alt
/// of the shortcut that went to this view.
#[beet_core::test]
fn a_modifier_let_go_on_the_page_is_no_views() {
	let mut desk = Desk::new();
	let (surface, echo) = (desk.panel, desk.echo);
	desk.open(surface, PANES);
	let view = desk.take(surface, echo);
	desk.world().entity_mut(view).remove::<Focus>();
	desk.settle();
	desk.key(
		surface,
		KeyCode::AltLeft,
		Key::Alt,
		"",
		ButtonState::Pressed,
	);
	desk.settle();
	desk.world().entity_mut(view).insert(Focus);
	desk.listen();
	desk.key(
		surface,
		KeyCode::AltLeft,
		Key::Alt,
		"",
		ButtonState::Released,
	);
	desk.press(surface, KeyCode::KeyA, Key::Character("a".into()), "a");
	desk.heard_keys().xpect_eq(vec![
		(KeyCode::KeyA, ButtonState::Pressed, Modifiers::empty()),
		(KeyCode::KeyA, ButtonState::Released, Modifiers::empty()),
	]);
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

/// A subject is told how large a css pixel is where it is typed into, on a
/// screen of any scale and in a terminal's cells.
#[beet_core::test]
fn offers_the_scale_of_its_surface() {
	let mut desk = Desk::new();
	let (terminal, panel) = (desk.host.host, desk.panel);
	let pattern = desk.pattern;
	desk.open(terminal, PANES);
	desk.open(panel, PANES);
	let mut scale_on = |surface| {
		desk.take(surface, pattern);
		desk.world().get::<OfferedScale>(pattern).unwrap().0
	};
	scale_on(panel).xpect_eq(1.);
	// a nominal cell of 20 pixels holding text of 16
	scale_on(terminal).xpect_eq(1.25);
	let mut metrics = desk.world().get_mut::<SurfaceMetrics>(panel).unwrap();
	*metrics = metrics.with_scale(2.);
	desk.take(panel, pattern);
	desk.world()
		.get::<OfferedScale>(pattern)
		.unwrap()
		.0
		.xpect_eq(2.);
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
	desk.holder_of(echo).xpect_none();
	desk.world().get_entity(pattern).unwrap();
	desk.typed().xpect_eq("a");

	desk.open(surface, PANES);
	if index == 0 {
		desk.host.frame_plain().xpect_starts_with("a");
	}
	desk.view(surface, pattern);
	let view = desk.take(surface, echo);
	desk.holder_of(echo).xpect_eq(Some(view));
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

/// What is still typed at a subject as it goes reaches no other, the focus
/// staying where it was and the neighbor keeping its lease and its size.
#[beet_core::test]
fn focus_stays_where_a_subject_went() {
	let mut desk = Desk::new();
	let (surface, echo, pattern) = (desk.panel, desk.echo, desk.pattern);
	desk.open(surface, PANES);
	let echo_view = desk.take(surface, echo);
	let gone = desk.take(surface, pattern);
	desk.world().entity_mut(pattern).despawn();
	desk.settle();
	desk.focused(surface).xpect_eq(Some(gone));
	for (key_code, key, text) in [
		(KeyCode::KeyA, Key::Character("a".into()), "a"),
		(KeyCode::Enter, Key::Enter, "\n"),
		(KeyCode::KeyB, Key::Character("b".into()), "b"),
	] {
		desk.press(surface, key_code, key, text);
	}
	desk.focused(surface).xpect_eq(Some(gone));
	desk.world()
		.entity(echo_view)
		.contains::<LeaseHolderOf>()
		.xpect_true();
	desk.typed().xpect_eq("");
}

/// The only view of a subject sizes it with no lease taken, ie by a page opened
/// again on what ran on. A second sizes nothing until it is typed into or is the
/// one left, and one whose owner is elsewhere never does.
#[beet_core::test]
fn an_only_view_sizes_its_subject() {
	let mut desk = Desk::new();
	let echo = desk.echo;
	let [terminal, panel] = desk.surfaces();
	let offered = |desk: &mut Desk| {
		desk.world().get::<OfferedSize>(echo).map(|size| size.0)
	};
	desk.world()
		.entity_mut(terminal)
		.insert(SurfaceCaller(Caller::Anonymous));
	let page = desk.open(terminal, PANES);
	offered(&mut desk).xpect_none();
	desk.world()
		.entity_mut(terminal)
		.insert(SurfaceCaller(Caller::Package));
	desk.settle();
	offered(&mut desk).xpect_eq(Some(UVec2::new(25, 3)));
	desk.holder_of(echo).xpect_none();

	desk.open(panel, PANES);
	offered(&mut desk).xpect_eq(Some(UVec2::new(25, 3)));
	desk.world().entity_mut(page).despawn();
	desk.settle();
	offered(&mut desk).xpect_eq(Some(UVec2::new(12, 3)));
	desk.holder_of(echo).xpect_none();
}

/// REGRESSION: a runner at rest told a subject the size it was offered only at
/// the next key, so a terminal kept the rows of a window made smaller.
#[beet_core::test]
fn a_size_offered_asks_for_a_frame() {
	let mut desk = Desk::new();
	let echo = desk.echo;
	desk.open(desk.host.host, PANES);
	let asked = |desk: &mut Desk| {
		let world = desk.world();
		world.resource_mut::<Messages<RequestFrame>>().clear();
		world.run_schedule(PostParseTree);
		!world.resource::<Messages<RequestFrame>>().is_empty()
	};
	asked(&mut desk).xpect_false();
	// as its box was before the window changed
	desk.world().get_mut::<OfferedSize>(echo).unwrap().0 = UVec2::new(40, 8);
	asked(&mut desk).xpect_true();
}

/// The box of the view holding the lease is offered in the subject's own
/// units, and one beside it without the lease offers nothing.
#[beet_core::test]
fn offers_the_leasing_box() {
	let mut desk = Desk::new();
	for surface in desk.surfaces() {
		desk.open(surface, PANES);
	}
	let (echo, pattern) = (desk.echo, desk.pattern);
	let [terminal, panel] = desk.surfaces();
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
		|desk: &mut Desk| {
			let panel = desk.panel;
			desk.hover(panel, Vec2::new(110., 6.))
		},
		|desk: &mut Desk| {
			let panel = desk.panel;
			desk.leave(panel)
		},
	] {
		desk.take(panel, pattern);
		desk.hover(panel, Vec2::new(125., 6.));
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
	desk.holder_of(pattern).xpect_eq(Some(view));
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
/// cells and its frame alike, watched by one who cannot size what it shows.
#[beet_core::test]
fn a_terminal_clips_as_the_pane_does() {
	let mut desk = Desk::new();
	desk.world()
		.global_mut()
		.get_or_init::<RuleSet>()
		.extend_rules([
			Rule::class("half").with_value(Width, Length::Px(30.)),
			Rule::new()
				.with_selector(Selector::state(View::ANY))
				.with_value(Width, Length::Px(80.))
				.with_value(Height, Length::Px(100.)),
		]);
	let (surface, echo) = (desk.host.host, desk.echo);
	desk.world().entity_mut(surface).insert((
		KittyGraphicsSupport { enabled: true },
		SurfaceCaller(Caller::Anonymous),
	));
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
	desk.holder_of(echo).xpect_eq(Some(view));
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
	desk.holder_of(echo).xpect_eq(Some(view));
	desk.world().entity_mut(view).insert(GiveUpLease);
	desk.world()
		.entity_mut(view)
		.call::<(), ()>(())
		.await
		.unwrap();
	desk.holder_of(echo).xpect_none();
}
