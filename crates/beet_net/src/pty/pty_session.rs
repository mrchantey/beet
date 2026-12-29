use crate::prelude::*;
use async_channel::Receiver;
use async_channel::Sender;
use beet_core::prelude::*;
use bevy::app::AppExit;
use bevy::ecs::error::Severity;
use bevy::ecs::schedule::common_conditions;
use bytes::Bytes;
use futures_lite::AsyncReadExt;
use futures_lite::AsyncWriteExt;
use futures_lite::future;
use std::sync::Arc;
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::Ordering;

/// A program this runtime runs on a pseudoterminal and keeps running with
/// nothing showing it, spawned by [`PtySession::spawn`] as an entity of its
/// own, a child of nothing that shows it.
///
/// | Component | Holds |
/// | --- | --- |
/// | [`PtySessionKey`] | what names it, never given to another |
/// | [`PtySessionOwner`] | whose it is, the one caller it answers |
/// | [`PtySessionProcess`] | its program |
/// | [`PtySessionState`] | whether it runs, and how it ended |
/// | [`PtySize`] | its terminal's size as applied |
/// | [`PtyLog`] | all it printed, numbered |
///
/// It ends when its program exits, when its owner ends it
/// ([`end`](Self::end)) and when the runtime stops, each time with every job
/// the program started. Despawning it kills them at once. One whose program
/// exited stays [`KEPT`](Self::KEPT) for a reader that was away, or until
/// its owner ends it.
///
/// One another process holds is shown by a replica, the same components with
/// a [`PtySessionProcess`] that only passes on what it is asked
/// ([`replicate`](Self::replicate)).
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Component, Reflect)]
#[reflect(Component, Default)]
#[require(PtySessionState, PtySize)]
pub struct PtySession;

/// What names a [`PtySession`]. A timestamp this runtime mints once, so one
/// kept past its session's end names nothing, in this runtime or a later
/// one, rather than whatever was opened since.
#[derive(
	Debug,
	Clone,
	Copy,
	PartialEq,
	Eq,
	Hash,
	Deref,
	Component,
	Reflect,
	Serialize,
	Deserialize,
)]
#[component(immutable)]
#[reflect(Component)]
pub struct PtySessionKey(Tid);

/// Whose a [`PtySession`] is: whoever opened it.
#[derive(Debug, Clone, PartialEq, Eq, Deref, Component)]
#[component(immutable)]
pub struct PtySessionOwner(Caller);

/// Whether a [`PtySession`]'s program runs.
#[derive(
	Debug,
	Default,
	Clone,
	PartialEq,
	Eq,
	Component,
	Reflect,
	Serialize,
	Deserialize,
)]
#[serde(rename_all = "snake_case")]
#[reflect(Component, Default)]
pub enum PtySessionState {
	/// It runs.
	#[default]
	Running,
	/// It has exited, and its jobs with it.
	Ended {
		/// How.
		exit: PtyExit,
		/// When.
		ended: Timestamp,
	},
}

/// The program of a [`PtySession`], held by the task passing its bytes
/// between it and the session, which removing this ends.
#[derive(Component)]
pub struct PtySessionProcess {
	/// Its process id, where it is a process of this machine.
	pid: Option<u32>,
	/// Its command, as it may be shown.
	command: SmolStr,
	control: Arc<dyn PtyControl>,
	typed: PtyWriteSender,
	/// Closed once the program has ended and the session says so, `None` where
	/// another process holds the program, which alone knows.
	ended: Option<Receiver<()>>,
	/// Holds the program, ending it as it drops, or the way to one held
	/// elsewhere.
	_task: AsyncTask,
}

/// A [`PtySession`] another process holds, for this one to show it by
/// ([`PtySession::replicate`]).
pub struct PtyReplicaParts {
	/// What names it, there and here.
	pub key: PtySessionKey,
	/// Whose it is.
	pub owner: Caller,
	/// The command its program was started as.
	pub command: SmolStr,
	/// Its program's process id, where it is a process of this machine.
	pub pid: Option<u32>,
	/// Its terminal's size.
	pub size: PtySize,
	/// Its log as far as it is here, told the rest as it comes
	/// ([`PtyLog::mirror`]).
	pub log: PtyLog,
	/// Asks whoever holds it for a size, which its log then tells too, and for
	/// its end.
	pub control: Arc<dyn PtyControl>,
	/// Says which take of its lease it is typed by.
	pub typed_by: PtyTypedBy,
}

/// Which take of its lease a [`PtySession`] held elsewhere is typed by, told
/// with each write as it is typed: one passed on later says it still.
#[derive(Default, Clone)]
pub struct PtyTypedBy(Arc<AtomicUsize>);

impl PtyTypedBy {
	/// What is typed from here on is typed by the `take`th, counted from one,
	/// or by none.
	pub fn set(&self, take: Option<u64>) {
		self.0
			.store(take.unwrap_or_default() as usize, Ordering::Release);
	}

	fn get(&self) -> Option<u64> {
		match self.0.load(Ordering::Acquire) {
			0 => None,
			take => Some(take as u64),
		}
	}
}

