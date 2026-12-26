//! The terminal a [`PtySession`]'s program runs in, on the session itself.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use bytes::Bytes;

/// What a session knows of who watched it.
#[derive(Debug, Default, Clone, Component)]
pub(super) struct PtyWatched {
	/// The number of the first row no view has shown.
	pub unseen: u64,
	/// Whether its program was last told that its user is here.
	focused: bool,
}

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
		PtyWatched::default(),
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
/// in: beneath the primary screen's text, the pointer the user's again.
fn last_words(exit: &PtyExit) -> String {
	let how = match (exit.code, &exit.failure) {
		(_, Some(failure)) => format!("ended: {failure}"),
		(Some(0), None) => "ended".to_string(),
		(Some(code), None) => format!("ended with {code}"),
		(None, None) => "ended, how is not known".to_string(),
	};
	format!(
		"\x1b[?1049l\x1b[?1000;1002;1003l\x1b[?25l\x1b[m\r\n\
		 [{how}, Enter closes this]"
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
) {
	if let Ok((process, state)) = sessions.get(ev.entity) {
		write(process, state, ev.bytes.clone());
	}
}

/// Types `bytes` to a program that still runs, saying where it is lost.
pub(super) fn write(
	process: &PtySessionProcess,
	state: &PtySessionState,
	bytes: impl Into<Bytes>,
) {
	if *state == PtySessionState::Running
		&& let Err(err) = process.try_write(bytes.into())
	{
		warn!("typed to `{}` and lost: {err}", process.command());
	}
}

/// System: each session takes the size its lease holder's box offers.
pub(super) fn take_offered_sizes(
	sessions: Populated<
		(Entity, &OfferedSize, &PtySize, &PtySessionState),
		(With<PtySession>, Changed<OfferedSize>),
	>,
	mut commands: Commands,
) -> Result {
	for (session, offered, size, state) in sessions.iter() {
		let cells =
			|count: u32, least: u32| count.clamp(least, u16::MAX.into()) as u16;
		// a wide glyph takes two columns
		let offered =
			PtySize::new(cells(offered.0.x, 2), cells(offered.0.y, 1))?;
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
		&mut PtyWatched,
		Option<&LeaseHolder>,
	)>,
	focused: Query<(), With<Focus>>,
) {
	for (process, state, screen, mut watched, holder) in sessions.iter_mut() {
		let is_focused =
			holder.is_some_and(|holder| focused.contains(holder.view()));
		if is_focused == watched.focused {
			continue;
		}
		watched.focused = is_focused;
		if let Some(bytes) =
			screen.modes.encode(&TerminalEvent::Focused(is_focused))
		{
			write(process, state, bytes);
		}
	}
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
