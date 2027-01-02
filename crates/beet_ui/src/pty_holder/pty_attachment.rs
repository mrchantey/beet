//! [`PtyAttachment`], a session of this world's told to a runtime that shows a
//! replica of it.
use super::session_connection::*;
use super::session_messages::*;
use crate::prelude::*;
use crate::pty_view::pty_terminal::PtyUnseen;
use async_channel::Receiver;
use async_channel::Sender;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// A session told over one [`PtySessionConnection`] to the replica another runtime
/// has of it, and what that runtime asks of it done here: what a
/// [`PtyHolder`] and a [`PtySessionServer`] each answer
/// [`PtySessionAsk::Attach`] with.
pub(super) struct PtyAttachment;

/// Whoever is being told of the sessions here, each sent to where they may
/// have changed.
#[derive(Default, Resource)]
pub(super) struct PtyWatchers(Vec<Sender<()>>);

impl PtyWatchers {
	/// Tells `changed` too, letting go of each that has since left.
	fn push(&mut self, changed: Sender<()>) {
		self.0.retain(|changed| !changed.is_closed());
		self.0.push(changed);
	}

	/// Tells each that no more will change.
	#[cfg(all(feature = "pty_holder", unix))]
	pub(super) fn hang_up(&mut self) { self.0.clear(); }

	/// System: whoever watches is told as a session comes and goes.
	pub(super) fn tell(
		mut watchers: ResMut<PtyWatchers>,
		came: Query<(), Added<PtySession>>,
		mut gone: RemovedComponents<PtySession>,
	) {
		if !came.is_empty() || gone.read().count() > 0 {
			// a full channel has a change waiting already
			watchers.0.retain(|changed| {
				!matches!(
					changed.try_send(()),
					Err(async_channel::TrySendError::Closed(_))
				)
			});
		}
	}
}

/// On a session: whoever waits to type to it until a replica's take of its
/// lease is heard of, each told by its channel closing.
#[derive(Default, Component)]
pub(super) struct AwaitedTakes(Vec<AwaitedTake>);

struct AwaitedTake {
	replica: Tid,
	take: u64,
	/// Held until then, or until whoever waits no longer does.
	heard: Sender<()>,
}

/// On a view of a session standing for one runtime's attachment to it: the
/// lease and focus of that runtime's own view are this one's here.
#[derive(Component)]
pub(super) struct AttachedView {
	told: Sender<AttachedEvent>,
	/// What names the replica it stands for.
	replica: Tid,
	/// Whether it was told that another's view holds the lease, `None` for not
	/// told yet.
	is_lease_elsewhere: Option<bool>,
	/// The number of its last take of the lease, `None` while it has given it
	/// up or lost it.
	take: Option<u64>,
	/// The number of the last take heard of, whatever became of it.
	taken: u64,
	/// Whether it is to be told the terminal as it next stands.
	wants_terminal: Option<Sender<HeldTerminal>>,
}

impl PtyAttachment {
	/// What the sessions here are, those of `caller` alone where there is one.
	pub(super) fn greeting(
		world: &mut World,
		caller: Option<&Caller>,
	) -> PtySessionGreeting {
		let mut sessions = world
			.query_filtered::<(
				&PtySessionKey,
				&PtySessionOwner,
				&PtySessionProcess,
			), With<PtySession>>()
			.iter(world)
			.filter(|(_, owner, _)| caller.is_none_or(|caller| caller.is_owner(owner)))
			.map(|(key, owner, process)| {
				(**key, GreetedPtySession {
					key: key.to_string().into(),
					// none is left out, whatever its owner is
					owner: GreetedPtySession::owner_of(owner)
						.unwrap_or_default(),
					command: process.command().clone(),
				})
			})
			.collect::<Vec<_>>();
		sessions.sort_by_key(|(key, _)| *key);
		PtySessionGreeting {
			version: PtySessionGreeting::VERSION,
			sessions: sessions
				.into_iter()
				.map(|(_, session)| session)
				.collect(),
		}
	}