/// Types to a [`PtySession`]'s program, each write whole and in order.
#[derive(Clone)]
struct PtyWriteSender {
	/// The writes, bounded by what they hold, never by their count.
	writes: Sender<PtyWrite>,
	/// The bytes of those the program has yet to read.
	waiting: Arc<AtomicUsize>,
	/// Wakes a write waiting for room.
	room: (Sender<()>, Receiver<()>),
	typed_by: PtyTypedBy,
}

/// Types to a [`PtySession`]'s program for whoever was let to, by the take of
/// its lease they had as this was made ([`PtySessionProcess::typist`]).
pub struct PtyTypist {
	typed: PtyWriteSender,
	typed_by: Option<u64>,
	is_replica: bool,
}

impl PtyTypist {
	/// Typed for a view, which is refused where another's has the lease,
	/// whether or not it has one itself.
	pub fn for_view(mut self) -> Self {
		self.typed_by.get_or_insert(0);
		self
	}

	/// Types `bytes` as [`PtySession::write`] does.
	///
	/// ## Errors
	/// Errors as [`PtySession::write`] does.
	pub async fn write(self, bytes: Bytes) -> Result {
		if !self.is_replica {
			return self.typed.send(bytes, PtyAnswer(None), None).await;
		}
		let (answer, answered) = PtyAnswer::awaited();
		self.typed.send(bytes, answer, self.typed_by).await?;
		answered.await
	}
}

/// What is typed to a [`PtySession`]'s program, read by whatever passes it on
/// to it. Dropped, the program is typed nothing more.
pub struct PtyWriteReceiver {
	writes: Receiver<PtyWrite>,
	waiting: Arc<AtomicUsize>,
	room: Sender<()>,
}

/// One write typed to a [`PtySession`]'s program.
pub struct PtyWrite {
	/// What is typed.
	pub bytes: Bytes,
	/// Told how it went.
	pub answer: PtyAnswer,
	/// The take of the lease it was typed by ([`PtyTypedBy`]), `0` for a view
	/// with none ([`PtyTypist::for_view`]) and `None` for no view.
	pub typed_by: Option<u64>,
}

/// Tells whoever asked something of a [`PtySession`]'s program whether it was
/// done. Dropped with nothing told, that is not known.
pub struct PtyAnswer(Option<Sender<Result<(), String>>>);

impl PtyAnswer {
	/// It was done, or the reason it was not, logged where nobody waits to be
	/// told.
	pub fn tell(self, answer: Result<(), String>) {
		match (self.0, answer) {
			// whoever asked may have stopped waiting
			(Some(sender), answer) => {
				sender.try_send(answer).ok();
			}
			(None, Err(reason)) => {
				warn!("a PTY session was not told what it was: {reason}")
			}
			(None, Ok(())) => {}
		}
	}

	/// One waited for, and what resolves to it.
	///
	/// ## Errors
	/// What it resolves to errors with the reason told, and where nothing was.
	pub fn awaited() -> (Self, impl Future<Output = Result>) {
		let (answer, answered) = async_channel::bounded(1);
		(Self(Some(answer)), async move {
			match answered.recv().await {
				Ok(Ok(())) => OK,
				Ok(Err(reason)) => bevybail!("{reason}"),
				Err(_) => bevybail!(
					"what holds the PTY session went without an answer, so \
					 whether it was done is not known"
				),
			}
		})
	}
}

impl PtyWriteSender {
	fn new(typed_by: PtyTypedBy) -> (Self, PtyWriteReceiver) {
		let (sender, writes) = async_channel::unbounded();
		let room = async_channel::bounded(1);
		let waiting = Arc::<AtomicUsize>::default();
		let receiver = PtyWriteReceiver {
			writes,
			waiting: waiting.clone(),
			room: room.0.clone(),
		};
		(
			Self {
				writes: sender,
				waiting,
				room,
				typed_by,
			},
			receiver,
		)
	}

	/// Whether less than [`TYPED`](PtySessionProcess::TYPED) waits for the
	/// program.
	fn has_room(&self) -> bool {
		self.waiting.load(Ordering::Acquire) < PtySessionProcess::TYPED
	}

	/// Types `bytes`, however much waits already, `answer` told how it went.
	fn push(
		&self,
		bytes: Bytes,
		answer: PtyAnswer,
		typed_by: Option<u64>,
	) -> Result {
		let len = bytes.len();
		self.waiting.fetch_add(len, Ordering::AcqRel);
		let write = PtyWrite {
			bytes,
			answer,
			typed_by,
		};
		self.writes.try_send(write).map_err(|_| {
			self.waiting.fetch_sub(len, Ordering::AcqRel);
			PtySession::program_ended()
		})
	}

	/// Types `bytes` once there is room, `answer` told how it went.
	async fn send(
		&self,
		bytes: Bytes,
		answer: PtyAnswer,
		typed_by: Option<u64>,
	) -> Result {
		while !self.has_room() {
			self.room
				.1
				.recv()
				.await
				.map_err(|_| PtySession::program_ended())?;
		}
		self.push(bytes, answer, typed_by)?;
		// one wake may be room for several
		if self.has_room() {
			self.room.0.try_send(()).ok();
		}
		OK
	}
}

