//! What a [`PtyView`] does with its user's input: types it to the program,
//! or scrolls and selects for itself.
use super::pty_terminal::write;
use super::pty_view::PtyViewPress;
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use bevy::ecs::system::SystemParam;
use bevy::input::ButtonState;
use bevy::input::keyboard::Key;
use bevy::input::mouse::MouseScrollUnit;

/// How far a key scrolls a [`PtyView`].
#[derive(Debug, Clone, Copy)]
pub enum PtyScroll {
	/// This many pages, up where negative.
	Pages(i64),
	/// To the oldest row kept.
	Oldest,
	/// To what the program shows now.
	Present,
}

impl PtyScroll {
	/// The rows it moves a view of `height` rows by.
	fn rows(self, height: u32) -> i64 {
		match self {
			// the last row of one page is the first of the next
			Self::Pages(pages) => {
				pages * i64::from(height.saturating_sub(1).max(1))
			}
			Self::Oldest => i64::MIN,
			Self::Present => i64::from(u32::MAX),
		}
	}
}

crate::intent_table! {
	/// The intents scrolling the history of a [`PtyView`] whose keys are its
	/// program's.
	pub PtyScrollIntents: PtyScroll {
		/// Scrolls a terminal up a page.
		PtyPageUp, "pty-page-up", PtyScroll::Pages(-1), "Shift+PageUp";
		/// Scrolls a terminal down a page.
		PtyPageDown, "pty-page-down", PtyScroll::Pages(1), "Shift+PageDown";
		/// Scrolls a terminal to the oldest row it keeps.
		PtyToOldest, "pty-to-oldest", PtyScroll::Oldest, "Shift+Home";
		/// Scrolls a terminal to what its program shows now.
		PtyToPresent, "pty-to-present", PtyScroll::Present, "Shift+End";
	}
}

crate::intent!(
	/// Removes the session of a [`PtyView`] whose program has ended.
	RemoveEnded,
	"remove-ended"
);

/// The keys a view holding the lease keeps from its program: those of its
/// history, and `Enter` once the program has ended.
pub(super) fn install_pty_bindings(world: &mut World) {
	let holding = |state: ElementState| {
		Rule::new()
			.with_selector(Selector::AllOf(vec![
				Selector::state(ElementState::Focused),
				Selector::state(View::HOLDS_LEASE),
				Selector::state(state),
			]))
			.with_origin(RuleOrigin::UserAgent)
	};
	world.global_mut().get_or_init::<RuleSet>().extend_rules([
		PtyScrollIntents::bind(holding(PtyView::SCROLLS)),
		holding(PtyView::ENDED)
			.with_value(RemoveEnded, ControlBinding::new("Enter")),
	]);
}

/// Observer: a view scrolls its history by its own intents.
pub(super) fn scroll_by_intent(ev: On<IntentEdge>, mut views: PtyViewQuery) {
	if ev.pressed
		&& let Some(by) = PtyScrollIntents::asked(&ev)
	{
		views.scroll(ev.entity, by);
	}
}

/// Observer: [`RemoveEnded`] ends the subject of the view claiming it.
pub(super) fn remove_by_intent(
	ev: On<IntentEdge>,
	views: Query<&SubjectRef, With<PtyView>>,
	mut commands: Commands,
) {
	if ev.pressed
		&& ev.is::<RemoveEnded>()
		&& let Ok(subject) = views.get(ev.entity)
	{
		commands
			.entity(subject.subject())
			.try_trigger_target(|subject| EndSubject { subject });
	}
}

/// The views of PTY sessions and the sessions they show.
#[derive(SystemParam)]
pub(super) struct PtyViewQuery<'w, 's> {
	views: Query<
		'w,
		's,
		(&'static SubjectRef, &'static mut PtyViewState),
		With<PtyView>,
	>,
	sessions: Query<
		'w,
		's,
		(
			&'static PtySessionProcess,
			&'static PtySessionState,
			&'static TerminalEmulator,
			&'static TerminalScreen,
		),
	>,
	surfaces: SurfaceQuery<'w, 's>,
	commands: Commands<'w, 's>,
}

/// Observer: the view holding a session's lease types to it.
pub(super) fn take_input(
	ev: On<SubjectInput>,
	mut views: PtyViewQuery,
) -> Result {
	match &ev.input {
		SubjectInputKind::Key(key) if key.state == ButtonState::Pressed => {
			views.press_key(ev.view, key)
		}
		SubjectInputKind::Key(_) => OK,
		SubjectInputKind::Paste(text) => {
			views.type_event(ev.view, &TerminalEvent::Paste(text.clone()))
		}
		SubjectInputKind::Pointer(input) => views.point(ev.view, *input, true),
	}
}

/// Observer: a view with no lease scrolls and selects by the pointer over it.
pub(super) fn take_pointer(
	ev: On<ViewPointer>,
	mut views: PtyViewQuery,
) -> Result {
	views.point(ev.view, ev.input, false)
}

