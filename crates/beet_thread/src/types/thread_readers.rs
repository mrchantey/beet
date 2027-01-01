//! [`ThreadReaders`], who a window's thread is shown to.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_router::prelude::*;
use bevy::ecs::system::SystemParam;

/// Who the thread of a window is shown to: each view, composer and voice bar
/// bound to it ([`ThreadRef`](crate::prelude::ThreadRef)) is judged by whoever
/// its page is for ([`PageReaderQuery`]), by the `read` of the folder keeping
/// the thread ([`DocFolder::read`]). Whoever runs this process reads every one,
/// and a thread no folder keeps, ie one written in a page, is theirs alone.
///
/// A [`PageWindow`] is judged before its thread is looked for, so a page says
/// the same ([`CLOSED`](Self::CLOSED)) whether or not there is one, and holds
/// nothing of it.
#[derive(SystemParam)]
pub struct ThreadReaders<'w, 's> {
	pages: PageReaderQuery<'w, 's>,
	windows: Query<
		'w,
		's,
		(
			Option<&'static ThreadStore>,
			Option<&'static OpenedThread>,
			Option<&'static JudgedReaders>,
			Has<RemoteThread>,
			Has<PageWindow>,
		),
	>,
}

/// Whether somebody may read a window's thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MayRead {
	/// They may.
	Yes,
	/// They may not, and are told [`ThreadReaders::CLOSED`].
	No,
	/// Not known yet, ie while what they are in the package's space is read,
	/// so nothing is shown and nothing is said.
	Asking,
}

impl ThreadReaders<'_, '_> {
	/// What stands where a thread somebody may not read would be, the same
	/// where there is none.
	pub const CLOSED: &'static str = "No thread here is open to you.";
	/// What something asked of a thread is told while whether its asker may
	/// read it is not known yet.
	pub const ASKING: &'static str =
		"Who may read this is being asked, so try again in a moment.";

	/// Whether the thread of `window` is shown where `item` is: a view or a
	/// composer on some page, or the window itself on its own.
	pub fn may_read(&self, item: Entity, window: Entity) -> MayRead {
		let caller = self.pages.caller(item);
		let Ok((store, opened, judged, is_remote, is_paged)) =
			self.windows.get(window)
		else {
			return MayRead::No;
		};
		// another runtime sent what it let this one read
		if caller == Caller::Package || is_remote {
			return MayRead::Yes;
		}
		if let Some(may_read) =
			judged.and_then(|judged| judged.0.get(&caller)?.standing(&caller))
		{
			return may_read.into();
		}
		match store.or_else(|| opened?.store().as_ref()) {
			// one of no account is nothing in any space
			Some(store) if store.needs_access() && caller.did().is_some() => {
				MayRead::Asking
			}
			Some(store) => store.may_read(&DocCaller::new(caller)).into(),
			// its page is opening it
			None if is_paged => MayRead::Asking,
			None => MayRead::No,
		}
	}

	/// Refuse whatever `item` asks of `window` where the thread is not shown
	/// there.
	///
	/// ## Errors
	///
	/// Errors for the person to read: with [`CLOSED`](Self::CLOSED), and where
	/// it is not known yet with [`ASKING`](Self::ASKING).
	pub fn assert_may_read(&self, item: Entity, window: Entity) -> Result {
		let refusal = match self.may_read(item, window) {
			MayRead::Yes => return OK,
			MayRead::No => Self::CLOSED,
			MayRead::Asking => Self::ASKING,
		};
		Err(BevyhowError::new(refusal).into())
	}

	/// Whether `caller` may read what `store` keeps and when that was so, an
	/// account asked of the package's space where its folder is read by members
	/// or a role, and `None` where the space does not answer.
	pub(crate) async fn judge(
		world: &AsyncWorld,
		anchor: Entity,
		store: &ThreadStore,
		caller: Caller,
	) -> Option<Judgement> {
		let asked = DocCaller::new(caller);
		let Some(did) =
			asked.caller.did().filter(|_| store.needs_access()).cloned()
		else {
			return Judgement::now(store.may_read(&asked)).xsome();
		};
		let access = async {
			let anchor = world.entity(anchor);
			let space = CallerAccessResolver::space(&anchor).await?;
			space.confirmed_access(&did, JudgedReader::FRESH).await
		};
		let (access, confirmed) = match access.await {
			Ok(answer) => answer,
			Err(err) => {
				warn!(
					"what somebody is in the package's space did not read, so \
					 whether they read a thread of its members is not known: \
					 {err}"
				);
				return None;
			}
		};
		let is_unread = matches!(access, CallerAccess::Unread { .. });
		let may_read = store.may_read(&asked.with_access(access));
		// one its word is not needed for reads all the same
		(may_read || !is_unread).then_some(Judgement {
			may_read,
			confirmed: confirmed.xsome(),
		})
	}