impl PtyWriteReceiver {
	/// The next write, `None` once nothing can type.
	pub async fn next(&self) -> Option<PtyWrite> {
		let write = self.writes.recv().await.ok()?;
		self.waiting.fetch_sub(write.bytes.len(), Ordering::AcqRel);
		// a full channel has a wake waiting already
		self.room.try_send(()).ok();
		Some(write)
	}
}

impl Drop for PtyWriteReceiver {
	fn drop(&mut self) { self.room.close(); }
}

/// Tells a log how its session ended as the task feeding it stops, however
/// it does, so a reader of a session despawned is not left waiting.
struct TellEnd {
	log: PtyLog,
	exit: PtyExit,
}

impl Drop for TellEnd {
	fn drop(&mut self) {
		self.log
			.push(PtyEvent::Ended(core::mem::take(&mut self.exit)));
	}
}

impl PtySessionKey {
	/// The key written as `text`.
	pub fn parse(text: &str) -> Result<Self> {
		Tid::parse(text)?.xmap(Self).xok()
	}
}

impl core::fmt::Display for PtySessionKey {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		self.0.fmt(f)
	}
}

impl PtySessionProcess {
	/// Start passing bytes between `process` and the session at `entity`.
	fn new(
		entity: &mut EntityWorldMut,
		log: PtyLog,
		command: SmolStr,
		process: PtyProcess,
	) -> Self {
		let (typed, receiver) = PtyWriteSender::new(default());
		let (ending, ended) = async_channel::bounded(1);
		// made here, since a task may be cancelled before it first runs
		let tell_end = TellEnd {
			log,
			exit: default(),
		};
		Self {
			pid: process.pid,
			command,
			control: process.control.clone(),
			typed,
			ended: Some(ended),
			_task: entity.run_task(move |entity| {
				Self::hold(entity, tell_end, process, receiver, ending)
			}),
		}
	}

	/// The program's process id, where it is a process of this machine.
	pub fn pid(&self) -> Option<u32> { self.pid }

	/// Whether another process holds the program, this session a replica of the
	/// one there.
	pub fn is_replica(&self) -> bool { self.ended.is_none() }

	/// The command that started it.
	pub fn command(&self) -> &SmolStr { &self.command }

	/// Type `bytes` to the program without waiting, after all it was typed
	/// before.
	///
	/// ## Errors
	/// Errors where the program has read nothing for so long that 1 MiB waits
	/// for it, `bytes` then dropped: a warning, since the fault is the
	/// program's. One that has ended meanwhile is typed nothing.
	pub fn try_write(&self, bytes: Bytes) -> Result {
		if !self.typed.has_room() {
			return bevyhow!("`{}` reads nothing it is typed", self.command)
				.with_severity(Severity::Warning)
				.xmap(Err);
		}
		let typed_by = self.typed.typed_by.get();
		self.typed.push(bytes, PtyAnswer(None), typed_by).ok();
		OK
	}

	/// What types to the program by the lease as it now stands, however long
	/// that then waits.
	pub fn typist(&self) -> PtyTypist {
		PtyTypist {
			typed: self.typed.clone(),
			typed_by: self.typed.typed_by.get(),
			is_replica: self.is_replica(),
		}
	}

	/// The most bytes that wait for a program not reading them, 1 MiB: far
	/// more than a person or its terminal's answers leave.
	const TYPED: usize = 1024 * 1024;
	/// The most a program's output is read at once.
	const READ: usize = 16 * 1024;

	/// Passes bytes between the program and its session until it exits, then
	/// tells its end to the log and the entity, and drops `ending`.
	async fn hold(
		entity: AsyncEntity,
		mut tell_end: TellEnd,
		process: PtyProcess,
		typed: PtyWriteReceiver,
		ending: Sender<()>,
	) {
		let log = tell_end.log.clone();
		let PtyProcess {
			mut output,
			mut input,
			exit,
			..
		} = process;
		let read = async {
			let mut buffer = vec![0u8; Self::READ];
			loop {
				match output.read(&mut buffer).await {
					Ok(0) => break,
					Ok(read) => log.push(PtyEvent::Output(
						Bytes::copy_from_slice(&buffer[..read]),
					)),
					Err(err) => {
						warn!("a PTY session's output was lost: {err}");
						break;
					}
				}
				log.paced().await;
				// a program that never stops printing is always ready
				async_ext::yield_now().await;
			}
		};
		// a program that has closed its terminal is typed nothing more, and
		// what waits is refused as the channel closes
		let write = async move {
			while let Some(PtyWrite { bytes, .. }) = typed.next().await {
				if input.write_all(&bytes).await.is_err()
					|| input.flush().await.is_err()
				{
					break;
				}
			}
			drop(typed);
			future::pending().await
		};
		// the program works on its own time, whoever types to it on theirs
		let ran = future::or(future::zip(exit, read), write);
		let (exit, ()) = AsyncSpawner::idle(ran).await;
		let exit = PtyExit::of(exit);
		tell_end.exit = exit.clone();
		// told on the session first, so whoever reads its end finds it there,
		// and one despawned is gone already
		entity
			.insert(PtySessionState::Ended {
				exit,
				ended: Timestamp::now(),
			})
			.await
			.ok();
		drop(tell_end);
		drop(ending);
	}
}