	/// Tells of the sessions here now and at each change, those of `caller`
	/// alone where there is one, until the other end hangs up.
	pub(super) async fn watch(
		world: AsyncWorld,
		lines: PtySessionConnection,
		caller: Option<Caller>,
	) -> Result {
		let PtySessionConnection {
			mut read,
			mut write,
		} = lines;
		// one waiting tells of every change until it is taken
		let (changed, changes) = async_channel::bounded(1);
		world
			.with(move |world: &mut World| {
				world.resource_mut::<PtyWatchers>().push(changed);
			})
			.await;
		let telling = async {
			let mut last = None;
			loop {
				let caller = caller.clone();
				let held = world
					.with(move |world: &mut World| {
						let mut held = world
							.query_filtered::<(&PtySessionKey, &PtySessionOwner), With<PtySession>>(
							)
							.iter(world)
							.map(|(key, owner)| HeldPtySession {
								key: *key,
								owner: (**owner).clone(),
							})
							.filter(|held| {
								caller.as_ref().is_none_or(|caller| {
									caller.is_owner(&held.owner)
								})
							})
							.collect::<Vec<_>>();
						held.sort_by_key(|session| *session.key);
						held
					})
					.await;
				if last.as_ref() != Some(&held) {
					write.send(&held).await?;
					last = Some(held);
				}
				if changes.recv().await.is_err() {
					return OK;
				}
			}
		};
		let hung_up = async {
			// it says nothing more, so this is its end
			while read.next::<Value>().await?.is_some() {}
			OK
		};
		futures_lite::future::or(telling, hung_up).await
	}

	/// Types what `lines` says to the program of `session`, answering each in
	/// order, `replica` typing by the lease as its `take` where it has one.
	/// What another view holds the lease against is refused, unless no view
	/// types it and `is_view_needed` is not said.
	pub(super) async fn write(
		world: &AsyncWorld,
		mut lines: PtySessionConnection,
		session: Entity,
		replica: Option<Tid>,
		take: Option<u64>,
		is_view_needed: bool,
	) -> Result {
		if let (Some(replica), Some(take @ 1..)) = (replica, take) {
			Self::hear_take(world, session, replica, take).await;
		}
		let is_view = is_view_needed || take.is_some();
		while let Some(WrittenBytes(bytes)) = lines.read.next().await? {
			// by the lease as it is looked at, whenever the bytes then go on
			let typist = world
				.with(move |world: &mut World| {
					Self::typist(world, session, replica, is_view)
				})
				.await;
			let typed: PtySessionAnswer<()> = match typist {
				// what carries this fills behind a program reading nothing,
				// and whoever types waits
				Ok(typist) => typist
					.write(bytes)
					.await
					.map_err(|err| err.to_string().trim().to_string()),
				Err(refusal) => Err(refusal),
			};
			lines.write.send(&typed).await?;
		}
		OK
	}

	/// What types to `session`, for a view of `replica` where it `is_view`:
	/// refused then while another view holds the lease.
	fn typist(
		world: &World,
		session: Entity,
		replica: Option<Tid>,
		is_view: bool,
	) -> PtySessionAnswer<PtyTypist> {
		let typist = world
			.get::<PtySessionProcess>(session)
			.ok_or("the PTY session is gone")?
			.typist();
		match is_view {
			false => Ok(typist),
			true if Self::is_free_for(world, session, replica) => {
				Ok(typist.for_view())
			}
			true => {
				Err("another view holds the lease of this PTY session, so \
				 nothing was typed"
					.into())
			}
		}
	}

	/// Resolves once the lease `replica` took as its `take`th is heard of here,
	/// which it is told over the connection it is attached by, or that is given
	/// up on.
	async fn hear_take(
		world: &AsyncWorld,
		session: Entity,
		replica: Tid,
		take: u64,
	) {
		let (heard, hearing) = async_channel::bounded::<()>(1);
		world
			.with(move |world: &mut World| {
				let is_heard = world
					.query::<(&AttachedView, &SubjectRef)>()
					.iter(world)
					.any(|(view, subject)| {
						subject.subject() == session
							&& view.replica == replica
							&& view.taken >= take
					});
				if !is_heard
					&& let Ok(mut session) = world.get_entity_mut(session)
				{
					let mut awaited =
						session.entry::<AwaitedTakes>().or_default();
					let mut awaited = awaited.get_mut();
					// each that stopped waiting
					awaited.0.retain(|awaited| !awaited.heard.is_closed());
					awaited.0.push(AwaitedTake {
						replica,
						take,
						heard,
					});
				}
			})
			.await;
		async_ext::timeout(PtySessionDial::ANSWER, hearing.recv())
			.await
			.ok();
	}

	/// Whether nobody holds the lease of `session` but the view standing for
	/// `replica`.
	fn is_free_for(
		world: &World,
		session: Entity,
		replica: Option<Tid>,
	) -> bool {
		let Ok(session) = world.get_entity(session) else {
			return false;
		};
		match session.get::<LeaseHolder>() {
			Some(holder) => replica.is_some_and(|replica| {
				world
					.get::<AttachedView>(holder.view())
					.is_some_and(|view| view.replica == replica)
			}),
			None => !session.contains::<LeaseElsewhere>(),
		}
	}

