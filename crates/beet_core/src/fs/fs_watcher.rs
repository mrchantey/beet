//! File system watcher with glob filtering.
//!
//! This module provides [`FsWatcher`], a component for watching directories for
//! file system changes. It coalesces a burst of changes into one event and
//! supports glob-based filtering to include or exclude specific paths.
//!
//! # Usage
//!
//! Add the [`FsWatcher`] component to an entity to start watching a directory.
//! File system events will be delivered as [`DirEvent`] triggers on that entity.
//!
//! A directory not there yet is waited for, and one removed is followed as it
//! is made again.

use crate::prelude::*;
pub use async_channel::Receiver;
pub use async_channel::Sender;
use notify::EventKind;
use notify::RecursiveMode;
use notify::Watcher;
use notify::event::CreateKind;
use notify::event::ModifyKind;
use notify::event::RemoveKind;
use std::path::Path;
use std::time::Duration;

/// A file watcher with glob patterns.
///
/// All matches against `include` and `exclude` patterns will be normalized
/// to forward slashes.
///
/// Removing the component (or despawning the entity) stops the watcher,
/// releasing the os watches.
///
/// A [`path`](Self::path) that is not there, or is removed or moved away, is
/// waited for: made, the event says so and names each file already in it.
#[derive(Debug, Clone, Component)]
#[component(on_add = start_fs_watcher, on_remove = stop_fs_watcher)]
pub struct FsWatcher {
	/// The path to watch, there or not.
	pub path: AbsPath,
	/// Glob filter for paths to include/exclude, matched against each path
	/// relative to [`path`](Self::path), so an exclude like `*target*` skips a
	/// `target/` inside the watched dir without silently disabling a watched dir
	/// that merely sits under one.
	pub filter: GlobFilter,
	/// How long a burst of changes collects from its first event before it
	/// is delivered as one [`DirEvent`].
	pub debounce: Duration,
	/// Only send events that mutated paths.
	pub mutated_only: bool,
}
impl Default for FsWatcher {
	fn default() -> Self {
		Self {
			path: AbsPath::default(),
			filter: GlobFilter::default(),
			debounce: Duration::from_millis(50),
			mutated_only: true,
		}
	}
}

impl FsWatcher {
	/// Creates a new [`FsWatcher`] for the given path.
	pub fn new(path: AbsPath) -> Self { Self { path, ..default() } }

	/// Returns a default configuration suitable for watching Cargo projects:
	/// the build, vcs and compiled package dirs are excluded by segment (see
	/// [`GlobFilter::with_exclude_dir`]).
	pub fn default_cargo() -> Self {
		Self {
			filter: GlobFilter::default()
				.with_exclude_dir(".git")
				.with_exclude_dir(".beet")
				.with_exclude("*rustc-ice-*")
				.with_exclude_dir("target"),
			// avoid short burst refreshing
			debounce: Duration::from_millis(100),
			..default()
		}
	}

	/// Sets the path for the watcher.
	pub fn with_path(mut self, path: AbsPath) -> Self {
		self.path = path;
		self
	}

	/// Sets the filter for the watcher.
	pub fn with_filter(mut self, filter: GlobFilter) -> Self {
		self.filter = filter;
		self
	}

	/// Sets the debounce time for the watcher.
	pub fn with_debounce(mut self, debounce: Duration) -> Self {
		self.debounce = debounce;
		self
	}

	/// Whether `ev` is of the watched path itself being made, moved or removed.
	fn is_whole(&self, ev: &PathEvent) -> bool {
		ev.path == self.path
			&& (ev.kind.is_create()
				|| ev.kind.is_remove()
				|| matches!(ev.kind, EventKind::Modify(ModifyKind::Name(_))))
	}