impl PtySession {
	/// How long a session whose program exited is kept.
	pub const KEPT: Duration = Duration::from_mins(10);

	/// Hold `process`, started as `command` on a terminal of `size`, as a
	/// session of `owner`'s keeping at most `log_bytes` bytes of what it
	/// prints.
	pub fn spawn(
		world: &mut World,
		owner: Caller,
		command: impl Into<SmolStr>,
		size: PtySize,
		log_bytes: usize,
		process: PtyProcess,
	) -> (Entity, PtySessionKey) {
		let key = PtySessionKey(Tid::now());
		let log = PtyLog::new(log_bytes);
		log.push(PtyEvent::Resized(size));
		let mut entity =
			world.spawn((Self, key, PtySessionOwner(owner), size, log.clone()));
		let process =
			PtySessionProcess::new(&mut entity, log, command.into(), process);
		entity.insert(process);
		(entity.id(), key)
	}

	/// Show the session `held` by another process as one of this runtime's,
	/// its owner's to read and work the same way: a replica. `pass_on` hands
	/// what is typed to whoever holds it.
	///
	/// It lives as long as the entity does, which whoever spawned it despawns
	/// once the session there is gone. The runtime stopping, or despawning it,
	/// ends nothing.
	pub fn replicate<Fut>(
		world: &mut World,
		held: PtyReplicaParts,
		pass_on: impl 'static + Send + FnOnce(PtyWriteReceiver) -> Fut,
	) -> Entity
	where
		Fut: 'static + MaybeSend + Future<Output = ()>,
	{
		let (typed, receiver) = PtyWriteSender::new(held.typed_by);
		let mut entity = world.spawn_empty();
		let process = PtySessionProcess {
			pid: held.pid,
			command: held.command,
			control: held.control,
			typed,
			ended: None,
			_task: entity.run_task(move |_| pass_on(receiver)),
		};
		entity
			.insert((
				Self,
				held.key,
				PtySessionOwner(held.owner),
				held.size,
				held.log,
				process,
			))
			.id()
	}

	/// Type `bytes` to the program at `session`, waiting where it has yet to
	/// read what was typed before. Where another process holds the program, it
	/// has the bytes once this returns.
	///
	/// ## Errors
	/// Errors where the program has ended, or whoever holds it is gone.
	pub async fn write(session: &AsyncEntity, bytes: Bytes) -> Result {
		session
			.get::<PtySessionProcess, _>(PtySessionProcess::typist)
			.await?
			.write(bytes)
			.await
	}

	fn program_ended() -> BevyError {
		bevyhow!("the PTY session's program has ended")
	}

	/// Give `session`'s terminal `size`, told to its program and numbered in
	/// its log. Where another process holds the program, it has the size once
	/// this returns.
	///
	/// ## Errors
	/// Errors where the terminal is gone, or whoever holds it is.
	pub async fn resize(session: &AsyncEntity, size: PtySize) -> Result {
		let (answer, answered) = PtyAnswer::awaited();
		session
			.with(move |mut session| Self::ask_size(&mut session, size, answer))
			.await??;
		answered.await
	}

	/// [`resize`](Self::resize), for whoever holds the world. Where another
	/// process holds the program it is asked, the session's log telling once
	/// it has.
	///
	/// ## Errors
	/// Errors as [`resize`](Self::resize) does.
	pub fn apply_size(session: &mut EntityWorldMut, size: PtySize) -> Result {
		Self::ask_size(session, size, PtyAnswer(None))
	}

	fn ask_size(
		session: &mut EntityWorldMut,
		size: PtySize,
		answer: PtyAnswer,
	) -> Result {
		if let PtySessionState::Ended { .. } =
			session.get_or_else::<PtySessionState>()?
		{
			return Err(Self::program_ended());
		}
		let process = session.get_or_else::<PtySessionProcess>()?;
		process.control.resize(size, answer)?;
		if process.is_replica() {
			// its log tells of it once it is
			return OK;
		}
		session
			.get_or_else::<PtyLog>()?
			.push(PtyEvent::Resized(size));
		session.insert(size);
		OK
	}

	/// End `session`: its program and every job it started, then the session
	/// itself, a reader of it given the last of the output first.
	///
	/// ## Errors
	/// Errors where a process outlives being killed, the session then left
	/// as it is.
	pub async fn end(session: &AsyncEntity) -> Result {
		let (control, ended) = session
			.get::<PtySessionProcess, _>(|process| {
				(process.control.clone(), process.ended.clone())
			})
			.await?;
		match ended {
			// whoever holds it lets go of one that has ended too
			None => control.end().await?,
			Some(ended) if ended.is_closed() => {}
			Some(ended) => {
				control.end().await?;
				ended.recv().await.ok();
			}
		}
		// another asking to end it may have despawned it first
		session.despawn().await.ok();
		OK
	}