	/// Judge whoever `item` is shown to as its page is built, where that is
	/// asked of the package's space, so a page rendered once says one thing or
	/// the other, and never by what an earlier visit was told. A
	/// [`PageWindow`] is judged as it opens.
	#[cfg(feature = "ui")]
	pub(crate) async fn settle(world: &AsyncWorld, item: Entity) {
		let asking = world
			.with(move |world: &mut World| {
				let window = world.get::<ThreadRef>(item)?.thread();
				world.with_state::<ThreadReaders, _>(|readers| {
					let (store, opened, _, _, is_paged) =
						readers.windows.get(window).ok()?;
					let store = store
						.or_else(|| opened?.store().as_ref())
						.filter(|store| !is_paged && store.needs_access())?;
					let caller = readers.pages.caller(item);
					caller.did()?;
					(window, store.clone(), caller).xsome()
				})
			})
			.await;
		if let Some((window, store, caller)) = asking {
			Self::judge_and_write(world, window, &store, caller).await;
		}
	}

	/// [`judge`](Self::judge) `caller` and write the answer on `window`.
	async fn judge_and_write(
		world: &AsyncWorld,
		window: Entity,
		store: &ThreadStore,
		caller: Caller,
	) {
		let judged = Self::judge(world, window, store, caller.clone()).await;
		world
			.with(move |world: &mut World| {
				JudgedReaders::write(world, window, caller, judged)
			})
			.await;
	}
}

impl From<bool> for MayRead {
	fn from(may_read: bool) -> Self {
		match may_read {
			true => Self::Yes,
			false => Self::No,
		}
	}
}

/// Whether somebody may read a thread, and when that was so.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Judgement {
	pub may_read: bool,
	/// When the package's space last said what they are in it, or when they
	/// were judged where that turns on nothing of theirs there. `None` where it
	/// never answered, so they may not for now.
	pub confirmed: Option<Timestamp>,
}

impl Judgement {
	/// Judged now.
	pub fn now(may_read: bool) -> Self {
		Self {
			may_read,
			confirmed: Timestamp::now().xsome(),
		}
	}
}

/// What each account was found to be let read of the window this is on, where
/// its folder asks the package's space, and what whoever its page is for was
/// told as it opened. While anything is shown to an account it is asked of again
/// each few seconds ([`JudgedReader::AGAIN`]), which costs what
/// [`SpaceMembers::access`] does: a read of the package's tables for a group's or
/// a list the package keeps, and a call of the space's host for a person's. An
/// answer never outlives [`SpaceMembers::BOUND`] from when the space gave it.
/// What one of no account may read turns on nothing that changes, so it is asked
/// once.
#[derive(Debug, Default, Component)]
pub(crate) struct JudgedReaders(HashMap<Caller, JudgedReader>);

/// One [`JudgedReaders`] answer.
#[derive(Debug)]
struct JudgedReader {
	/// The last answer, `None` until the first.
	answer: Option<Judgement>,
	/// When it was last asked.
	asked: Instant,
}

impl JudgedReader {
	/// How long until one still shown a thread is asked of again.
	const AGAIN: Duration = Duration::from_secs(10);
	/// How long after it was last asked an answer is anybody's still.
	const KEPT: Duration = Duration::from_secs(30);
	/// How old a reading of the space may be for one who goes on reading, so
	/// it is read again before the last lapses.
	const FRESH: Duration =
		SpaceMembers::BOUND.saturating_sub(Duration::from_secs(60));

	/// The last answer of `caller`, where it still stands.
	fn standing(&self, caller: &Caller) -> Option<bool> {
		let bound = SpaceMembers::BOUND.as_millis() as i64;
		// one from after now was dated by a clock since stepped back, so how
		// old it is cannot be told
		let is_within = |confirmed: Timestamp| {
			(0..bound)
				.contains(&(Timestamp::now().millis() - confirmed.millis()))
		};
		self.answer
			.filter(|answer| {
				caller.did().is_none()
					|| (self.asked.elapsed() < Self::KEPT
						&& answer.confirmed.is_none_or(is_within))
			})
			.map(|answer| answer.may_read)
	}
}