	/// The part of `burst` to tell of, `None` where there is none.
	fn told(&self, burst: DirEvent) -> Result<Option<DirEvent>> {
		burst
			.with_new_folder_files()?
			.apply_filter(|ev| {
				// the path itself made or gone is told of whatever the filter,
				// the files moved with it being named by nobody
				self.is_whole(ev)
					|| ev
						.path
						.strip_prefix(&self.path)
						.map(|rel| self.filter.passes(rel))
						.unwrap_or_else(|| self.filter.passes(&ev.path))
			})
			.filter(|ev| !self.mutated_only || ev.has_mutate())
			.map(|ev| match self.mutated_only {
				true => ev.mutated(),
				false => ev,
			})
			.xok()
	}
}

/// The os's own events of a [`FsWatcher`]'s path, so nothing wakes while
/// nothing changes.
struct OsWatch {
	path: AbsPath,
	watcher: notify::RecommendedWatcher,
	events: Receiver<notify::Result<notify::Event>>,
}

impl OsWatch {
	fn new(path: AbsPath) -> Result<Self> {
		let (tx, events) = async_channel::unbounded();
		let watcher = notify::recommended_watcher(move |ev| {
			tx.try_send(ev).ok(/* ignore dropped rx, thats allowed */);
		})?;
		Self {
			path,
			watcher,
			events,
		}
		.xok()
	}

	/// Watches the path, waiting for it where it is not there, and answers
	/// whether it did.
	async fn attach(&mut self) -> Result<bool> {
		let mut waited = false;
		loop {
			// what was said of the one before, or of what is above
			while self.events.try_recv().is_ok() {}
			if fs_ext::exists(&self.path)? {
				match self
					.watcher
					.watch(self.path.as_ref(), RecursiveMode::Recursive)
				{
					Ok(()) => return waited.xok(),
					// one gone again since it was seen is waited for too
					Err(_) if !fs_ext::exists(&self.path)? => {}
					// the os refuses it, ie past its limit of watches, and
					// would again
					Err(err) => {
						bevybail!("cannot watch `{}`: {err}", self.path)
					}
				}
			}
			waited = true;
			self.wait_beneath_ancestor().await?;
		}
	}

	/// Waits for a change in the nearest directory above the path that is
	/// there, unless what is wanted in it is by now.
	async fn wait_beneath_ancestor(&mut self) -> Result {
		let path: &Path = self.path.as_ref();
		let Some((wanted, above)) = path
			.ancestors()
			.zip(path.ancestors().skip(1))
			.find(|(_, above)| fs_ext::is_dir(above))
		else {
			bevybail!("no directory is above the watched `{}`", self.path);
		};
		let (wanted, above) = (wanted.to_path_buf(), above.to_path_buf());
		if self
			.watcher
			.watch(&above, RecursiveMode::NonRecursive)
			.is_err()
		{
			// gone since, so the one above it is next
			return OK;
		}
		while !fs_ext::exists(&wanted)? && fs_ext::is_dir(&above) {
			AsyncSpawner::idle(self.events.recv()).await??;
		}
		self.watcher.unwatch(&above).ok();
		OK
	}

	/// The next burst, collected for `debounce` from its first event.
	async fn burst(&self, debounce: Duration) -> Result<DirEvent> {
		// parked on the os, idle: only handling an event is work
		let first = AsyncSpawner::idle(self.events.recv()).await?;
		time_ext::sleep(debounce).await;
		core::iter::once(first)
			.chain(core::iter::from_fn(|| self.events.try_recv().ok()))
			.collect::<Result<Vec<_>, _>>()
			.map_err(|err| bevyhow!("Watch event contains errors: {err:?}"))?
			.xmap(DirEvent::new)
	}

	/// Whether `burst` says that the path itself went, whatever is there now
	/// being another.
	fn lost(&self, burst: &DirEvent) -> bool {
		burst.any(|ev| {
			ev.path == self.path
				&& (ev.kind.is_remove()
					|| matches!(
						ev.kind,
						EventKind::Modify(ModifyKind::Name(_))
					))
		})
	}
}

/// Handle to the watcher task, inserted alongside [`FsWatcher`] by its `on_add`
/// hook. Closing the kill channel ([`FsWatcher`] removal) or dropping it
/// (despawn) ends the watcher task, which releases the os watches.
#[derive(Component)]
struct FsWatcherTask {
	kill_tx: Sender<()>,
}