	/// Ends every session held here, whoever's it is, a replica left.
	///
	/// ## Errors
	/// Errors where one does not end, the rest ended all the same.
	pub async fn end_all(world: &AsyncWorld) -> Result {
		let sessions = world
			.with(|world: &mut World| {
				world
					.query::<(Entity, &PtySessionProcess)>()
					.iter(world)
					.filter(|(_, process)| !process.is_replica())
					.map(|(session, _)| session)
					.collect::<Vec<_>>()
			})
			.await;
		let mut ended = OK;
		for session in sessions {
			ended = ended.and(Self::end(&world.entity(session)).await);
		}
		ended
	}

	/// System: let go of each session that ended [`KEPT`](Self::KEPT) ago.
	fn forget_ended(
		sessions: Populated<
			(Entity, &PtySessionState, Option<&PtySessionProcess>),
			With<Self>,
		>,
		mut commands: Commands,
	) {
		let before = Timestamp::now() - Self::KEPT;
		// a replica is let go by what feeds it
		for (entity, ..) in sessions.iter().filter(|(_, state, process)| {
			!process.is_some_and(PtySessionProcess::is_replica)
				&& matches!(state, PtySessionState::Ended { ended, .. } if *ended < before)
		}) {
			commands.entity(entity).try_despawn();
		}
	}

	/// System: end every session held here as the runtime stops, before its process
	/// exits, since an exit runs no destructor.
	fn end_on_exit(sessions: Populated<&PtySessionProcess>) {
		let ends = sessions
			.iter()
			.filter(|process| {
				process
					.ended
					.as_ref()
					.is_some_and(|ended| !ended.is_closed())
			})
			.map(|process| process.control.end())
			.collect::<Vec<_>>();
		for ended in async_ext::block_on(async_ext::join_all(ends)) {
			if let Err(err) = ended {
				warn!("a PTY session outlived its runtime: {err}");
			}
		}
	}
}

/// Finds the [`PtySession`]s a caller owns, the one way a caller's request
/// reaches one.
#[derive(SystemParam)]
pub struct PtySessionQuery<'w, 's> {
	sessions: Query<
		'w,
		's,
		(
			Entity,
			&'static PtySessionKey,
			&'static PtySessionOwner,
			&'static PtySessionProcess,
			&'static PtySessionState,
			&'static PtySize,
			&'static PtyLog,
		),
		With<PtySession>,
	>,
}

/// One [`PtySession`] as its owner is told of it.
#[derive(Debug, Clone, PartialEq, Reflect, Serialize, Deserialize)]
#[reflect(Serialize, Deserialize)]
pub struct PtySessionInfo {
	/// What names it.
	pub key: Tid,
	/// The command its program was started as.
	pub command: SmolStr,
	/// Its program's process id, where it runs and is a process of this
	/// machine.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub pid: Option<u32>,
	/// Its terminal's size.
	pub size: PtySize,
	/// The number of the last entry of its log.
	pub latest: u64,
	/// How it ended, `None` while it runs.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub ended: Option<PtyExit>,
}

impl PtySessionQuery<'_, '_> {
	/// The session `key` names, where it is `caller`'s: one of another's is
	/// refused as one that never was, telling nobody what others run. An
	/// anonymous caller owns none, being whoever asks.
	pub fn owned(&self, caller: &Caller, key: PtySessionKey) -> Result<Entity> {
		self.sessions
			.iter()
			.find(|session| *session.1 == key && caller.is_owner(session.2))
			.map(|session| session.0)
			.ok_or_else(|| {
				HttpError::new(
					StatusCode::NOT_FOUND,
					format!("{caller} owns no PTY session {key}"),
				)
				.into()
			})
	}

	/// Every session of `caller`'s, oldest first.
	pub fn list(&self, caller: &Caller) -> Vec<PtySessionInfo> {
		let mut sessions = self
			.sessions
			.iter()
			.filter(|session| caller.is_owner(session.2))
			.map(|(_, key, _, process, state, size, log)| PtySessionInfo {
				key: **key,
				command: process.command.clone(),
				// an ended program's may name another by now
				pid: process.pid.filter(|_| *state == PtySessionState::Running),
				size: *size,
				latest: log.entries().last_seq(),
				ended: match state {
					PtySessionState::Running => None,
					PtySessionState::Ended { exit, .. } => Some(exit.clone()),
				},
			})
			.collect::<Vec<_>>();
		sessions.sort_by_key(|session| session.key);
		sessions
	}
}

/// Ends each [`PtySession`] with the runtime, and forgets one that ended.
#[derive(Default)]
pub struct PtySessionPlugin;