impl PtyViewQuery<'_, '_> {
	fn press_key(&mut self, view: Entity, key: &KeyInput) -> Result {
		let Ok((subject, mut state)) = self.views.get_mut(view) else {
			return OK;
		};
		let Ok((process, running, _, screen)) =
			self.sessions.get(subject.subject())
		else {
			return OK;
		};
		if *running != PtySessionState::Running {
			return OK;
		}
		if let Some(bytes) = key_bytes(&screen.modes, key) {
			state.follow();
			write(process, running, bytes)?;
		}
		OK
	}

	/// Moves `view` through its session's history.
	fn scroll(&mut self, view: Entity, by: PtyScroll) {
		if let Ok((subject, mut state)) = self.views.get_mut(view)
			&& let Ok((_, _, emulator, _)) =
				self.sessions.get(subject.subject())
		{
			state.scroll(emulator, by.rows(emulator.size().y));
		}
	}

	/// Types what the program reads `event` as, the view then following it.
	fn type_event(&mut self, view: Entity, event: &TerminalEvent) -> Result {
		if let Ok((subject, mut state)) = self.views.get_mut(view)
			&& let Ok((process, running, _, screen)) =
				self.sessions.get(subject.subject())
			&& let Some(bytes) = screen.modes.encode(event)
		{
			state.follow();
			write(process, running, bytes)?;
		}
		OK
	}

	/// Does what the pointer over `view` asks: the program's where the view
	/// `holds_lease` and the program reads it, the view's own otherwise.
	fn point(
		&mut self,
		view: Entity,
		input: PointerInput,
		holds_lease: bool,
	) -> Result {
		let Ok((subject, mut state)) = self.views.get_mut(view) else {
			return OK;
		};
		let Ok((process, running, emulator, screen)) =
			self.sessions.get(subject.subject())
		else {
			return OK;
		};
		let size = emulator.size();
		let cell = input
			.position
			.floor()
			.clamp(Vec2::ZERO, (size - UVec2::ONE).as_vec2())
			.as_uvec2();
		let is_alternate =
			screen.modes.contains(TerminalModes::ALTERNATE_SCREEN);
		let present = emulator.screen_start();
		let first_row =
			state.first_row.filter(|_| !is_alternate).unwrap_or(present);
		let place = TerminalPlace {
			row: first_row + u64::from(cell.y),
			column: cell.x,
		};
		let modifier = key_modifier(input.modifiers);
		// what the program is told, of its present screen alone
		let encode = |kind: MouseEventKind| {
			let event = TerminalEvent::Mouse(MouseEvent {
				position: cell,
				kind,
				modifier,
			});
			screen.modes.encode(&event)
		};
		let is_programs = holds_lease
			&& first_row == present
			&& !modifier.contains(KeyModifier::SHIFT)
			&& *running == PtySessionState::Running;

		match input.kind {
			PointerInputKind::Scrolled { unit, delta } => {
				state.turned += match unit {
					MouseScrollUnit::Line => {
						delta * ScrollPosition::NOTCH_LINES as f32
					}
					MouseScrollUnit::Pixel => delta,
				};
				// a program is told of whole notches, and a view moves by rows
				for (axis, back, on) in [
					(1, ScrollDirection::Up, ScrollDirection::Down),
					(0, ScrollDirection::Right, ScrollDirection::Left),
				] {
					let turned = state.turned[axis];
					let direction = if turned > 0. { back } else { on };
					let report = is_programs
						.then(|| encode(MouseEventKind::Scroll(direction)))
						.flatten();
					let step = match report {
						Some(_) => ScrollPosition::NOTCH_LINES as f32,
						None => 1.,
					};
					let steps = (turned / step).trunc();
					state.turned[axis] -= steps * step;
					if steps == 0. {
						continue;
					}
					match report {
						Some(bytes) => write(
							process,
							running,
							bytes.repeat(steps.abs() as usize),
						)?,
						None if axis == 1 && !is_alternate => {
							state.scroll(emulator, -steps as i64)
						}
						None => {}
					}
				}
			}
			PointerInputKind::Pressed(button) => {
				if state.selection.is_some() {
					state.selection = None;
				}
				state.press = match is_programs
					.then(|| encode(MouseEventKind::Press(button)))
					.flatten()
				{
					Some(bytes) => {
						write(process, running, bytes)?;
						Some(PtyViewPress::Reported(button))
					}
					None => (button == MouseButton::Left)
						.then_some(PtyViewPress::Selecting(place)),
				};
			}
			PointerInputKind::Moved => match state.press {
				Some(PtyViewPress::Selecting(from)) => {
					if state.selection.is_none() && place == from {
						return OK;
					}
					if state.selection.is_none() && !holds_lease {
						self.commands.entity(view).try_insert(ViewDrag);
					}
					let selection = Some((from.min(place), from.max(place)));
					if state.selection != selection {
						state.selection = selection;
					}
				}
				Some(PtyViewPress::Reported(button)) => {
					if let Some(bytes) = encode(MouseEventKind::Drag(button)) {
						write(process, running, bytes)?;
					}
				}
				None => {
					if is_programs
						&& let Some(bytes) = encode(MouseEventKind::Move)
					{
						write(process, running, bytes)?;
					}
				}
			},
			PointerInputKind::Released(button) => {
				match state.press.take() {
					Some(PtyViewPress::Reported(pressed)) => {
						if let Some(bytes) =
							encode(MouseEventKind::Release(pressed))
						{
							write(process, running, bytes)?;
						}
					}
					Some(PtyViewPress::Selecting(_))
						if button == MouseButton::Left =>
					{
						if let Some((first, last)) = state.selection
							&& let Some(surface) =
								self.surfaces.surface_of(view)
						{
							Clipboard::copy_if_any(
								&mut self.commands,
								surface,
								emulator.text(first, last),
							);
						}
					}
					// another button let go while one is held
					press => state.press = press,
				}
			}
			// a terminal has no way to say so
			PointerInputKind::Left => {}
		}
		OK
	}
}