	/// The session at `key` where it is `caller`'s.
	pub(super) async fn owned(
		world: &AsyncWorld,
		key: PtySessionKey,
		caller: Caller,
	) -> Result<Entity> {
		world
			.with(move |world: &mut World| {
				world.with_state::<PtySessionQuery, _>(|sessions| {
					sessions.owned(&caller, key)
				})
			})
			.await
	}

	/// Tells `lines` of the session at `key` from `cursor` on, and does what
	/// it asks of it, until either is gone.
	pub(super) async fn attach(
		world: AsyncWorld,
		lines: PtySessionConnection,
		key: PtySessionKey,
		caller: Caller,
		replica: Tid,
		cursor: Option<u64>,
		with_log: bool,
	) -> Result {
		let PtySessionConnection {
			mut read,
			mut write,
		} = lines;
		let Ok(session) = Self::owned(&world, key, caller.clone()).await else {
			// one of another's is one that never was
			write.send(&AttachedEvent::Gone).await?;
			return OK;
		};
		let (told, telling) = async_channel::unbounded();
		// a surface of its own, with whoever the runtime vouches for at it
		let view = world
			.with(move |world: &mut World| {
				Self::detach(world, session, replica);
				let surface = world
					.spawn((
						SurfaceCaller(caller),
						SurfaceRef::self_referential(),
					))
					.id();
				world
					.spawn((
						ChildOf(surface),
						View::new(Rkey::from(*key)),
						RemoteViewRoom::default(),
						AttachedView {
							told,
							replica,
							is_lease_elsewhere: None,
							take: None,
							taken: 0,
							wants_terminal: None,
						},
					))
					.id()
			})
			.await;

		let asked = async {
			while let Some(op) = read.next::<AttachedOp>().await? {
				Self::act(&world, session, view, op).await?;
			}
			OK
		};
		let telling = Self::tell(
			&world, session, view, cursor, with_log, telling, &mut write,
		);
		futures_lite::future::or(telling, asked).await
	}

	/// Lets go of the attachment `replica` has to `session` over a connection
	/// since cut, whose end may not have been read here yet.
	fn detach(world: &mut World, session: Entity, replica: Tid) {
		let surfaces = world
			.query::<(&AttachedView, &SubjectRef, &ChildOf)>()
			.iter(world)
			.filter(|(view, subject, _)| {
				view.replica == replica && subject.subject() == session
			})
			.map(|(.., surface)| surface.parent())
			.collect::<Vec<_>>();
		for surface in surfaces {
			world.entity_mut(surface).despawn();
		}
	}