impl Plugin for PtySessionPlugin {
	fn build(&self, app: &mut App) {
		app.register_type::<PtySession>()
			.register_type::<PtySessionKey>()
			.register_type::<PtySessionState>()
			.register_type::<PtySize>()
			.add_systems(Update, PtySession::forget_ended)
			.add_systems(
				Last,
				PtySession::end_on_exit
					.before(AppExitSet)
					.run_if(common_conditions::on_message::<AppExit>),
			);
	}
}

#[cfg(test)]
mod test {
	use super::PtyAnswer;
	use super::PtyWriteSender;
	use crate::prelude::*;
	use beet_core::prelude::*;
	use bytes::Bytes;
	use futures_lite::AsyncWrite;
	use futures_lite::future;
	use std::io;
	use std::pin::Pin;
	use std::task::Context;
	use std::task::Poll;

	/// Drives `func` over a world of sessions, with one of `ada`'s whose
	/// program is scripted.
	async fn with_script<Out: 'static>(
		log_bytes: usize,
		func: impl 'static + AsyncFnOnce(AsyncEntity, ScriptedPty, PtyLog) -> Out,
	) -> Out {
		let mut world = (AsyncPlugin, PtySessionPlugin).into_world();
		world
			.run_async_local_then(async move |world| {
				let (process, script) = ScriptedPty::new();
				let (entity, log) = world
					.with(move |world: &mut World| {
						let (entity, _) = PtySession::spawn(
							world,
							account("ada"),
							"script",
							default(),
							log_bytes,
							process,
						);
						let log = world.entity(entity).get::<PtyLog>();
						(entity, log.unwrap().clone())
					})
					.await;
				func(world.entity(entity), script, log).await
			})
			.await
	}

	fn account(name: &str) -> Caller {
		Did::parse(&format!("did:web:{name}.example"))
			.unwrap()
			.xmap(Caller::Account)
	}

	/// What `reader` is given until it has `count` entries or its last.
	async fn read(reader: &mut PtyLogReader, count: usize) -> Vec<PtyEntry> {
		let mut entries = Vec::new();
		while entries.len() < count
			&& let Some(LogRead::Entries(read)) = reader.next().await.unwrap()
		{
			entries.extend(read);
		}
		entries
	}

	/// What the program prints and each size applied are one order, read by
	/// two readers alike, one away while it was told.
	#[beet_core::test]
	async fn numbers_output_and_sizes_together() {
		with_script(PtyLog::DEFAULT_BOUND, async |session, script, log| {
			let size = PtySize::new(100, 30).unwrap();
			// from the first size on, since a reader of what is to come begins
			// where the log ends at its first read, which "one" may be ahead of
			let mut watching = log.subscribe(Some(1));
			script.print("one");
			read(&mut watching, 1).await[0].seq.xpect_eq(2);
			PtySession::resize(&session, size).await.unwrap();
			script.resized().await.xpect_eq(Some(size));
			script.print("two");
			let watched = read(&mut watching, 2).await;
			watched
				.iter()
				.map(|entry| &entry.event)
				.collect::<Vec<_>>()
				.xpect_eq(vec![
					&PtyEvent::Resized(size),
					&PtyEvent::Output("two".into()),
				]);
			read(&mut log.subscribe(Some(2)), 2).await.xpect_eq(watched);
			session
				.get_cloned::<PtySize>()
				.await
				.unwrap()
				.xpect_eq(size);
			PtySession::write(&session, Bytes::from_static(&[0, 3, 255]))
				.await
				.unwrap();
			script
				.typed()
				.await
				.unwrap()
				.to_vec()
				.xpect_eq(vec![0, 3, 255]);
		})
		.await;
	}

	/// A program's exit ends its session with the last of its output read,
	/// which then takes nothing typed and no size, and stays to be read.
	#[beet_core::test]
	async fn ends_with_its_program() {
		with_script(PtyLog::DEFAULT_BOUND, async |session, script, log| {
			script.print("last");
			script.exit(3);
			let exit = PtyExit {
				code: Some(3),
				failure: None,
			};
			read(&mut log.subscribe(Some(1)), 9)
				.await
				.into_iter()
				.map(|entry| entry.event)
				.collect::<Vec<_>>()
				.xpect_eq(vec![
					PtyEvent::Output("last".into()),
					PtyEvent::Ended(exit.clone()),
				]);
			PtySession::write(&session, "x".into())
				.await
				.unwrap_err()
				.to_string()
				.xpect_contains("has ended");
			let info = session
				.with_state::<PtySessionQuery, _>(|_, sessions| {
					sessions.list(&account("ada"))
				})
				.await
				.unwrap();
			info[0].ended.xpect_eq(Some(exit));
			PtySession::end(&session).await.unwrap();
			session.is_alive().await.xpect_false();
		})
		.await;
	}

	/// A session ended by its owner, and one despawned, each tell a reader
	/// so.
	#[beet_core::test]
	async fn tells_a_reader_its_end() {
		for is_ended in [true, false] {
			with_script(
				PtyLog::DEFAULT_BOUND,
				async move |session, _script, log| {
					let mut reader = log.subscribe(Some(1));
					match is_ended {
						true => PtySession::end(&session).await.unwrap(),
						false => session.despawn().await.unwrap(),
					}
					let entries = read(&mut reader, 9).await;
					entries.len().xpect_eq(1);
					matches!(entries[0].event, PtyEvent::Ended(_)).xpect_true();
				},
			)
			.await;
		}
	}

	/// REGRESSION: a session despawned before its task first ran told its
	/// reader nothing, which waited for good.
	#[beet_core::test]
	async fn tells_the_end_of_one_never_begun() {
		let mut world = (AsyncPlugin, PtySessionPlugin).into_world();
		let (process, _script) = ScriptedPty::new();
		let (session, _) = PtySession::spawn(
			&mut world,
			Caller::Package,
			"script",
			default(),
			PtyLog::DEFAULT_BOUND,
			process,
		);
		let log = world.entity(session).get::<PtyLog>().unwrap().clone();
		world.despawn(session);
		world
			.run_async_local_then(async move |_| {
				read(&mut log.subscribe(Some(1)), 1).await
			})
			.await[0]
			.event
			.xpect_eq(PtyEvent::Ended(default()));
	}

	/// A program printing past what is kept is never held up, its reader told
	/// what it missed.
	#[beet_core::test]
	async fn keeps_the_newest() {
		with_script(4 * 1024, async |_session, script, log| {
			let mut slow = log.subscribe(Some(0));
			read(&mut slow, 1).await[0].seq.xpect_eq(1);
			for i in 0..100 {
				script.print(vec![i; 1024]);
			}
			script.exit(0);
			// its first size, what it printed and its end
			poll_ext::poll(|| {
				match log.entries().last_seq() {
					102 => ControlFlow::Break(()),
					_ => ControlFlow::Continue(()),
				}
				.xok()
			})
			.await
			.unwrap();
			let Some(LogRead::TooSlow { oldest }) = slow.next().await.unwrap()
			else {
				panic!("the reader was passed by");
			};
			slow.next().await.unwrap().xpect_none();
			let Some(LogRead::Outdated { oldest: told }) =
				log.subscribe(Some(5)).next().await.unwrap()
			else {
				panic!("the cursor is outdated");
			};
			told.xpect_eq(oldest);
			(oldest > 90).xpect_true();
		})
		.await;
	}

	/// The session's own terminal is given every entry once and in order,
	/// however far past the bound its program prints, which waits for it.
	#[beet_core::test]
	async fn a_program_waits_for_its_own_terminal() {
		with_script(PtyLog::MIN_BOUND, async |_, script, log| {
			let mut taken = log.take();
			let line = |line: usize| format!("{line:04096}");
			for number in 0..40 {
				script.print(line(number));
			}
			while !log.entries().outpaces_terminal() {
				async_ext::yield_now().await;
			}
			// half the bound and the entry that passed it, however long it waits
			let most = PtyLog::MIN_BOUND / 2 + 5 * 1024;
			while taken.len() < 41 {
				async_ext::yield_now().await;
				log.entries().untaken_bytes().xpect_less_than(most);
				taken.extend(log.take());
			}
			taken
				.iter()
				.map(|entry| entry.seq)
				.collect::<Vec<_>>()
				.xpect_eq((1..=41).collect::<Vec<_>>());
			taken
				.into_iter()
				.skip(1)
				.map(|entry| entry.event)
				.collect::<Vec<_>>()
				.xpect_eq(
					(0..40)
						.map(|number| PtyEvent::Output(line(number).into()))
						.collect::<Vec<_>>(),
				);
			log.take().xpect_empty();
		})
		.await;
	}

	/// REGRESSION: what was typed faster than the runtime's tasks ran was lost
	/// past the 64th write, a key among the moves of a pointer. A program is
	/// typed all of it in order.
	#[beet_core::test]
	async fn types_every_write() {
		with_script(PtyLog::DEFAULT_BOUND, async |session, script, _| {
			session
				.get::<PtySessionProcess, _>(|process| {
					for number in 0..500 {
						process.try_write(format!("{number}").into()).unwrap();
					}
				})
				.await
				.unwrap();
			for number in 0..500 {
				script
					.typed()
					.await
					.xpect_eq(Some(Bytes::from(format!("{number}"))));
			}
		})
		.await;
	}

	/// The input of a program that reads nothing.
	struct Unread;

	impl AsyncWrite for Unread {
		fn poll_write(
			self: Pin<&mut Self>,
			_: &mut Context<'_>,
			_: &[u8],
		) -> Poll<io::Result<usize>> {
			Poll::Pending
		}

		fn poll_flush(
			self: Pin<&mut Self>,
			_: &mut Context<'_>,
		) -> Poll<io::Result<()>> {
			Poll::Pending
		}

		fn poll_close(
			self: Pin<&mut Self>,
			_: &mut Context<'_>,
		) -> Poll<io::Result<()>> {
			Poll::Ready(Ok(()))
		}
	}

	/// A program reading nothing is typed no more once 1 MiB waits for it,
	/// past the one write it is being given.
	#[beet_core::test]
	fn an_unread_program_is_typed_no_more() {
		let mut world = (AsyncPlugin, PtySessionPlugin).into_world();
		let (mut process, _script) = ScriptedPty::new();
		process.input = Box::new(Unread);
		let (session, _) = PtySession::spawn(
			&mut world,
			Caller::Package,
			"script",
			default(),
			PtyLog::DEFAULT_BOUND,
			process,
		);
		let process = world.entity(session).get::<PtySessionProcess>().unwrap();
		process.try_write("held".into()).unwrap();
		process
			.try_write(vec![0; PtySessionProcess::TYPED].into())
			.unwrap();
		process
			.try_write("lost".into())
			.unwrap_err()
			.to_string()
			.xpect_contains("`script` reads nothing");
	}

	/// A write that may wait does until there is room, and is typed next.
	#[beet_core::test]
	async fn a_write_waits_for_room() {
		let (typed, program) = PtyWriteSender::new(default());
		typed
			.push(
				vec![0; PtySessionProcess::TYPED].into(),
				PtyAnswer(None),
				None,
			)
			.unwrap();
		let mut waiting =
			Box::pin(typed.send("after".into(), PtyAnswer(None), None));
		future::poll_once(&mut waiting).await.is_none().xpect_true();
		program
			.next()
			.await
			.unwrap()
			.bytes
			.len()
			.xpect_eq(PtySessionProcess::TYPED);
		waiting.await.unwrap();
		program
			.next()
			.await
			.unwrap()
			.bytes
			.xpect_eq(Bytes::from("after"));
	}

	/// REGRESSION: a program that prints nothing kept its runtime from ever
	/// settling, though nothing of the runtime's was at work.
	#[beet_core::test]
	async fn a_waiting_program_is_no_work() {
		let mut world = (AsyncPlugin, PtySessionPlugin).into_world();
		let (process, script) = ScriptedPty::new();
		let (session, _) = PtySession::spawn(
			&mut world,
			Caller::Package,
			"script",
			default(),
			PtyLog::DEFAULT_BOUND,
			process,
		);
		script.print("beets");
		AsyncRunner::settle_async_tasks(&mut world).await;
		world.resource::<AsyncSpawner>().in_flight().xpect_eq(0);
		// what it printed first is in by then
		let log = world.entity(session).get::<PtyLog>().unwrap();
		log.entries().last_seq().xpect_eq(2);
	}

	/// A session is ended before its runtime's process exits, and one whose
	/// program exited is let go of in time.
	#[beet_core::test]
	fn ends_with_its_runtime() {
		let mut app = App::new();
		app.add_plugins((AsyncPlugin, PtySessionPlugin));
		let (process, script) = ScriptedPty::new();
		PtySession::spawn(
			app.world_mut(),
			Caller::Package,
			"script",
			default(),
			PtyLog::DEFAULT_BOUND,
			process,
		);
		app.update();
		script.is_ended().xpect_false();
		app.world_mut().write_message(AppExit::Success);
		app.update();
		script.is_ended().xpect_true();

		#[cfg(all(feature = "fs", target_os = "linux"))]
		{
			let process =
				ChildProcess::new("sh").with_args(["-c", "sleep 1013 & wait"]);
			let process = PtyProcess::spawn(process, default()).unwrap();
			let stat = format!("/proc/{}/stat", process.pid.unwrap());
			PtySession::spawn(
				app.world_mut(),
				Caller::Package,
				"sh",
				default(),
				PtyLog::DEFAULT_BOUND,
				process,
			);
			app.update();
			fs_ext::exists(&stat).unwrap().xpect_true();
			app.world_mut().write_message(AppExit::Success);
			app.update();
			fs_ext::read_to_string(&stat)
				.is_ok_and(|stat| !stat.contains(") Z"))
				.xpect_false();
		}

		let ended = |ago: Duration| PtySessionState::Ended {
			exit: default(),
			ended: Timestamp::now() - ago,
		};
		let world = app.world_mut();
		let recent = world.spawn((PtySession, ended(default()))).id();
		let past = PtySession::KEPT + Duration::from_secs(1);
		let old = world.spawn((PtySession, ended(past))).id();
		app.update();
		app.world().get_entity(recent).is_ok().xpect_true();
		app.world().get_entity(old).is_err().xpect_true();
	}

	/// A session is found by its owner alone, and by nobody unnamed.
	#[beet_core::test]
	async fn answers_its_owner_alone() {
		with_script(PtyLog::DEFAULT_BOUND, async |session, _script, _| {
			let key = session.get_cloned::<PtySessionKey>().await.unwrap();
			let found = async |caller: Caller| {
				session
					.with_state::<PtySessionQuery, _>(move |_, sessions| {
						(
							sessions.owned(&caller, key).is_ok(),
							sessions.list(&caller).len(),
						)
					})
					.await
					.unwrap()
			};
			found(account("ada")).await.xpect_eq((true, 1));
			for other in [account("bob"), Caller::Package, Caller::Anonymous] {
				found(other).await.xpect_eq((false, 0));
			}
		})
		.await;
	}
}