fn start_fs_watcher(mut world: DeferredWorld, cx: HookContext) {
	let entity = cx.entity;
	let watcher = world.entity(entity).get::<FsWatcher>().unwrap().clone();
	if !world.contains_resource::<AsyncSpawner>() {
		world.commands().queue(|_: &mut World| -> Result {
			bevybail!("an FsWatcher needs the AsyncPlugin")
		});
		return;
	}
	let (kill_tx, kill_rx) = async_channel::bounded::<()>(1);
	// try: on a spawn-then-despawn in the same flush the insert is dropped,
	// closing the channel and ending the task before it starts watching.
	world
		.commands()
		.entity(entity)
		.try_insert(FsWatcherTask { kill_tx });
	world.commands().queue_async(async move |world| {
		let mut os = OsWatch::new(watcher.path.clone())?;
		// never sent to: resolves when the `FsWatcherTask` closes or drops the
		// channel, winning the race below and dropping the os watcher.
		let kill = async {
			kill_rx.recv().await.ok();
			Ok(())
		};
		let watch = async {
			let mut made = os.attach().await?;
			loop {
				let burst = match core::mem::take(&mut made) {
					true => DirEvent::made(&watcher.path),
					false => os.burst(watcher.debounce).await?,
				};
				let lost = os.lost(&burst);
				// the watcher entity may be despawned while this task runs (a
				// live-reload teardown drops its `WatchDir`): stop watching
				// cleanly rather than erroring, so the drop is not reported as
				// a fault.
				if let Some(ev) = watcher.told(burst)?
					&& world.entity(entity).trigger_target(ev).await.is_err()
				{
					break;
				}
				if lost {
					os.watcher.unwatch(watcher.path.as_ref()).ok();
					os.attach().await?;
					made = true;
				}
			}
			Ok(())
		};
		futures_lite::future::or(kill, watch).await
	})
}

/// Close the kill channel, ending the watcher task. The dead [`FsWatcherTask`]
/// is left in place: harmless, and replaced if [`FsWatcher`] is re-added.
fn stop_fs_watcher(world: DeferredWorld, cx: HookContext) {
	if let Some(task) = world.entity(cx.entity).get::<FsWatcherTask>() {
		task.kill_tx.close();
	}
}

/// An file system event that occurred for a given file or directory.
#[derive(Debug, Default, Clone, PartialEq, Eq, Hash)]
pub struct PathEvent {
	/// The kind of file system event that occurred.
	pub kind: EventKind,
	/// The path that the event occurred on.
	pub path: AbsPath,
}

impl PathEvent {
	/// Creates a new [`PathEvent`].
	pub fn new(kind: EventKind, path: AbsPath) -> Self { Self { kind, path } }

	/// Returns `true` if this is a mutation event (create, modify, or remove).
	pub fn mutated(&self) -> bool {
		self.kind.is_create() || self.kind.is_modify() || self.kind.is_remove()
	}

	/// Returns a human-readable display string for this event.
	pub fn display(&self) -> String { format!("{}", self) }
}

impl std::fmt::Display for PathEvent {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		write!(f, "{:?}: {}", self.kind, self.path)
	}
}

/// The [`PathEvent`]s of one burst of changes.
#[derive(Debug, Default, Deref, EntityTargetEvent)]
pub struct DirEvent {
	events: Vec<PathEvent>,
}

impl std::fmt::Display for DirEvent {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		for event in &self.events {
			writeln!(f, "{}", event.display())?;
		}
		Ok(())
	}
}

impl DirEvent {
	/// Creates a new [`DirEvent`] from a burst of os events, one
	/// [`PathEvent`] per path each names, a repeat kept once.
	pub fn new(events: Vec<notify::Event>) -> Result<Self> {
		let mut path_events = Vec::<PathEvent>::new();
		for event in events {
			for path in &event.paths {
				let path_event =
					PathEvent::new(event.kind.clone(), AbsPath::new(path)?);
				if !path_events.contains(&path_event) {
					path_events.push(path_event);
				}
			}
		}
		Self {
			events: path_events,
		}
		.xok()
	}