/// The bytes a program in `modes` reads `key` as.
fn key_bytes(modes: &TerminalModes, key: &KeyInput) -> Option<Vec<u8>> {
	let is_typed = |text: &str| {
		!text.is_empty() && !text.chars().any(|char| char.is_control())
	};
	let text = key.text.as_deref().filter(|text| is_typed(text));
	// whatever a key typed is typed whole, a dead key's accent and the letter
	// it failed to join among it
	if let Some(text) = text
		&& !key.modifiers.contains(Modifiers::CTRL)
	{
		return modes
			.encode_text(text, key_modifier(key.modifiers))
			.xmap(Some);
	}
	let logical = match &key.logical_key {
		Key::Character(text) if is_typed(text) => Some(text.as_str()),
		_ => None,
	};
	modes.encode(&TerminalEvent::Key(KeyPress::with_char(
		key.key_code,
		key_modifier(key.modifiers),
		logical.or(text).and_then(|text| text.chars().next()),
	)))
}

/// `modifiers` as an escape sequence holds them.
fn key_modifier(modifiers: Modifiers) -> KeyModifier {
	[
		(Modifiers::SHIFT, KeyModifier::SHIFT),
		(Modifiers::ALT, KeyModifier::ALT),
		(Modifiers::CTRL, KeyModifier::CTRL),
	]
	.into_iter()
	.filter(|(held, _)| modifiers.contains(*held))
	.fold(KeyModifier::empty(), |all, (_, modifier)| all | modifier)
}

#[cfg(test)]
mod test {
	use super::*;
	use bevy::input::keyboard::KeyCode;

	fn key(
		key_code: KeyCode,
		logical_key: Key,
		text: &str,
		modifiers: Modifiers,
	) -> KeyInput {
		KeyInput {
			key_code,
			logical_key,
			text: (!text.is_empty()).then(|| text.into()),
			state: ButtonState::Pressed,
			repeat: false,
			modifiers,
		}
	}

	/// A key types what it says, whole, and one that says nothing its
	/// sequence.
	#[beet_core::test]
	fn types_what_a_key_says() {
		let none = Modifiers::empty();
		let char = |text: &str| Key::Character(text.into());
		for (input, bytes) in [
			(key(KeyCode::KeyA, char("a"), "a", none), "a"),
			(key(KeyCode::KeyA, char("A"), "A", Modifiers::SHIFT), "A"),
			(key(KeyCode::KeyA, char("a"), "a", Modifiers::ALT), "\x1ba"),
			(key(KeyCode::KeyC, char("c"), "c", Modifiers::CTRL), "\x03"),
			(
				key(KeyCode::KeyC, char("c"), "\x03", Modifiers::CTRL),
				"\x03",
			),
			// a layout's character, never the key's own
			(key(KeyCode::KeyQ, char("é"), "é", none), "é"),
			// a dead accent that joined nothing
			(key(KeyCode::KeyX, char("x"), "´x", none), "´x"),
			(key(KeyCode::Space, Key::Space, " ", none), " "),
			(key(KeyCode::Enter, Key::Enter, "\r", none), "\r"),
			(
				key(KeyCode::Tab, Key::Tab, "\t", Modifiers::SHIFT),
				"\x1b[Z",
			),
			(key(KeyCode::ArrowUp, Key::ArrowUp, "", none), "\x1b[A"),
			(key(KeyCode::Delete, Key::Delete, "\u{7f}", none), "\x1b[3~"),
		] {
			key_bytes(&TerminalModes::empty(), &input)
				.map(|bytes| String::from_utf8(bytes).unwrap())
				.xpect_eq(Some(bytes.to_string()));
		}
		key_bytes(
			&TerminalModes::empty(),
			&key(KeyCode::ShiftLeft, Key::Shift, "", Modifiers::SHIFT),
		)
		.xpect_none();
	}
}