	/// Sends what follows `cursor`, a terminal first where there is none or
	/// the entries after it are no longer kept.
	async fn tell(
		world: &AsyncWorld,
		session: Entity,
		view: Entity,
		mut cursor: Option<u64>,
		mut with_log: bool,
		telling: Receiver<AttachedEvent>,
		write: &mut PtySessionWriter,
	) -> Result {
		let Ok(log) = world.entity(session).get_cloned::<PtyLog>().await else {
			return write.send(&AttachedEvent::Gone).await;
		};
		'terminal: loop {
			let seq = match cursor.take() {
				Some(seq) => seq,
				None => {
					let (wants, terminal) = async_channel::bounded(1);
					world
						.entity(view)
						.with(move |mut view| {
							if let Some(mut view) =
								view.get_mut::<AttachedView>()
							{
								view.wants_terminal = Some(wants);
							}
						})
						.await?;
					// closed unanswered where the session went meanwhile
					let Ok(terminal) = terminal.recv().await else {
						return write.send(&AttachedEvent::Gone).await;
					};
					let seq = terminal.seq;
					if core::mem::take(&mut with_log) {
						Self::tell_log(&log, seq, write).await?;
					}
					write.send(&AttachedEvent::Terminal(terminal)).await?;
					seq
				}
			};
			let mut reader = log.subscribe(Some(seq));
			let mut is_over = false;
			loop {
				enum Next {
					Read(Option<LogRead<PtyEntry>>),
					Told(Option<AttachedEvent>),
				}
				let told = async {
					Next::Told(telling.recv().await.ok()).xok::<BevyError>()
				};
				let next = match is_over {
					true => told.await?,
					false => {
						let read =
							async { Next::Read(reader.next().await?).xok() };
						futures_lite::future::or(told, read).await?
					}
				};
				match next {
					Next::Read(Some(LogRead::Entries(entries))) => {
						write.send(&AttachedEvent::Entries(entries)).await?
					}
					// its cursor is no longer kept, or is of no log of this
					// holder's: given where the terminal stands instead
					Next::Read(Some(_)) => continue 'terminal,
					Next::Read(None) => is_over = true,
					Next::Told(Some(told)) => write.send(&told).await?,
					// its view left with the session
					Next::Told(None) => {
						return write.send(&AttachedEvent::Gone).await;
					}
				}
			}
		}
	}

	/// Sends every entry `log` keeps up to `last`.
	async fn tell_log(
		log: &PtyLog,
		last: u64,
		write: &mut PtySessionWriter,
	) -> Result {
		let history = log.entries();
		write
			.send(&AttachedEvent::Log {
				bound: history.bound(),
			})
			.await?;
		let mut told = 0;
		while told < last {
			let mut entries = history.after(told).await?;
			entries.retain(|entry| entry.seq <= last);
			let Some(newest) = entries.last() else { break };
			told = newest.seq;
			write.send(&AttachedEvent::Entries(entries)).await?;
		}
		OK
	}

	async fn act(
		world: &AsyncWorld,
		session: Entity,
		view: Entity,
		op: AttachedOp,
	) -> Result {
		if let AttachedOp::Ask {
			ask,
			what: AttachedAsk::End,
		} = op
		{
			let session = world.entity(session);
			let view = world.entity(view);
			// what else it asks is not held up by a program slow to end
			world
				.run_async(async move |_| {
					let answer: PtySessionAnswer<()> =
						PtySession::end(&session)
							.await
							.map_err(|err| err.to_string().trim().to_string());
					view.get::<AttachedView, _>(move |view| {
						view.told
							.try_send(AttachedEvent::Answered { ask, answer })
							.ok()
					})
					.await
					// gone with the session, which it is told
					.ok();
				})
				.await;
			return OK;
		}
		world
			.with(move |world: &mut World| {
				Self::apply(world, session, view, op)
			})
			.await
	}

	fn apply(
		world: &mut World,
		session: Entity,
		view: Entity,
		op: AttachedOp,
	) -> Result {
		let Ok(mut entity) = world.get_entity_mut(view) else {
			// its session is gone, which it is told
			return OK;
		};
		let is_leased = entity.contains::<LeaseHolderOf>();
		match op {
			AttachedOp::TakeLease { take, resumes } => {
				let mut replica = None;
				if let Some(mut attached) = entity.get_mut::<AttachedView>() {
					attached.take = Some(take);
					attached.taken = take;
					replica = Some(attached.replica);
				}
				let is_anothers = world
					.get::<LeaseHolder>(session)
					.is_some_and(|holder| holder.view() != view);
				if resumes && is_anothers {
					// taken while it was cut off
					world.with_state::<Query<&mut AttachedView>, _>(
						|mut views| Self::lose_take(&mut views, view),
					);
				} else {
					world.with_state::<LeaseQuery, _>(|mut leases| {
						let caller = leases.caller(view);
						leases.take(view, &caller)
					})?;
					world.flush();
				}
				if let Some(mut awaited) =
					world.get_mut::<AwaitedTakes>(session)
				{
					awaited.0.retain(|awaited| {
						!awaited.heard.is_closed()
							&& (Some(awaited.replica) != replica
								|| awaited.take > take)
					});
				}
			}
			AttachedOp::GiveUpLease => {
				if let Some(mut attached) = entity.get_mut::<AttachedView>() {
					attached.take = None;
				}
				match is_leased {
					true => entity.remove::<(LeaseHolderOf, Focus)>(),
					false => entity.insert(RemoteViewRoom(None)),
				};
			}
			AttachedOp::Offer(size) => {
				let size = UVec2::new(size.cols().into(), size.rows().into());
				entity.insert(RemoteViewRoom(Some(size)));
			}
			AttachedOp::SetFocus(true) if is_leased => {
				entity.insert(Focus::default());
			}
			AttachedOp::SetFocus(false) => {
				entity.remove::<Focus>();
			}
			// of a lease lost meanwhile, which it is being told
			AttachedOp::SetFocus(_) => {}
			AttachedOp::Ask { ask, what } => {
				let answer = match what {
					AttachedAsk::Resize(size) => PtySession::apply_size(
						&mut world.get_entity_mut(session)?,
						size,
					),
					// ended by whoever may wait for it
					AttachedAsk::End => return OK,
				}
				.map_err(|err| err.to_string().trim().to_string());
				if let Some(attached) = world.get::<AttachedView>(view) {
					attached
						.told
						.try_send(AttachedEvent::Answered { ask, answer })
						.ok();
				}
			}
			AttachedOp::MarkSeen { row, cols } => {
				let mut session = world.get_entity_mut(session)?;
				if session
					.get::<TerminalEmulator>()
					.is_some_and(|emulator| emulator.size().x == cols)
					&& let Some(mut unseen) = session.get_mut::<PtyUnseen>()
				{
					**unseen = unseen.max(row);
				}
			}
		}
		OK
	}

	/// Observer: a runtime whose view lost the lease to another is told so.
	pub(super) fn tell_lease_lost(
		ev: On<Remove<LeaseHolderOf>>,
		mut views: Query<&mut AttachedView>,
	) {
		Self::lose_take(&mut views, ev.entity);
	}

	/// Tells the runtime `view` stands for that its last take is over.
	fn lose_take(views: &mut Query<&mut AttachedView>, view: Entity) {
		if let Ok(mut view) = views.get_mut(view)
			&& let Some(take) = view.take.take()
		{
			view.told.try_send(AttachedEvent::LeaseLost { take }).ok();
		}
	}

	/// System: an attachment nobody is told of anymore goes, its lease with it,
	/// however its connection ended: hung up, cut, or dropped by whoever answered
	/// it.
	pub(super) fn leave_with_connection(
		views: Query<(&AttachedView, &ChildOf)>,
		mut commands: Commands,
	) {
		for (view, surface) in views.iter() {
			if view.told.is_closed() {
				commands.entity(surface.parent()).try_despawn();
			}
		}
	}

	/// System: each attachment is told whether another's view holds the lease of
	/// its session, as that changes.
	pub(super) fn tell_lease_elsewhere(
		mut views: Query<(Entity, &mut AttachedView, &SubjectRef)>,
		leases: Query<&LeaseHolder>,
	) {
		for (entity, mut view, subject) in views.iter_mut() {
			let is_elsewhere = leases
				.get(subject.subject())
				.is_ok_and(|lease| lease.view() != entity);
			if view.is_lease_elsewhere != Some(is_elsewhere) {
				view.is_lease_elsewhere = Some(is_elsewhere);
				view.told
					.try_send(AttachedEvent::LeaseElsewhere(is_elsewhere))
					.ok();
			}
		}
	}

	/// System: each session is offered the room of the attachment sizing it
	/// ([`SizingViews`]), as a view here offers that of its box.
	pub(super) fn offer_rooms(
		sizing: SizingViews,
		rooms: Query<&RemoteViewRoom>,
		mut offered: Query<&mut OfferedSize>,
		mut commands: Commands,
	) {
		for (view, session) in sizing.iter() {
			let Ok(RemoteViewRoom(Some(room))) = rooms.get(view) else {
				continue;
			};
			let room = OfferedSize(*room);
			match offered.get_mut(session) {
				Ok(mut offered) => {
					offered.set_if_neq(room);
				}
				Err(_) => {
					commands.entity(session).try_insert(room);
				}
			}
		}
	}

	/// System: each attachment asking for its session's terminal is given it,
	/// once what the log was told so far is read into it.
	pub(super) fn give_terminals(
		mut views: Query<(&mut AttachedView, &SubjectRef)>,
		sessions: Query<(
			&TerminalEmulator,
			&TerminalFeed,
			&PtyLog,
			&PtyUnseen,
			&PtySessionProcess,
			&PtySessionState,
		)>,
	) {
		for (mut view, subject) in views.iter_mut() {
			if view.wants_terminal.is_none() {
				continue;
			}
			let Ok((emulator, feed, log, unseen, process, state)) =
				sessions.get(subject.subject())
			else {
				continue;
			};
			if !feed.is_empty() {
				continue;
			}
			if let Some(wants) = view.wants_terminal.take() {
				wants
					.try_send(HeldTerminal {
						seq: log.taken(),
						unseen: **unseen,
						command: process.command().clone(),
						pid: process.pid(),
						state: state.clone(),
						is_leased_elsewhere: view
							.is_lease_elsewhere
							.unwrap_or_default(),
						snapshot: emulator.snapshot(),
					})
					.ok();
			}
		}
	}

	/// Observer: an attachment whose session is gone goes too, which its
	/// runtime is told.
	pub(super) fn leave_with_session(
		ev: On<Remove<SubjectRef>>,
		views: Query<&ChildOf, With<AttachedView>>,
		mut commands: Commands,
	) {
		if let Ok(surface) = views.get(ev.entity) {
			commands.entity(surface.parent()).try_despawn();
		}
	}
}
