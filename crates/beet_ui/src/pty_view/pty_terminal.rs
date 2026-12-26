//! The terminal a [`PtySession`]'s program runs in, on the session itself.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use bytes::Bytes;

/// The number of the first row of a session no view has shown.
#[derive(Debug, Default, Clone, Component, Deref, DerefMut)]
pub(crate) struct PtyUnseen(pub u64);

/// Whether a session's program was last told that its user is here.
#[derive(Debug, Default, Clone, Component)]
pub(crate) struct PtyFocused(bool);

/// Observer: every session is given a terminal and made a subject its owner
/// may view.
pub(super) fn give_terminal(
	ev: On<Add<PtySession>>,
	sessions: Query<(&PtySessionKey, &PtySessionOwner, &PtySize, &PtyLog)>,
	mut commands: Commands,
) {
	let Ok((key, owner, size, log)) = sessions.get(ev.entity) else {
		return;
	};
	commands.entity(ev.entity).insert_if_new((
		TerminalEmulator::new(*size),
		// from here on the program waits for it
		log.take()
			.iter()
			.filter_map(change)
			.collect::<TerminalFeed>(),
		CellGrid::new(UVec2::new(size.cols().into(), size.rows().into())),
		PtyUnseen::default(),
		PtyFocused::default(),
		PrivateSubject,
		SubjectOwner((**owner).clone()),
		Subject::new(Rkey::from(**key)),
	));
}

/// What an entry of a session's log is to its terminal.
fn change(entry: &PtyEntry) -> Option<TerminalChange> {
	match &entry.event {
		PtyEvent::Output(bytes) => TerminalChange::output(bytes.clone()),
		PtyEvent::Resized(size) => TerminalChange::Resized(*size),
		PtyEvent::Ended(exit) => TerminalChange::replayed(last_words(exit)),
	}
	.xmap(Some)
}

/// What a terminal says of its program's end, whatever the program left it
/// in: beneath the primary screen's text, no cursor after it.
fn last_words(exit: &PtyExit) -> String {
	let how = match (exit.code, &exit.failure) {
		(_, Some(failure)) => format!("ended: {failure}"),
		(Some(0), None) => "ended".to_string(),
		(Some(code), None) => format!("ended with {code}"),
		(None, None) => "ended, how is not known".to_string(),
	};
	format!(
		"{}\x1b[?25l\r\n[{how}, Enter removes this]",
		TerminalEmulator::SOFT_RESET
	)
}

/// System: each terminal reads what its session's log was told.
pub(super) fn read_logs(
	mut sessions: Query<(&PtyLog, &mut TerminalFeed), With<PtySession>>,
) {
	for (log, mut feed) in sessions.iter_mut() {
		let entries = log.take();
		if !entries.is_empty() {
			feed.extend(entries.iter().filter_map(change));
		}
	}
}

/// Observer: a program is answered by its session's terminal alone.
pub(super) fn answer_program(
	ev: On<TerminalReply>,
	sessions: Query<(&PtySessionProcess, &PtySessionState)>,
) -> Result {
	match sessions.get(ev.entity) {
		// the terminal beside the program has answered
		Ok((process, _)) if process.is_replica() => OK,
		Ok((process, state)) => write(process, state, ev.bytes.clone()),
		Err(_) => OK,
	}
}

/// Types `bytes` to a program that still runs.
pub(super) fn write(
	process: &PtySessionProcess,
	state: &PtySessionState,
	bytes: impl Into<Bytes>,
) -> Result {
	match state {
		PtySessionState::Running => process.try_write(bytes.into()),
		PtySessionState::Ended { .. } => OK,
	}
}

impl OfferedSize {
	/// The size a terminal takes to fill it, a wide glyph's two columns at the
	/// least.
	pub(crate) fn pty_size(&self) -> Result<PtySize> {
		let cells =
			|count: u32, least: u32| count.clamp(least, u16::MAX.into()) as u16;
		PtySize::new(cells(self.0.x, 2), cells(self.0.y, 1))
	}
}

/// System: each session takes the size its lease holder's box offers.
pub(super) fn take_offered_sizes(
	sessions: Populated<
		(
			Entity,
			&OfferedSize,
			&PtySize,
			&PtySessionState,
			&PtySessionProcess,
		),
		(With<PtySession>, Changed<OfferedSize>),
	>,
	mut commands: Commands,
) -> Result {
	// one held elsewhere is offered it there
	for (session, offered, size, state, _) in sessions
		.iter()
		.filter(|(.., process)| !process.is_replica())
	{
		let offered = offered.pty_size()?;
		if offered != *size && *state == PtySessionState::Running {
			commands.entity(session).queue_handled(
				move |mut session: EntityWorldMut| {
					PtySession::apply_size(&mut session, offered)
				},
				// one whose program ended meanwhile keeps its size
				bevy::ecs::error::warn,
			);
		}
	}
	OK
}

/// System: each session gives its views its terminal's present screen.
pub(super) fn show_screens(
	mut sessions: Populated<
		(&TerminalEmulator, &TerminalScreen, &mut CellGrid),
		(With<PtySession>, Changed<TerminalScreen>),
	>,
) {
	for (emulator, screen, mut grid) in sessions.iter_mut() {
		*grid = cell_grid(emulator, screen.cells.clone())
			.with_cursor(screen.cursor.map(|cursor| cursor.position));
	}
}

/// The grid of `cells`, those a program gave no color in the terminal's own:
/// the ones it is told of when it asks, whatever page shows it.
pub(super) fn cell_grid(
	emulator: &TerminalEmulator,
	mut cells: Buffer,
) -> CellGrid {
	let palette = emulator.palette();
	for cell in cells.cells_mut() {
		cell.style.foreground.get_or_insert(palette.foreground);
		cell.style.background.get_or_insert(palette.background);
	}
	CellGrid::from_buffer(cells)
}

/// System: a program that asks is told as its user comes and goes, being
/// there while the view holding the lease has focus.
pub(super) fn tell_focus(
	mut sessions: Query<(
		&PtySessionProcess,
		&PtySessionState,
		&TerminalScreen,
		&mut PtyFocused,
		Option<&LeaseHolder>,
	)>,
	focused: Query<(), With<Focus>>,
) -> Result {
	for (process, state, screen, mut told, holder) in sessions
		.iter_mut()
		.filter(|(process, ..)| !process.is_replica())
	{
		let is_focused =
			holder.is_some_and(|holder| focused.contains(holder.view()));
		if is_focused == told.0 {
			continue;
		}
		told.0 = is_focused;
		if let Some(bytes) =
			screen.modes.encode(&TerminalEvent::Focused(is_focused))
		{
			write(process, state, bytes)?;
		}
	}
	OK
}

/// Observer: a session is ended for its owner, and leaves once its program
/// has.
pub(super) fn end_session(
	ev: On<EndSubject>,
	sessions: Query<(), With<PtySession>>,
	mut commands: Commands,
) {
	if sessions.contains(ev.subject) {
		commands
			.entity(ev.subject)
			.queue_async(async |session| PtySession::end(&session).await);
	}
}