impl JudgedReaders {
	/// Write that `caller` is being asked of on `window`, which leaves the last
	/// answer standing.
	pub(crate) fn ask(world: &mut World, window: Entity, caller: Caller) {
		Self::with(world, window, caller, |_| {});
	}

	/// Forget what was found of `caller`, asked of already: they are not known
	/// of until they are judged again.
	pub(crate) fn forget(world: &mut World, window: Entity, caller: Caller) {
		Self::with(world, window, caller, |held| held.answer = None);
	}

	/// Write that `caller` was judged on `window`. One the space does not
	/// answer of keeps an answer still standing, and else may not read, and an
	/// answer from before one still standing is none.
	pub(crate) fn write(
		world: &mut World,
		window: Entity,
		caller: Caller,
		judged: Option<Judgement>,
	) {
		Self::with(world, window, caller.clone(), |held| match judged {
			Some(judged) => {
				let newest = held
					.standing(&caller)
					.and(held.answer)
					.and_then(|answer| answer.confirmed);
				if judged.confirmed >= newest {
					held.answer = judged.xsome();
				}
			}
			None if held.standing(&caller).is_some() => {}
			None => {
				held.answer = Judgement {
					may_read: false,
					confirmed: None,
				}
				.xsome();
			}
		});
	}

	/// Change what is held of `caller`, asked of now, forgetting whoever is
	/// long gone.
	fn with(
		world: &mut World,
		window: Entity,
		caller: Caller,
		change: impl FnOnce(&mut JudgedReader),
	) {
		let Ok(mut window) = world.get_entity_mut(window) else {
			return;
		};
		if !window.contains::<Self>() {
			window.insert(Self::default());
		}
		let Some(mut judged) = window.get_mut::<Self>() else {
			return;
		};
		judged.0.retain(|caller, held| {
			caller.did().is_none() || held.asked.elapsed() < SpaceMembers::BOUND
		});
		let held = judged.0.entry(caller).or_insert_with(|| JudgedReader {
			answer: None,
			asked: Instant::now(),
		});
		change(held);
		held.asked = Instant::now();
	}

	/// Whether `caller` has yet to be asked of, or was a while ago and is an
	/// account or was never answered of.
	fn is_due(&self, caller: &Caller) -> bool {
		self.0.get(caller).is_none_or(|judged| {
			(caller.did().is_some() || judged.answer.is_none())
				&& judged.asked.elapsed() >= JudgedReader::AGAIN
		})
	}
}

/// System: judge whoever a window's thread is to be shown to and is not known
/// of ([`MayRead::Asking`]), again once that was long ago, so somebody taken out
/// of a group stops reading what is open before them. A page's window closed to
/// whoever it was built for ([`ClosedWindow`]) is opened once the page is for
/// somebody who may read it, ie who signed in since.
pub(crate) fn judge_readers(
	readers: ThreadReaders,
	#[cfg(feature = "ui")] items: Query<(Entity, &ThreadRef)>,
	paged: Query<Entity, With<PageWindow>>,
	closed: Query<(), With<ClosedWindow>>,
	mut commands: AsyncCommands,
) {
	let shown = paged.iter().map(|window| (window, window));
	#[cfg(feature = "ui")]
	let shown = shown.chain(
		items
			.iter()
			.map(|(item, thread_ref)| (item, thread_ref.thread())),
	);
	let mut asking = HashSet::new();
	for (item, window) in shown {
		let caller = readers.pages.caller(item);
		let Ok((store, opened, judged, is_remote, _)) =
			readers.windows.get(window)
		else {
			continue;
		};
		if caller == Caller::Package
			|| is_remote
			|| judged.is_some_and(|judged| !judged.is_due(&caller))
		{
			continue;
		}
		let store = store
			.or_else(|| opened?.store().as_ref())
			.filter(|store| store.needs_access() && caller.did().is_some())
			.cloned();
		let is_closed = closed.contains(window);
		if (store.is_none() && !is_closed)
			|| !asking.insert((window, caller.clone()))
		{
			continue;
		}
		commands.commands.queue({
			let caller = caller.clone();
			move |world: &mut World| JudgedReaders::ask(world, window, caller)
		});
		commands.run_local(async move |world: AsyncWorld| -> Result {
			if let Some(store) = store.filter(|_| !is_closed) {
				ThreadReaders::judge_and_write(&world, window, &store, caller)
					.await;
				return OK;
			}
			match PageWindow::reopen(&world, window).await {
				// its page left while it opened
				Err(_) if !world.entity(window).is_alive().await => OK,
				opened => opened,
			}
		});
	}
}