	/// The event of `path` having been made.
	fn made(path: &AbsPath) -> Self {
		Self {
			events: vec![PathEvent::new(
				EventKind::Create(CreateKind::Any),
				path.clone(),
			)],
		}
	}

	/// The event, with each file of a folder created or moved into place that
	/// the os did not name: it watches a folder only once told of it, and says
	/// nothing of what was written there before.
	fn with_new_folder_files(mut self) -> Result<Self> {
		let mut named = self
			.events
			.iter()
			.map(|ev| ev.path.clone())
			.collect::<HashSet<_>>();
		let folders = self
			.events
			.iter()
			.filter(|ev| {
				matches!(
					ev.kind,
					EventKind::Create(_)
						| EventKind::Modify(ModifyKind::Name(_))
				) && fs_ext::is_dir(&ev.path)
			})
			.map(|ev| ev.path.clone())
			.collect::<Vec<_>>();
		for folder in folders {
			// one already gone again holds nothing
			for file in ReadDir::files_recursive(&folder).unwrap_or_default() {
				let file = AbsPath::new(file)?;
				if named.insert(file.clone()) {
					self.events.push(PathEvent::new(
						EventKind::Create(CreateKind::File),
						file,
					));
				}
			}
		}
		self.xok()
	}

	/// Consumes self and returns the inner events.
	pub fn take(self) -> Vec<PathEvent> { self.events }

	/// Returns None if no events match the filter.
	fn apply_filter(
		mut self,
		filter: impl Fn(&PathEvent) -> bool,
	) -> Option<Self> {
		self.events.retain(|e| filter(e));
		if self.events.is_empty() {
			None
		} else {
			Some(self)
		}
	}

	/// Returns `true` if any event matches the predicate.
	pub fn any(&self, func: impl FnMut(&PathEvent) -> bool) -> bool {
		self.events.iter().any(func)
	}

	/// Finds the first event that matches the predicate.
	pub fn find<O>(
		&self,
		func: impl FnMut(&PathEvent) -> Option<O>,
	) -> Option<O> {
		self.events.iter().find_map(func)
	}

	/// Returns `true` if this event contains any mutations.
	///
	/// Equivalent to `is_create() || is_modify() || is_remove()`.
	pub fn has_mutate(&self) -> bool {
		self.has_create() || self.has_modify() || self.has_remove()
	}

	/// Returns a new [`DirEvent`] containing only mutated events.
	pub fn mutated(self) -> Self {
		let events = self
			.events
			.into_iter()
			.filter_map(|e| {
				if e.kind.is_create()
					|| e.kind.is_modify()
					|| e.kind.is_remove()
				{
					Some(e)
				} else {
					None
				}
			})
			.collect();
		Self { events }
	}

	/// Returns a pretty-printed string of mutated events, or `None` if empty.
	pub fn mutated_pretty(self) -> Option<String> {
		let str = self
			.mutated()
			.iter()
			.map(|e| e.display())
			.collect::<Vec<_>>()
			.join("\n");
		if str.is_empty() { None } else { Some(str) }
	}

	/// Returns `true` if any event is an access event.
	pub fn has_access(&self) -> bool {
		self.events.iter().any(|e| e.kind.is_access())
	}

	/// Returns `true` if any event is a create event.
	pub fn has_create(&self) -> bool {
		self.events.iter().any(|e| e.kind.is_create())
	}

	/// Returns `true` if any event is a file creation event.
	pub fn has_create_file(&self) -> bool {
		self.events
			.iter()
			.any(|e| matches!(e.kind, EventKind::Create(CreateKind::File)))
	}

	/// Returns `true` if any event is a directory creation event.
	pub fn has_create_dir(&self) -> bool {
		self.events
			.iter()
			.any(|e| matches!(e.kind, EventKind::Create(CreateKind::Folder)))
	}

	/// Returns `true` if any event is a modify event.
	pub fn has_modify(&self) -> bool {
		self.events.iter().any(|e| e.kind.is_modify())
	}

