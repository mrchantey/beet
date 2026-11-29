//! [`ThreadJoins`], windows joining a thread one at a time per directory.
use crate::prelude::*;
use beet_core::prelude::*;
use std::sync::Arc;

/// How any window joins a thread it shares a runtime with, one at a time per
/// directory: a join lock for each table store and filled directory, so two
/// first joins never both create a thread, and a held thread is started
/// once however many join at once.
#[derive(Default, Resource)]
pub struct ThreadJoins(HashMap<(String, FwdPath), Arc<async_lock::Mutex<()>>>);

impl ThreadJoins {
	/// Join the thread entity `window` onto `resolved`, under its
	/// directory's lock:
	///
	/// - resolve again, since the answer an open got may be stale;
	/// - with no `hold`, join the window, ie a navigated group chat;
	/// - with a `hold`, the route's [`HoldThread`] and the route, find the
	///   canonical window live on the thread ([`ThreadWindows::canonical`]),
	///   else start one ([`HeldThread`]), then join the window onto the
	///   canonical window's thread after it, so a thread it creates holds its
	///   seed, relate the window to the held thread ([`Attends`]) and begin
	///   its behavior if it has not begun.
	///
	/// A window despawned while it waits for the lock joins nothing. One
	/// carrying `--new`, or on a `new` mount, resolves to no thread, so it
	/// starts a canonical window of its own beside any other, each still at
	/// most one per thread. A thread mounting no store is joined as it is,
	/// having no directory to share.
	///
	/// ## Errors
	///
	/// Errors as [`Thread::join`] and [`HeldThread`]'s start, and for a
	/// `hold` on a thread mounting no store.
	pub async fn join(
		world: &AsyncWorld,
		window: Entity,
		mut resolved: ResolvedThread,
		hold: Option<(HoldThread, Entity)>,
	) -> Result {
		let Some(directory) = resolved.directory() else {
			if let Some((_, route)) = hold {
				bevybail!(
					"the `HoldThread` of {route} holds the thread its \
					 `MountThreadStore` names, and the thread resolved mounts none"
				);
			}
			return Thread::join(world, window, resolved).await;
		};
		let lock = world
			.with(move |world: &mut World| {
				world.resource_mut::<ThreadJoins>().lock(directory)
			})
			.await;
		let _joining = lock.lock_arc().await;
		// a window gone while it waited joins nothing
		if !world
			.with(move |world: &mut World| world.get_entity(window).is_ok())
			.await
		{
			return Ok(());
		}
		resolved.refresh().await?;
		let Some((hold, route)) = hold else {
			return Thread::join(world, window, resolved).await;
		};
		let live = resolved.thread().as_ref().map(Thread::id);
		let canonical = world
			.with(move |world: &mut World| {
				live.and_then(|id| {
					world.with_state::<ThreadWindows, _>(|windows| {
						windows.canonical(id, window)
					})
				})
			})
			.await;
		let canonical = match canonical {
			Some(canonical) => canonical,
			None => {
				HeldThread::start(world, route, &hold, &resolved, lock.clone())
					.await?
			}
		};
		let (thread, root) = world
			.with(move |world: &mut World| {
				(
					world.get::<Thread>(canonical).cloned(),
					HeldThread::of(world, canonical),
				)
			})
			.await;
		let joined = match thread {
			Some(thread) => {
				Thread::join(world, window, resolved.with_thread(thread)).await
			}
			None => Err(bevyhow!("the canonical window {canonical} despawned")),
		};
		// a held thread left unattended, ie its first window gone, is released
		let attends = joined.is_ok();
		world
			.with(move |world: &mut World| {
				let Some(root) = root else {
					return;
				};
				if attends && let Ok(mut window) = world.get_entity_mut(window)
				{
					window.insert(Attends(root));
					HeldThread::begin(world, root);
				}
				HeldThread::release(world, root);
			})
			.await;
		joined
	}

	/// The join lock of `directory`, forgetting those no join or held
	/// thread holds.
	fn lock(
		&mut self,
		directory: (String, FwdPath),
	) -> Arc<async_lock::Mutex<()>> {
		self.0.retain(|_, lock| Arc::strong_count(lock) > 1);
		self.0.entry(directory).or_default().clone()
	}
}
