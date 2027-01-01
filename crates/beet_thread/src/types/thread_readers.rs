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
			judged.and_then(|judged| judged.0.get(&caller)?.standing())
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
	/// Errors with [`CLOSED`](Self::CLOSED), for the person to read.
	pub fn assert_may_read(&self, item: Entity, window: Entity) -> Result {
		match self.may_read(item, window) {
			MayRead::Yes => Ok(()),
			_ => Err(BevyhowError::new(Self::CLOSED).into()),
		}
	}

	/// Whether `caller` may read what `store` keeps, an account asked of the
	/// package's space where its folder is read by members or a role. One the
	/// space does not answer for now may not.
	pub(crate) async fn judge(
		world: &AsyncWorld,
		anchor: Entity,
		store: &ThreadStore,
		caller: Caller,
	) -> bool {
		let mut asked = DocCaller::new(caller);
		if store.needs_access() && asked.caller.did().is_some() {
			let access = async {
				let anchor = world.entity(anchor);
				let space = CallerAccessResolver::space(&anchor).await?;
				CallerAccessResolver::resolve(&space, &asked.caller).await
			};
			match access.await {
				Ok(access) => asked = asked.with_access(access),
				Err(err) => warn!(
					"what somebody is in the package's space did not read, so \
					 a thread its members read is closed to them: {err}"
				),
			}
		}
		store.may_read(&asked)
	}

	/// Judge whoever `item` is shown to where that is asked of the package's
	/// space and not known yet, so a page rendered once says one thing or the
	/// other. A [`PageWindow`] is judged as it opens.
	#[cfg(feature = "ui")]
	pub(crate) async fn settle(world: &AsyncWorld, item: Entity) {
		let asking = world
			.with(move |world: &mut World| {
				let window = world.get::<ThreadRef>(item)?.thread();
				world.with_state::<ThreadReaders, _>(|readers| {
					let (store, opened, _, _, is_paged) =
						readers.windows.get(window).ok()?;
					if is_paged
						|| readers.may_read(item, window) != MayRead::Asking
					{
						return None;
					}
					let store = store.or_else(|| opened?.store().as_ref())?;
					(window, store.clone(), readers.pages.caller(item)).xsome()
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
		let may_read = Self::judge(world, window, store, caller.clone()).await;
		world
			.with(move |world: &mut World| {
				JudgedReaders::write(world, window, caller, Some(may_read))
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

/// What each account was found to be let read of the window this is on, where
/// its folder asks the package's space, and what whoever its page is for was
/// told as it opened. An answer stands for [`SpaceMembers::BOUND`] and is asked
/// again at half that while anything is shown to them, so one still asked of
/// never lapses and one from an earlier visit says nothing.
#[derive(Debug, Default, Component)]
pub(crate) struct JudgedReaders(HashMap<Caller, JudgedReader>);

/// One [`JudgedReaders`] answer.
#[derive(Debug)]
struct JudgedReader {
	/// The last answer and when it was given, `None` until the first.
	answer: Option<(bool, Instant)>,
	/// When it was last asked.
	asked: Instant,
}

impl JudgedReader {
	/// The last answer, where it still stands.
	fn standing(&self) -> Option<bool> {
		self.answer
			.filter(|(_, answered)| answered.elapsed() < SpaceMembers::BOUND)
			.map(|(may_read, _)| may_read)
	}
}

impl JudgedReaders {
	/// Write that `caller` was judged on `window`, `None` as they are asked
	/// of, which leaves the last answer standing.
	pub(crate) fn write(
		world: &mut World,
		window: Entity,
		caller: Caller,
		may_read: Option<bool>,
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
		// whoever is long gone is forgotten
		judged
			.0
			.retain(|_, held| held.asked.elapsed() < SpaceMembers::BOUND);
		let now = Instant::now();
		let held = judged.0.get(&caller).and_then(|held| held.answer);
		judged.0.insert(caller, JudgedReader {
			answer: may_read.map(|may_read| (may_read, now)).or(held),
			asked: now,
		});
	}

	/// Age every answer and asking past where one stands.
	#[cfg(test)]
	pub(crate) fn lapse(&mut self) {
		let lapsed = Instant::now().checked_sub(SpaceMembers::BOUND).unwrap();
		for judged in self.0.values_mut() {
			judged.asked = lapsed;
			judged.answer =
				judged.answer.map(|(may_read, _)| (may_read, lapsed));
		}
	}

	/// Whether `caller` has yet to be asked of, or their answer is half way
	/// to lapsing.
	fn is_due(&self, caller: &Caller) -> bool {
		self.0.get(caller).is_none_or(|judged| {
			judged.asked.elapsed() >= SpaceMembers::BOUND / 2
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
			move |world: &mut World| {
				JudgedReaders::write(world, window, caller, None)
			}
		});
		commands.run_local(async move |world: AsyncWorld| -> Result {
			match store.filter(|_| !is_closed) {
				Some(store) => {
					ThreadReaders::judge_and_write(
						&world, window, &store, caller,
					)
					.await;
					Ok(())
				}
				None => PageWindow::reopen(&world, window).await,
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
			Navigator::reload(world.entity(surface)).await
		});
	}
}