	/// Returns `true` if any event is a remove event.
	pub fn has_remove(&self) -> bool {
		self.events.iter().any(|e| e.kind.is_remove())
	}

	/// Returns `true` if any event is a file removal event.
	pub fn has_remove_file(&self) -> bool {
		self.events
			.iter()
			.any(|e| matches!(e.kind, EventKind::Remove(RemoveKind::File)))
	}

	/// Returns `true` if any event is a directory removal event.
	pub fn has_remove_dir(&self) -> bool {
		self.events
			.iter()
			.any(|e| matches!(e.kind, EventKind::Remove(RemoveKind::Folder)))
	}

	/// Returns `true` if any event is an "other" event.
	pub fn has_other(&self) -> bool {
		self.events.iter().any(|e| e.kind.is_other())
	}
}

#[cfg(test)]
#[cfg(feature = "rand")]
mod test {
	use crate::prelude::*;
	use std::sync::Arc;
	use std::sync::atomic::AtomicBool;
	use std::sync::atomic::Ordering;

	/// Run `watcher` over `dir` until a write to `dir/foobar.txt` surfaces as a
	/// [`DirEvent`] under `dir`, then exit.
	async fn watch_until_write_lands(watcher: FsWatcher, dir: AbsPath) {
		let mut app = App::new();
		let path = dir.clone();
		app.add_plugins(AsyncPlugin)
			.spawn(watcher.with_path(dir.clone()))
			.add_observer(move |ev: On<DirEvent>, mut commands: Commands| {
				for ev in ev.iter() {
					if ev.path.strip_prefix(&path).is_some() {
						commands.write_message(AppExit::Success);
					}
				}
			});

		// De-flake: the watcher may not be registered yet when the first
		// write lands, and the watcher batches events. Keep writing
		// (distinct content each time) until the observer triggers exit,
		// rather than relying on a single perfectly-timed write.
		let done = Arc::new(AtomicBool::new(false));
		let done2 = done.clone();
		// off-thread required for bevy_multithreaded, not sure why
		std::thread::spawn(move || {
			let mut i = 0u32;
			while !done2.load(Ordering::Relaxed) {
				std::thread::sleep(Duration::from_millis(50));
				let _ = fs_ext::write(
					dir.join("foobar.txt"),
					format!("foobar {i}"),
				);
				i += 1;
			}
		});
		app.run_async().await.xpect_eq(AppExit::Success);
		done.store(true, Ordering::Relaxed);
	}

	#[crate::test]
	async fn works() {
		let tempdir = TempDir::new().unwrap();
		watch_until_write_lands(FsWatcher::default(), tempdir.path().clone())
			.await;
		// tempdir kept alive until here to prevent cleanup race
		drop(tempdir);
	}

	/// The filter matches paths relative to the watched dir: the cargo
	/// excludes skip a `target/` inside it, not a watched dir that happens to
	/// live under one (a site fixture under `target/`, a project named
	/// `distributed`), which used to silence live reload with no error.
	#[crate::test]
	async fn filter_is_relative_to_the_watched_dir() {
		let tempdir = TempDir::new().unwrap();
		let dir = tempdir.path().join("target/site");
		fs_ext::create_dir_all(&dir).unwrap();
		watch_until_write_lands(FsWatcher::default_cargo(), dir).await;
		drop(tempdir);
	}