/// On a [`PageWindow`] whose page is being left ([`leave_closed`]).
#[cfg(feature = "ui")]
#[derive(Component)]
pub(crate) struct LeavingWindow;

/// System: load afresh the page of each open [`PageWindow`] whose thread is no
/// longer whoever it is for's to read, ie who signed out, so they take no more
/// part in it: nobody attends its behavior for them and no voice stays on.
#[cfg(feature = "ui")]
pub(crate) fn leave_closed(
	readers: ThreadReaders,
	opened: Query<
		Entity,
		(
			With<PageWindow>,
			Or<(With<ThreadStore>, With<OpenedThread>)>,
			Without<LeavingWindow>,
		),
	>,
	surfaces: beet_ui::prelude::SurfaceQuery,
	navigators: Query<(), With<Navigator>>,
	mut commands: AsyncCommands,
) {
	for window in opened.iter() {
		if readers.may_read(window, window) != MayRead::No {
			continue;
		}
		let Some(surface) = surfaces
			.surface_of(window)
			.filter(|surface| navigators.contains(*surface))
		else {
			continue;
		};
		commands.commands.entity(window).try_insert(LeavingWindow);
		commands.run_local(async move |world: AsyncWorld| -> Result {
			let reloaded = Navigator::reload(world.entity(surface)).await;
			// its page bound still, ie the load failed: closed as it is, and
			// left again in a while
			time_ext::sleep(JudgedReader::KEPT).await;
			world
				.with(move |world: &mut World| {
					if let Ok(mut window) = world.get_entity_mut(window) {
						window.remove::<LeavingWindow>();
					}
				})
				.await;
			match world.entity(surface).is_alive().await {
				true => reloaded,
				false => OK,
			}
		});
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// A space that stops answering keeps the last answer until it lapses by
	/// its own date, and somebody never answered of may not read.
	#[beet_core::test]
	fn an_answer_stands_until_it_lapses() {
		let mut world = World::new();
		let window = world.spawn_empty().id();
		let caller =
			Caller::Account(Did::parse("did:web:bea.example").unwrap());
		let standing = |world: &World| {
			world
				.get::<JudgedReaders>(window)
				.and_then(|judged| judged.0.get(&caller)?.standing(&caller))
		};
		JudgedReaders::ask(&mut world, window, caller.clone());
		standing(&world).xpect_none();
		JudgedReaders::write(&mut world, window, caller.clone(), None);
		standing(&world).xpect_eq(Some(false));

		let now = Judgement::now(true);
		JudgedReaders::write(&mut world, window, caller.clone(), Some(now));
		JudgedReaders::ask(&mut world, window, caller.clone());
		JudgedReaders::write(&mut world, window, caller.clone(), None);
		standing(&world).xpect_eq(Some(true));

		let bound = SpaceMembers::BOUND.as_millis() as i64;
		let long_ago = Judgement {
			confirmed: now.confirmed.map(|confirmed| {
				Timestamp::from_millis(confirmed.millis() - bound)
			}),
			..now
		};
		// one found before the last is passed over
		JudgedReaders::write(
			&mut world,
			window,
			caller.clone(),
			Some(Judgement {
				may_read: false,
				..long_ago
			}),
		);
		standing(&world).xpect_eq(Some(true));
		// but not before one dated by a clock since stepped back
		JudgedReaders::write(
			&mut world,
			window,
			caller.clone(),
			Some(Judgement {
				confirmed: now.confirmed.map(|confirmed| {
					Timestamp::from_millis(confirmed.millis() + bound)
				}),
				..now
			}),
		);
		standing(&world).xpect_none();
		JudgedReaders::write(
			&mut world,
			window,
			caller.clone(),
			Some(Judgement::now(false)),
		);
		standing(&world).xpect_eq(Some(false));
		JudgedReaders::forget(&mut world, window, caller.clone());
		JudgedReaders::write(
			&mut world,
			window,
			caller.clone(),
			Some(long_ago),
		);
		standing(&world).xpect_none();
		JudgedReaders::write(&mut world, window, caller.clone(), None);
		standing(&world).xpect_eq(Some(false));
	}
}