	/// REGRESSION: a file written as its folder is made, before the os watches
	/// that folder, went unsaid.
	#[crate::test]
	async fn names_the_files_of_a_new_folder() {
		let tempdir = TempDir::new().unwrap();
		let dir = tempdir.path().clone();
		let mut app = App::new();
		let named = Store::<Vec<AbsPath>>::default();
		let captor = named.clone();
		app.add_plugins(AsyncPlugin)
			.spawn(FsWatcher::default().with_path(dir.clone()))
			.add_observer(move |ev: On<DirEvent>| {
				for ev in ev.iter() {
					captor.push(ev.path.clone());
				}
			});
		let until_named = async |app: &mut App, path: AbsPath| {
			let named = named.clone();
			app_ext::update_until_timeout(
				app,
				move |_| named.get().contains(&path),
				Duration::from_secs(4),
			)
			.await
			.xpect_true();
		};
		// the watch is on once it names a file
		app_ext::update_until_timeout(
			&mut app,
			{
				let (dir, named) = (dir.clone(), named.clone());
				move |_| {
					fs_ext::write(dir.join("first.txt"), "first").unwrap();
					!named.get().is_empty()
				}
			},
			Duration::from_secs(4),
		)
		.await
		.xpect_true();
		// written whole, then moved into place
		let nested = dir.join("made/within/second.txt");
		fs_ext::write(&nested, "second").unwrap();
		until_named(&mut app, nested).await;
		let elsewhere = TempDir::new().unwrap();
		fs_ext::write(elsewhere.path().join("held/third.txt"), "third")
			.unwrap();
		std::fs::rename(elsewhere.path().join("held"), dir.join("moved"))
			.unwrap();
		until_named(&mut app, dir.join("moved/third.txt")).await;
	}

	/// Removing [`FsWatcher`] closes the kill channel, ending the watcher task
	/// rather than leaking the os watcher (a despawn drops the handle outright).
	#[crate::test]
	fn removal_stops_watcher() {
		let mut app = App::new();
		let tempdir = TempDir::new().unwrap();
		app.add_plugins(AsyncPlugin);
		let entity = app
			.world_mut()
			.spawn(FsWatcher::default().with_path(tempdir.path().clone()))
			.id();
		app.update();
		let kill_tx = app
			.world()
			.entity(entity)
			.get::<super::FsWatcherTask>()
			.unwrap()
			.kill_tx
			.clone();
		kill_tx.is_closed().xpect_false();
		app.world_mut().entity_mut(entity).remove::<FsWatcher>();
		kill_tx.is_closed().xpect_true();
	}

	/// A directory is waited for from the nearest above it that is there, and
	/// followed as it is removed, made again and replaced by another moved into
	/// its place.
	#[crate::test(timeout_ms = 30_000)]
	async fn follows_a_directory_not_there() {
		let tempdir = TempDir::new().unwrap();
		let above = tempdir.path().join("data");
		let dir = above.join("applications");
		let mut app = App::new();
		let named = Store::<Vec<AbsPath>>::default();
		let captor = named.clone();
		app.add_plugins(AsyncPlugin)
			.spawn(
				FsWatcher::new(dir.clone())
					.with_filter(GlobFilter::default().with_include("*.txt")),
			)
			.add_observer(move |ev: On<DirEvent>| {
				for ev in ev.iter() {
					captor.push(ev.path.clone());
				}
			});
		// parks until the watch waits, which nothing else says
		for _ in 0..5 {
			AsyncRunner::step(&mut app).await;
		}
		let until_named = async |app: &mut App, path: AbsPath| {
			let told = named.clone();
			app_ext::update_until_timeout(
				app,
				move |_| told.get().contains(&path),
				Duration::from_secs(5),
			)
			.await
			.xpect_true();
			named.set(default());
		};
		// 1. made with a file in it, then written to
		fs_ext::write(dir.join("first.txt"), "beets").unwrap();
		until_named(&mut app, dir.join("first.txt")).await;
		fs_ext::write(dir.join("second.txt"), "leeks").unwrap();
		until_named(&mut app, dir.join("second.txt")).await;
		// 2. gone with what was above it, then back
		fs_ext::remove(&above).unwrap();
		until_named(&mut app, dir.clone()).await;
		fs_ext::write(dir.join("third.txt"), "kale").unwrap();
		until_named(&mut app, dir.join("third.txt")).await;
		// 3. another moved into its place at once
		let other = tempdir.path().join("other");
		fs_ext::write(other.join("fourth.txt"), "chard").unwrap();
		std::fs::rename(&dir, tempdir.path().join("old")).unwrap();
		std::fs::rename(&other, &dir).unwrap();
		until_named(&mut app, dir.join("fourth.txt")).await;
		fs_ext::write(dir.join("fifth.txt"), "beans").unwrap();
		until_named(&mut app, dir.join("fifth.txt")).await;
	}
}
