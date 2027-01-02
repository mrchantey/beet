//! A running package following its store: one signal, one recompile, one
//! reload for every instance.
//!
//! The signal is the store changing ([`BlobEvent`]), whoever changed it: a
//! file watcher, an editor in this process, an agent, a sync from upstream,
//! or another process over a channel that turns its message into the same
//! event. Two stages react to it and nothing else:
//!
//! 1. **The compiler watches files.** Where a root's package is compiled here
//!    ([`SourceCompile`]), a change to one of its sources compiles the package
//!    again through the same compiler, which lowers the changed document
//!    alone; a root whose first compile failed links and builds its entry
//!    once one succeeds.
//! 2. **The linker watches the package record.** A change to the record the
//!    package was read from reads it again, relinks it, so every
//!    [`RoutesFolder`](https://docs.rs/beet_router) and lister reads the new
//!    metadata, and reloads every live instance of a document whose scene changed,
//!    or which references a changed plain file (a stylesheet, a seed),
//!    outermost first, so an instance nested in another goes with it
//!    ([`Activation::reload`]), one at work keeping its scene until it is done
//!    ([`HoldReload`]). A document referenced any other way than by an
//!    [`Instance`] (a layout) is read through its prefab by whatever uses it,
//!    each instance binding the scene its package now names.
//!
//! A runtime without the compiler runs the second stage alone, which is how a
//! deployed runtime following a record someone else compiles stays current.
//! Started without `--watch`, a package holds its files ([`HeldFiles`]): what
//! this process saves is compiled as above, while a source changed by anything
//! else waits, said once ([`FilesWaiting`]) and taken up by the next launch. A
//! compile reads every source, so an edit saved here takes up with it whatever
//! else was waiting, and the log names those.
//!
//! A burst of changes folds into one reload, and a change landing mid reload
//! drives exactly one more once it has finished.
//!
//! ```mermaid
//! flowchart TD
//!     change[a BlobEvent] --> source{a source of a package compiled here?}
//!     change --> record{the record a package was read from?}
//!     source -->|yes| compile[compile again, the changed document alone]
//!     compile --> reread
//!     record -->|yes| reread[read the record again]
//!     reread --> moved{moved?}
//!     moved -->|yes| relink[relink, then reload each instance of what changed]
//!     relink --> reloaded[PackageReloaded on the root]
//! ```
use crate::prelude::*;
use alloc::collections::BTreeSet;
use alloc::sync::Arc;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// Follows each linked package's store, see the [module docs](self).
/// Installed by [`SceneStorePlugin`].
#[derive(Default)]
pub struct PackageWatchPlugin;

impl PackageWatchPlugin {
	/// Whether every package in `world` has caught up with its store: no
	/// change latched and no reload running. What a server waits on before
	/// telling a client its store changed, so the client's next request is
	/// answered from what the change made.
	pub fn is_settled(world: &mut World) -> bool {
		world
			.get_resource::<PackageReloading>()
			.is_none_or(|reloading| reloading.running == 0)
			&& world
				.query_filtered::<(), With<PackageChanged>>()
				.iter(world)
				.next()
				.is_none()
	}

	/// Awaits every package in the world having caught up with its store
	/// ([`is_settled`](Self::is_settled)), at once where they have. What work
	/// nobody is waiting for awaits between its steps, ie the dev loop's check
	/// of every page: a compile hands the world's one thread back at each file
	/// it reads, so beside such work it takes a step of it for each file.
	#[cfg(feature = "std")]
	pub async fn settle(world: &AsyncWorld) {
		while !world.with(Self::is_settled).await {
			time_ext::sleep_millis(1).await;
		}
	}
}

impl PackageWatchPlugin {
	/// Latch a change to the sources of every package compiled here, as a
	/// change to one of their files does. One holding its files reads its
	/// record again alone, unless what this process saved is still to compile.
	#[cfg(all(feature = "compile", feature = "std"))]
	pub(super) fn sources_changed(world: &mut World) {
		for (root, compile) in world
			.query_filtered::<(Entity, Has<HeldFiles>, Has<CompileLeft>), With<SourceCompile>>()
			.iter(world)
			.map(|(root, holds, left)| (root, !holds || left))
			.collect::<Vec<_>>()
		{
			PackageChanged::latch(world, root, compile.into());
		}
	}

	/// Latch a change to each package compiled here whose compiled form another
	/// process wrote since it was linked, and to each still being linked, which
	/// may have read it before.
	#[cfg(all(feature = "compile", feature = "std"))]
	pub(super) async fn follow_records(world: &AsyncWorld) {
		let compiles = world
			.with(|world: &mut World| {
				world
					.query::<(Entity, &SourceCompile, Option<&LinkedPackage>)>()
					.iter(world)
					.map(|(root, compile, linked)| {
						(root, compile.clone(), linked.cloned())
					})
					.collect::<Vec<_>>()
			})
			.await;
		for (root, compile, linked) in compiles {
			let change = match &linked {
				Some(linked) => compile.change(linked).await,
				None => PackageChanged::default().xsome().xok(),
			};
			match change {
				Ok(None) => {}
				Ok(Some(change)) => {
					world
						.with(move |world: &mut World| {
							PackageChanged::latch(world, root, change)
						})
						.await
				}
				// read as it was being written, so read again next time
				Err(err) => {
					debug!("`{}` was not followed: {err}", compile.entry)
				}
			}
		}
	}

	/// Latch a change on the root of the package linked above `entity`, as a
	/// change to its store does: how a writer is followed where its store
	/// has no watch of its own (a browser's, a test's), its write relinked
	/// and every instance not already showing it reloaded. A store that does
	/// watch folds the two signals into one reload.
	pub fn changed_above(world: &mut World, entity: Entity) {
		let root = world.with_state::<AncestorQuery<
			Entity,
			(With<LinkedPackage>, With<Activation>),
		>, _>(|roots| roots.get(entity).ok());
		if let Some(root) = root {
			PackageChanged::latch(world, root, default());
		}
	}
}

impl Plugin for PackageWatchPlugin {
	fn build(&self, app: &mut App) {
		app.init_resource::<PackageReloading>()
			.add_observer(latch_package_changes)
			.add_systems(
				Update,
				reload_changed_packages
					.run_if(any_with_component::<PackageChanged>),
			);
		#[cfg(all(feature = "compile", feature = "std"))]
		app.init_resource::<ServedPackages>()
			.add_systems(Update, ServedPackages::follow_servers);
		#[cfg(all(feature = "compile", feature = "json", feature = "std"))]
		app.add_observer(PackageEntries::follow_reload);
	}
}

/// Triggered on an entry's root once its package has been relinked and
/// every instance of what changed reloaded, naming every changed path, a
/// document's or a plain file's: what a surface showing a page activated per
/// request (a terminal, a browser tab's runtime) re-requests on.
///
/// The root is the entry's after the reload, a fresh one when the entry
/// itself reloaded.
#[derive(Debug, Clone, EntityTargetEvent)]
pub struct PackageReloaded {
	/// Every path whose scene or blob changed, added or removed, a direct
	/// dependency's beneath its prefix and its path in the dependency.
	pub changed: Vec<FwdPath>,
}

/// Triggered on the host of a [`SceneDocument`] a reload is about to replace,
/// before anything is: whatever holds an edit back from its record, ie a field
/// until it loses the focus, lands it now. An edit landed so is written first
/// and merged as any other, so a reload never waits for one to be finished.
#[derive(Debug, Clone, EntityTargetEvent)]
pub struct SceneReplacing;

/// On an entry's root while its package loads, from before its store is first
/// read: a change to the store then is latched here, and followed once the
/// load is over and this removed. Without it an edit made mid load would
/// reach a root with nothing linked to follow it, or build the entry a second
/// time beside the load's own build.
#[derive(Debug, Default, Clone, Component)]
pub struct PackageLoading;

/// On an entry's root whose package last failed to reload, so it serves what
/// it last loaded: a page read meanwhile says so and why, as a document that
/// does not compile says in its own page. Gone once a reload succeeds.
#[derive(Debug, Clone, PartialEq, Eq, Component)]
pub struct ReloadFailure {
	/// Why the package did not reload.
	pub reason: SmolStr,
}

impl ReloadFailure {
	/// Land how a reload of `root` ended: the failure on it, or none on the
	/// root it left.
	fn settle(world: &mut World, root: Entity, reloaded: &Result<Entity>) {
		match reloaded {
			Ok(root) => {
				if let Ok(mut root) = world.get_entity_mut(*root) {
					root.remove::<Self>();
				}
			}
			Err(err) => {
				let failure = Self {
					reason: BevyhowError::unlocated(&err.to_string()).into(),
				};
				if let Ok(mut root) = world.get_entity_mut(root)
					&& root.get::<Self>() != Some(&failure)
				{
					root.insert(failure);
				}
			}
		}
	}
}

/// Latched on a root whose package may have changed, a burst of changes
/// folding into one reload.
#[derive(Debug, Default, Clone, Component)]
struct PackageChanged {
	/// Whether a source changed, so the package compiles before it relinks.
	compile: bool,
	/// The sources that did, where a change says which.
	sources: BTreeSet<FwdPath>,
}

impl From<bool> for PackageChanged {
	/// A change to no source in particular, compiling where `compile`.
	fn from(compile: bool) -> Self {
		Self {
			compile,
			..default()
		}
	}
}

/// The package reloads of a world and the editors' writes that overtake them.
#[derive(Debug, Default, Resource)]
pub(crate) struct PackageReloading {
	/// How many are running, none starting while one is.
	running: usize,
	/// How many writes of an editor's have been sent. A reload that finds it
	/// moved read a record some edit has since replaced.
	writes: u64,
}

impl PackageReloading {
	/// An editor's write is on its way, so no reload already reading lands.
	#[cfg(feature = "records")]
	pub(crate) fn overtake(world: &mut World) {
		world.get_resource_or_init::<Self>().writes += 1;
	}

	/// The writes sent so far.
	fn writes(world: &World) -> u64 {
		world
			.get_resource::<Self>()
			.map(|reloading| reloading.writes)
			.unwrap_or_default()
	}
}

/// Observer: latch [`PackageChanged`] on every entry root whose package the
/// change concerns, a source of a package compiled here or the record one
/// was read from, and for one still loading any change to its store but what
/// its own compile writes. A source something else changed waits where the
/// package holds its files ([`HeldFiles`]).
fn latch_package_changes(
	ev: On<BlobEvent>,
	mut roots: Query<(
		Entity,
		Option<&LinkedPackage>,
		Option<&Activation>,
		Option<&mut PackageChanged>,
		Option<&BlobStore>,
		Has<PackageLoading>,
	)>,
	#[cfg(feature = "compile")] compiles: Query<(
		&SourceCompile,
		Has<HeldFiles>,
	)>,
	#[cfg(feature = "compile")] parsers: Option<Res<DocParsers>>,
	mut commands: Commands,
) {
	for (entity, linked, activation, latched, store, loading) in
		roots.iter_mut()
	{
		#[cfg(feature = "compile")]
		let (compile, holds) = compiles.get(entity).ok().unzip();
		#[cfg(feature = "compile")]
		if ev.outside
			&& holds.unwrap_or_default()
			&& let Some(path) =
				compile.and_then(|compile| compile.source_path(ev.event()))
		{
			// a database beside the package is written as it runs, and is
			// none of its files
			let is_file = linked.is_none_or(|linked| {
				linked.package().files().0.contains_key(&path)
			}) || path.media_type().is_some_and(|media| {
				parsers
					.as_ref()
					.is_some_and(|parsers| parsers.reads(&media))
			});
			if is_file {
				commands.queue(move |world: &mut World| {
					FilesWaiting::hear(world, entity, path)
				});
			}
			continue;
		}
		#[cfg(feature = "compile")]
		let compiled_here = compile.is_some();
		#[cfg(not(feature = "compile"))]
		let compiled_here = false;
		// what a load reads is not known until it ends, so any change counts
		let loading = loading
			&& store.is_some_and(|store| {
				store.did_change(ev.event())
					&& (!compiled_here || store.shows_change(ev.event()))
			});
		#[cfg(feature = "compile")]
		let source = compile.and_then(|compile| compile.source_path(ev.event()));
		#[cfg(feature = "compile")]
		let compile = loading || source.is_some();
		#[cfg(not(feature = "compile"))]
		let (compile, source) = (false, None::<FwdPath>);
		// a page's root carries its package too, and never reloads
		let record = activation.is_some()
			&& linked.is_some_and(|linked| {
				linked.loader().pds().did_change(ev.event())
			});
		if !compile && !record && !loading {
			continue;
		}
		match latched {
			Some(mut latched) => {
				latched.compile |= compile;
				latched.sources.extend(source);
			}
			None => {
				commands.entity(entity).insert(PackageChanged {
					compile,
					sources: source.into_iter().collect(),
				});
			}
		}
	}
}

/// System: start the reload of every latched root whose tree has settled,
/// none while it is still loading ([`PackageLoading`]), another reload runs
/// or an editor's write is in flight.
fn reload_changed_packages(world: &mut World) {
	// none while another runs, nor while an editor's write is in flight: the
	// reload reads what the write is writing, and follows it once it lands
	if world.resource::<PackageReloading>().running > 0
		|| !unwritten_documents(world).is_empty()
	{
		return;
	}
	let latched =
		world.with_state::<Query<
			Entity,
			(With<PackageChanged>, Without<PackageLoading>),
		>, _>(|query| query.iter().collect::<Vec<_>>());
	for root in latched {
		if TemplatePending::subtree_pending(world, root) {
			continue;
		}
		let Some(changed) = world.entity_mut(root).take::<PackageChanged>()
		else {
			continue;
		};
		world.resource_mut::<PackageReloading>().running += 1;
		world.run_async_local(async move |world: AsyncWorld| -> Result {
			let reloaded = reload_package(&world, root, &changed).await;
			let retry =
				PackageChanged::moved_mid_compile(&reloaded).then_some(changed);
			let retries = retry.is_some();
			world
				.with(move |world: &mut World| -> Result {
					PackageChanged::reloaded(world, root, retry);
					if retries {
						return Ok(());
					}
					ReloadFailure::settle(world, root, &reloaded);
					reloaded.map(|_| ())
				})
				.await
		});
	}
}

impl PackageChanged {
	/// Latch `change` on `root`, where it still is, compiling before it
	/// relinks where it or one already latched asks.
	fn latch(world: &mut World, root: Entity, change: Self) {
		let Ok(mut root) = world.get_entity_mut(root) else {
			return;
		};
		match root.get_mut::<Self>() {
			Some(mut latched) => {
				latched.compile |= change.compile;
				latched.sources.extend(change.sources);
			}
			None => {
				root.insert(change);
			}
		}
	}

	/// Whether `reloaded` refused because a source was written while it
	/// compiled, logging it: that write is a change like any other, so the
	/// root latches again and compiles once the burst settles, where a
	/// one-shot compile reports the refusal.
	fn moved_mid_compile<T>(reloaded: &Result<T>) -> bool {
		#[cfg(feature = "compile")]
		if let Some(path) = SourceMoved::of(reloaded) {
			debug!(
				"`{path}` was written while its package compiled, compiling again"
			);
			return true;
		}
		#[cfg(not(feature = "compile"))]
		let _ = reloaded;
		false
	}

	/// A reload of `root` ended, latching the change it is to `retry`.
	fn reloaded(world: &mut World, root: Entity, retry: Option<Self>) {
		world.resource_mut::<PackageReloading>().running -= 1;
		if let Some(change) = retry {
			Self::latch(world, root, change);
		}
	}
}

impl LinkedPackage {
	/// What a change to its store does, called directly: compile the package
	/// of `root` again where `compile` asks and it is compiled here
	/// ([`SourceCompile`]), read its record again, and where it moved relink
	/// it and reload every live instance of what changed, triggering
	/// [`PackageReloaded`]. A root whose first compile failed links and builds
	/// its entry instead.
	///
	/// ## Errors
	/// Errors when the package does not compile, its record does not read, or
	/// a reloaded use does not build.
	pub async fn reload(
		world: &AsyncWorld,
		root: Entity,
		compile: bool,
	) -> Result {
		reload_package(world, root, &compile.into())
			.await
			.map(|_| ())
	}
}

#[cfg(feature = "compile")]
impl SourceCompile {
	/// How the compiled form is another than `linked` was read from, `None`
	/// where it is not: its record or patches moved, or its sources name the
	/// package otherwise, whose record a compile of them finds.
	///
	/// ## Errors
	/// Errors where the compiled form does not read.
	#[cfg(feature = "std")]
	async fn change(
		&self,
		linked: &LinkedPackage,
	) -> Result<Option<PackageChanged>> {
		if self.lock.is_none() {
			return Ok(None);
		}
		let (root, entry) =
			PackageCompiler::package_root(&self.source, &self.entry);
		let named = CompiledEntries::read(&root, &entry).await?;
		if named.is_some_and(|name| name != linked.package().package().name) {
			return PackageChanged::from(true).xsome().xok();
		}
		linked
			.reread()
			.await?
			.map(|_| PackageChanged::default())
			.xok()
	}

	/// [`compile`](Self::compile) sources known to have changed, which is
	/// almost always something to write: compiled once, under the hold, rather
	/// than dry first to learn whether to take it. Beside a process serving
	/// the package it is refused where there is something to write, as
	/// [`compile`](Self::compile) is.
	async fn compile_changed(&self) -> Result<CompileReport> {
		let _writer = match &self.lock {
			None => None,
			Some(lock) => match lock.write().await {
				Err(err) if PdsHeld::of(&err).is_some() => {
					return self.compile().await;
				}
				writer => Some(writer?),
			},
		};
		self.compiler
			.compile_current(&self.source, &self.entry)
			.await
	}
}

/// On an entry's root whose changed sources were left to the process serving
/// the package, until the compiled form is what they compile to. That process
/// may write another record than the one linked here, ie of a package named
/// otherwise, so each change to the store meanwhile looks at the sources too.
#[cfg(feature = "compile")]
#[derive(Component)]
struct CompileLeft;

#[cfg(feature = "compile")]
impl CompileLeft {
	/// Whether the sources of `root` were left to another process.
	async fn is_marked(world: &AsyncWorld, root: Entity) -> bool {
		world
			.with(move |world: &mut World| world.get::<Self>(root).is_some())
			.await
	}

	/// Note whether the sources of `root` are left to another process.
	async fn mark(world: &AsyncWorld, root: Entity, left: bool) {
		world
			.with(move |world: &mut World| {
				let Ok(mut root) = world.get_entity_mut(root) else {
					return;
				};
				match left {
					true => root.insert(Self),
					false => root.remove::<Self>(),
				};
			})
			.await
	}
}

/// On the root of a package holding its files ([`HeldFiles`]) as something
/// else changes its sources: says so once they are left alone, and no more
/// until they change again.
#[cfg(feature = "compile")]
#[derive(Debug, Default, Component)]
struct FilesWaiting {
	/// The sources heard to have changed.
	heard: BTreeSet<FwdPath>,
	/// How many changes were heard.
	changes: usize,
	/// Whether what changed is being looked at.
	looking: bool,
	/// What was last said, `None` where nothing waits.
	said: Option<FilesSaid>,
}

/// What was said of files that wait.
#[cfg(feature = "compile")]
#[derive(Debug, Clone, PartialEq, Eq)]
struct FilesSaid {
	/// How many wait.
	count: usize,
	/// The package record they compile to, `None` where they do not.
	compiled: Option<Cid>,
}

#[cfg(feature = "compile")]
impl FilesWaiting {
	/// How long the files are left alone before they are spoken of, so a
	/// `git pull` or a round of saves is one line.
	const QUIET: Duration =
		Duration::from_millis(if cfg!(test) { 100 } else { 1000 });

	/// Something else changed the source at `path` of the package at `root`.
	fn hear(world: &mut World, root: Entity, path: FwdPath) {
		let Ok(mut entity) = world.get_entity_mut(root) else {
			return;
		};
		if !entity.contains::<Self>() {
			entity.insert(Self::default());
		}
		let mut waiting = entity.get_mut::<Self>().unwrap();
		waiting.heard.insert(path);
		waiting.changes += 1;
		if !core::mem::replace(&mut waiting.looking, true) {
			world.run_async_local(async move |world: AsyncWorld| {
				Self::look(&world, root).await;
			});
		}
	}

	/// Say what of the package at `root` waits, once it is left alone.
	async fn look(world: &AsyncWorld, root: Entity) {
		let changes = async || {
			world
				.with(move |world: &mut World| {
					let changes = world.get::<Self>(root)?.changes;
					// what is being read may be what waits
					let is_read = PackageWatchPlugin::is_settled(world)
						&& world.get::<PackageLoading>(root).is_none();
					Some((changes, is_read))
				})
				.await
		};
		loop {
			let Some((before, _)) = changes().await else {
				return;
			};
			AsyncSpawner::idle(time_ext::sleep(Self::QUIET)).await;
			if changes().await != Some((before, true)) {
				continue;
			}
			let Some(source) = world
				.with(move |world: &mut World| {
					world.get::<SourceCompile>(root).cloned()
				})
				.await
			else {
				return;
			};
			let waiting = source
				.compiler
				.dry()
				.compile_current(&source.source, &source.entry)
				.await;
			// one saved here meanwhile may have taken them up
			if changes().await == Some((before, true)) {
				world
					.with(move |world: &mut World| {
						if let Some(mut entity) = world.get_mut::<Self>(root) {
							entity.say(waiting);
						}
					})
					.await;
				return;
			}
		}
	}

	/// Say how many files wait and what takes them up, as `waiting`, a dry
	/// compile, finds them, or as they were heard of where they do not compile.
	fn say(&mut self, waiting: Result<CompileReport>) {
		self.looking = false;
		let heard = core::mem::take(&mut self.heard);
		let (count, compiled, problem) = match waiting {
			Ok(report) => (
				report.changes(),
				Some(report.package_record.cid.clone()),
				String::new(),
			),
			Err(err) => (
				heard.len(),
				None,
				format!(
					" They do not compile as they stand: {}",
					BevyhowError::unlocated(&err.to_string())
				),
			),
		};
		let said = (count > 0).then_some(FilesSaid { count, compiled });
		if said.is_none() || (problem.is_empty() && said == self.said) {
			self.said = said;
			return;
		}
		self.said = said;
		let files = match count {
			1 => "1 file of this package has".to_string(),
			count => format!("{count} files of this package have"),
		};
		warn!(
			"{files} changed since it was started, which goes on as it was. \
			 Start it again to take them up, or with `--watch` to take up each \
			 change as it is saved.{problem}"
		);
	}
}

/// See [`LinkedPackage::reload`], answering the entry's root after it.
async fn reload_package(
	world: &AsyncWorld,
	root: Entity,
	changed: &PackageChanged,
) -> Result<Entity> {
	// the package as compiled under another name than it is linked by
	#[cfg_attr(not(feature = "compile"), allow(unused_mut))]
	let mut renamed = None;
	#[cfg(feature = "compile")]
	if changed.compile || CompileLeft::is_marked(world, root).await {
		let source = world
			.with(move |world: &mut World| {
				world.get::<SourceCompile>(root).cloned()
			})
			.await;
		if let Some(source) = source {
			let linked = world
				.with(move |world: &mut World| {
					world.get::<LinkedPackage>(root).cloned()
				})
				.await;
			match linked {
				Some(linked) => match source.compile_changed().await {
					// the process serving the package compiles it, and the
					// record it writes is followed as it moves
					Err(err) if PdsHeld::of(&err).is_some() => {
						if !CompileLeft::is_marked(world, root).await {
							warn!(
								"a source of `{}` changed, which this process \
								 shows once the one serving the package \
								 compiles it, or ends: {err}",
								source.entry
							);
						}
						CompileLeft::mark(world, root, true).await;
					}
					compiled => {
						let report = compiled?;
						CompileLeft::mark(world, root, false).await;
						name_taken_up(world, root, changed, &report).await;
						if report.package.name
							!= linked.package().package().name
						{
							renamed = Some(source.open(report).await?);
						}
					}
				},
				// the first compile failed: this one links and builds
				None => {
					source.link().await?.build_entry(world, root).await?;
					return Ok(root);
				}
			}
		}
	}
	#[cfg(not(feature = "compile"))]
	let _ = changed;
	match PackageReload::read(world, root, renamed).await? {
		Some(reload) => {
			world
				.with(move |world: &mut World| reload.land(world))
				.await
		}
		None => Ok(root),
	}
}

/// Name each file the compile of `report` took up beside what `changed` saved,
/// where the package at `root` holds its files: one that was waiting, and now
/// shows with no launch.
#[cfg(feature = "compile")]
async fn name_taken_up(
	world: &AsyncWorld,
	root: Entity,
	changed: &PackageChanged,
	report: &CompileReport,
) {
	let holds = world
		.with(move |world: &mut World| {
			let holds = world.get::<HeldFiles>(root).is_some();
			if let Some(mut waiting) = world.get_mut::<FilesWaiting>(root)
				&& holds
			{
				waiting.heard.clear();
				waiting.said = None;
			}
			holds
		})
		.await;
	let others = report
		.changed
		.iter()
		.filter(|path| !changed.sources.contains(*path))
		.map(|path| format!("`{path}`"))
		.collect::<Vec<_>>();
	if holds && !others.is_empty() {
		warn!(
			"an edit saved here took up what else had changed in this package: {}",
			others.join(", ")
		);
	}
}

/// What a package's store holds now its record moved, read off the world and
/// landed on it in one go.
struct PackageReload {
	/// The entry's root.
	root: Entity,
	/// The editors' writes sent as this began to read
	/// ([`PackageReloading::overtake`]).
	writes: u64,
	/// The package as read.
	relinked: LinkedPackage,
	/// The key of the package linked as this began to read, another than
	/// [`relinked`](Self::relinked)'s where the sources renamed it.
	former: PackageKey,
	/// Every live instance to reload, with the document it shows.
	targets: Vec<(Entity, (PackageKey, FwdPath))>,
	/// The scene each of those documents now compiles to.
	prefabs: HashMap<(PackageKey, FwdPath), Arc<InstancePrefab>>,
	/// Every path that changed, a dependency's beneath its prefix.
	changed: Vec<FwdPath>,
	/// Every path that changed, by the package holding it.
	replaced: HashSet<(PackageKey, FwdPath)>,
}

impl PackageReload {
	/// Read the package of `root` again and every scene it changed, `None`
	/// where it holds none or nothing moved. A package its sources now name
	/// otherwise is another record, so it is given as `renamed`, and every live
	/// use of the one linked is built from it.
	async fn read(
		world: &AsyncWorld,
		root: Entity,
		renamed: Option<LinkedPackage>,
	) -> Result<Option<Self>> {
		let (linked, writes) = world
			.with(move |world: &mut World| {
				(
					world.get::<LinkedPackage>(root).cloned(),
					PackageReloading::writes(world),
				)
			})
			.await;
		let Some(linked) = linked else {
			return Ok(None);
		};
		let is_renamed = renamed.is_some();
		let relinked = match renamed {
			Some(renamed) => renamed,
			None => match linked.reread().await? {
				Some(relinked) => relinked,
				None => return Ok(None),
			},
		};
		let (former, own) = (linked.key(), relinked.key());
		// each package of the graph by its key, what changed in it
		let graph = relinked.graph();
		let changed = graph
			.iter()
			.map(|new| {
				let paths = match linked
					.graph()
					.into_iter()
					.find(|old| old.key() == new.key())
				{
					Some(old) => changed_paths(old.package(), new.package()),
					None => new.package().files().paths().cloned().collect(),
				};
				(new.key(), paths)
			})
			.collect::<HashMap<_, _>>();
		let member =
			|key: &PackageKey| graph.iter().find(|linked| &linked.key() == key);

		// every live use of a changed document, or of one referencing a changed
		// plain file, but one whose document an editor is still writing: that
		// editor's next write brings the record to what the instance shows, so a
		// record read between two of its writes is already behind it
		let (live, editing) = world
			.with(move |world: &mut World| {
				(live_activations(world, root), unwritten_documents(world))
			})
			.await;
		let mut imports = HashMap::<(PackageKey, FwdPath), bool>::default();
		let mut targets = Vec::new();
		for (site, package, path, cid) in live {
			let mut key = (package, path);
			if editing.contains(&key) {
				continue;
			}
			let of_renamed = is_renamed && key.0 == former;
			if of_renamed {
				key.0 = own.clone();
			}
			let Some(owner) = member(&key.0) else {
				continue;
			};
			let Ok((_, new_cid)) =
				owner.package().scene(&DocPath::from(key.1.clone()))
			else {
				continue;
			};
			let reload = match of_renamed || new_cid != cid {
				true => true,
				false => match imports.get(&key) {
					Some(references) => *references,
					None => {
						let references = owner
							.loader()
							.imports(owner.package(), &key.1)
							.await?
							.0
							.iter()
							.any(|(import, _)| {
								changed[&key.0].contains(import)
									&& !owner.package().is_document(import)
							});
						imports.insert(key.clone(), references);
						references
					}
				},
			};
			if reload {
				targets.push((site, key));
			}
		}
		let mut prefabs =
			HashMap::<(PackageKey, FwdPath), Arc<InstancePrefab>>::default();
		for (_, key) in &targets {
			if !prefabs.contains_key(key) {
				let prefab = member(&key.0)
					.expect("a target's package is in the graph")
					.prefab(world, &DocPath::from(key.1.clone()))
					.await?;
				prefabs.insert(key.clone(), prefab);
			}
		}
		// a changed document the located index holds loads again, a schema-only
		// one nothing instantiates among them, so a seed validating
		// against it follows the change
		let located = {
			let (changed, editing, own) =
				(changed[&own].clone(), editing.clone(), own.clone());
			world
				.with(move |world: &mut World| {
					let registry =
						world.get_resource_or_init::<SchemaRegistry>();
					changed
						.into_iter()
						.filter(|path| {
							registry.is_located(path)
								&& !editing
									.contains(&(own.clone(), path.clone()))
						})
						.collect::<Vec<_>>()
				})
				.await
		};
		for path in located
			.into_iter()
			.filter(|path| relinked.package().is_document(path))
		{
			relinked.prefab(world, &DocPath::from(path)).await?;
		}
		// what changed, a dependency's paths beneath its prefix
		let named = relinked
			.dependency_keys()
			.into_iter()
			.flat_map(|(prefix, key)| {
				changed
					.get(&key)
					.into_iter()
					.flatten()
					.filter_map(move |path| {
						FwdPath::new(prefix.as_str())
							.ok()
							.map(|folder| folder.join(path))
					})
					.collect::<Vec<_>>()
			})
			.chain(changed[&own].iter().cloned())
			.collect::<Vec<_>>();
		let replaced = changed
			.into_iter()
			.flat_map(|(key, paths)| {
				paths.into_iter().map(move |path| (key.clone(), path))
			})
			.chain(
				linked
					.package()
					.files()
					.paths()
					.filter(|_| is_renamed)
					.map(|path| (former.clone(), path.clone())),
			)
			.collect();
		Self {
			root,
			writes,
			relinked,
			former,
			targets,
			prefabs,
			changed: named,
			replaced,
		}
		.xsome()
		.xok()
	}

	/// Relink the package and reload every instance of what changed, unless
	/// an editor's write overtook the read, answering the entry's root after
	/// it.
	fn land(self, world: &mut World) -> Result<Entity> {
		let Self {
			root,
			writes,
			relinked,
			former,
			targets,
			prefabs,
			changed,
			replaced,
		} = self;
		// an editor wrote since the record was read, which may be behind
		// what its scene shows: read again once the write has landed
		if PackageReloading::writes(world) != writes {
			// a rename is known only to the compile that made it
			let compile = former != relinked.key();
			PackageChanged::latch(world, root, compile.into());
			return Ok(root);
		}
		let sites = targets.iter().map(|(site, _)| *site).collect();
		if Self::land_edits(world, &relinked, &former, &sites) {
			let compile = former != relinked.key();
			PackageChanged::latch(world, root, compile.into());
			return Ok(root);
		}
		// one batch, so what the relinked package and the reloaded
		// activations wake, ie every page declaring its params again,
		// settles once as it ends rather than once a page
		let root = WorldBatch::scoped(world, |world| -> Result<Entity> {
			relinked.land_version(world, root);
			if let Some(held) = world.get::<HeldFiles>(root) {
				relinked.hold_files(held);
			}
			world.entity_mut(root).insert(relinked);
			let mut root = root;
			for (site, key) in targets {
				if !outermost(world, site, &sites)
					|| HoldReload::defer(world, site, &prefabs[&key])
				{
					continue;
				}
				let reloaded =
					Activation::reload(world, site, prefabs[&key].clone())?;
				if site == root {
					root = reloaded;
				}
			}
			world.flush();
			Ok(root)
		})?;
		PrefabCache::drop_replaced(world, &replaced);
		world
			.entity_mut(root)
			.trigger_target(PackageReloaded { changed });
		// what observes it has begun before the package reads as settled
		world.flush();
		Ok(root)
	}

	/// Land every edit still held back from a scene this is about to replace
	/// ([`SceneReplacing`]), a document `relinked` shows otherwise or one open
	/// beneath a reloading site, answering whether there was one to write.
	fn land_edits(
		world: &mut World,
		relinked: &LinkedPackage,
		former: &PackageKey,
		sites: &HashSet<Entity>,
	) -> bool {
		let graph = relinked.graph();
		let is_moved = |scene: &SceneDocument| {
			let key = match scene.package() == former {
				true => relinked.key(),
				false => scene.package().clone(),
			};
			graph
				.iter()
				.find(|linked| linked.key() == key)
				.and_then(|linked| {
					let document = DocPath::from(scene.path().clone());
					linked.package().scene(&document).ok()
				})
				.is_some_and(|(_, cid)| &cid != scene.cid())
		};
		// one already being written sits the reload out
		let hosts = world
			.query::<(Entity, &SceneDocument)>()
			.iter(world)
			.filter(|(host, scene)| {
				scene.is_written()
					&& (is_moved(scene) || !outermost(world, *host, sites))
			})
			.map(|(host, _)| host)
			.collect::<Vec<_>>();
		if hosts.is_empty() {
			return false;
		}
		for host in &hosts {
			world.entity_mut(*host).trigger_target(SceneReplacing);
		}
		world.flush();
		RecordSync::settle(world);
		hosts.into_iter().any(|host| {
			world
				.get::<SceneDocument>(host)
				.is_some_and(|scene| !scene.is_written())
		})
	}
}

/// Every path whose scene, what it shows or blob differs between `old` and
/// `new`, added and removed ones among them.
fn changed_paths(
	old: &LoadedPackage,
	new: &LoadedPackage,
) -> BTreeSet<FwdPath> {
	let content = |package: &LoadedPackage, path: &FwdPath| {
		package.files().get(path).map(|file| {
			let shown = file.scene.as_ref().map(|scene| {
				(
					scene.record.cid.clone(),
					package.patches().shown(path, &scene.record.body),
				)
			});
			(file.blob.cid.clone(), shown)
		})
	};
	old.files()
		.paths()
		.chain(new.files().paths())
		.filter(|path| content(old, path) != content(new, path))
		.cloned()
		.collect()
}

/// Every activation at or below `root`: its instance, its document's package
/// and path, and the scene it shows.
fn live_activations(
	world: &mut World,
	root: Entity,
) -> Vec<(Entity, PackageKey, FwdPath, Cid)> {
	let Ok(mut entity) = world.get_entity_mut(root) else {
		return default();
	};
	let entities = entity.iter_descendants_inclusive();
	entities
		.into_iter()
		.filter_map(|entity| {
			let activation = world.get::<Activation>(entity)?;
			(
				entity,
				activation.package.clone(),
				activation.path.clone(),
				activation.cid.clone(),
			)
				.xsome()
		})
		.collect()
}

/// The documents a [`SceneDocument`] holds an edit of yet to be written, by
/// package and path.
fn unwritten_documents(world: &mut World) -> HashSet<(PackageKey, FwdPath)> {
	world
		.query::<&SceneDocument>()
		.iter(world)
		.filter(|scene| !scene.is_written())
		.map(|scene| (scene.package().clone(), scene.path().clone()))
		.collect()
}

/// Whether no proper ancestor of `site` is among `sites`, so its reload is
/// not already part of another's.
fn outermost(world: &World, site: Entity, sites: &HashSet<Entity>) -> bool {
	let mut next = world.get::<ChildOf>(site).map(ChildOf::parent);
	while let Some(entity) = next {
		if sites.contains(&entity) {
			return false;
		}
		next = world.get::<ChildOf>(entity).map(ChildOf::parent);
	}
	world.get_entity(site).is_ok()
}

#[cfg(all(test, feature = "records", feature = "compile", feature = "bsx"))]
mod test {
	use super::FilesWaiting;
	use super::PackageChanged;
	use super::PackageReload;
	use super::PackageReloading;
	use crate::instance::instance::test::outline;
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	/// Marks a launch's root, as a launch's own components do.
	#[derive(Debug, Default, Clone, Component)]
	struct Launched;

	/// References a file by anything but an instance, as a stylesheet does.
	#[derive(Debug, Clone, Component, Reflect)]
	#[reflect(Component)]
	struct Uses {
		document: DocPath,
	}

	/// `documents` compiled and their entry, `main.bsx`, built onto a root
	/// carrying `launch`, in a world whose source store emits each write as
	/// a [`BlobEvent`] from then on.
	async fn load(
		documents: &[(&str, &str)],
		launch: impl Bundle,
	) -> (World, BlobStore, Entity) {
		let memory = InMemoryBlobStore::new();
		let source = BlobStore::new(memory.clone());
		for (path, text) in documents {
			source
				.insert(&FwdPath::new(*path).unwrap(), text.to_string())
				.await
				.unwrap();
		}
		let (world, root) = launch_over(memory, launch).await;
		(world, source, root)
	}

	/// The entry `main.bsx` of the source store `memory` compiled and built
	/// onto a root carrying `launch` in a fresh world, as a process launches
	/// over a source directory, the store emitting each write from then on.
	async fn launch_over(
		memory: InMemoryBlobStore,
		launch: impl Bundle,
	) -> (World, Entity) {
		let (mut world, root) =
			launch_from(BlobStore::new(memory.clone()), launch).await;
		world.spawn(memory);
		settle(&mut world).await;
		(world, root)
	}

	/// The entry `main.bsx` of `source` compiled and built onto a root
	/// carrying `launch` in a fresh world, which hears of no write to it.
	async fn launch_from(
		source: BlobStore,
		launch: impl Bundle,
	) -> (World, Entity) {
		let mut world =
			(AsyncPlugin, RecordPlugin, StorePlugin, SceneStorePlugin)
				.into_world();
		world
			.resource::<AppTypeRegistry>()
			.write()
			.register::<Uses>();
		let compile = SourceCompile::new(
			PackageCompiler::new(
				DocParsers::of(&world).clone(),
				PackageLoader::local_pds(&source),
			),
			source,
			fwd_path!("main.bsx"),
			BlobCache::new(BlobStore::temp()),
		);
		let root = world.spawn((launch, compile.clone())).id();
		world
			.run_async_local_then(async move |world| {
				compile.link().await?.build_entry(&world, root).await
			})
			.await
			.unwrap();
		settle(&mut world).await;
		(world, root)
	}

	/// A package holding its files goes on as it was while something else
	/// changes them, says so once until they change again, and an edit this
	/// process saves takes them all up.
	#[beet_core::test]
	async fn held_files_wait() {
		let dir = TempDir::new().unwrap();
		let source = BlobStore::new(FsStore::new(dir.path().clone()));
		let write = |path: &str, text: &str| {
			fs_ext::write(dir.join(path), text).unwrap()
		};
		write(
			"main.bsx",
			r#"<main><Instance document="Card.bsx"/></main>"#,
		);
		write("Card.bsx", "<i>one</i>");
		let (mut world, root) =
			launch_from(source.clone(), (Launched, HeldFiles::default())).await;
		let changed = |world: &mut World, path: &str, outside: bool| {
			world.trigger(
				BlobEvent::new(
					source.clone(),
					FwdPath::new(path).unwrap(),
					BlobEventKind::Changed,
				)
				.with_outside(outside),
			);
			world.flush();
		};
		// what was last said, once the files are left alone
		let said = async |world: &mut World| {
			world
				.run_async_local_then(async move |world| {
					poll_ext::poll_async(async || {
						let said = world
							.with(move |world: &mut World| {
								world
									.get::<FilesWaiting>(root)
									.filter(|waiting| !waiting.looking)
									.map(|waiting| waiting.said.clone())
							})
							.await;
						Ok(match said {
							Some(said) => ControlFlow::Break(said),
							None => ControlFlow::Continue(()),
						})
					})
					.await
				})
				.await
				.unwrap()
				.map(|said| said.count)
		};

		// one change by hand, then the same bytes again, then another
		write("Card.bsx", "<i>two</i>");
		changed(&mut world, "Card.bsx", true);
		said(&mut world).await.xpect_eq(Some(1));
		write(
			"main.bsx",
			r#"<main><b>new</b><Instance document="Card.bsx"/></main>"#,
		);
		changed(&mut world, "Card.bsx", true);
		said(&mut world).await.xpect_eq(Some(2));
		PackageWatchPlugin::is_settled(&mut world).xpect_true();
		outline(&world, root).xpect_eq("<main><i>one</i></main>");

		// rows written beside the package are none of its files
		changed(&mut world, "data/rows.db", true);
		world
			.get::<FilesWaiting>(root)
			.unwrap()
			.looking
			.xpect_false();

		// put back, nothing waits
		write("Card.bsx", "<i>one</i>");
		write(
			"main.bsx",
			r#"<main><Instance document="Card.bsx"/></main>"#,
		);
		changed(&mut world, "Card.bsx", true);
		said(&mut world).await.xpect_none();

		// one saved here brings what waits with it
		write("Card.bsx", "<i>three</i>");
		changed(&mut world, "Card.bsx", true);
		said(&mut world).await.xpect_eq(Some(1));
		write("Other.bsx", "<p>saved</p>");
		changed(&mut world, "Other.bsx", false);
		settle(&mut world).await;
		outline(&world, root).xpect_eq("<main><i>three</i></main>");
		world
			.get::<FilesWaiting>(root)
			.unwrap()
			.said
			.is_none()
			.xpect_true();
	}

	/// A reload refused because a source was written mid-compile latches its
	/// root to compile again rather than raising, and any other refusal is
	/// still raised.
	#[cfg(feature = "compile")]
	#[beet_core::test]
	async fn a_source_written_mid_compile_compiles_again() {
		let (mut world, _source, root) =
			load(&[("main.bsx", "<p>one</p>")], Launched).await;
		let moved: Result = Err(SourceMoved {
			path: fwd_path!("main.bsx"),
		}
		.into());
		PackageChanged::moved_mid_compile(&moved).xpect_true();
		PackageChanged::moved_mid_compile::<()>(&Err(bevyhow!("no such file")))
			.xpect_false();
		world.resource_mut::<PackageReloading>().running += 1;
		PackageChanged::reloaded(&mut world, root, Some(true.into()));
		world
			.get::<PackageChanged>(root)
			.unwrap()
			.compile
			.xpect_true();
		settle(&mut world).await;
		world.resource::<PackageReloading>().running.xpect_eq(0);
	}

	/// How many of `cids` are held as the scene of `Card.bsx`.
	fn versions(world: &World, linked: &LinkedPackage, cids: &[Cid]) -> usize {
		let cache = world.resource::<PrefabCache>();
		cids.iter()
			.filter(|cid| {
				cache
					.get(&linked.key(), &fwd_path!("Card.bsx"), cid)
					.is_some()
			})
			.count()
	}

	/// The scene the package on `root` shows for `Card.bsx`.
	fn card(world: &World, root: Entity) -> Cid {
		let linked = world.get::<LinkedPackage>(root).unwrap();
		let document = DocPath::from(fwd_path!("Card.bsx"));
		linked.package().scene(&document).unwrap().1
	}

	/// A document changed all day leaves the world as it was after its first
	/// change: no entity and no scene more.
	#[beet_core::test]
	async fn forty_edits_keep_nothing() {
		let (mut world, source, root) = load(
			&[
				("Card.bsx", "<i>0</i>"),
				("main.bsx", r#"<main><Instance document="./Card"/></main>"#),
			],
			Launched,
		)
		.await;
		// the first few settle what an edit makes once
		let mut kept = None;
		for edit_index in 1..=40 {
			let text = format!("<i>{edit_index}</i>");
			edit(&mut world, &source, "Card.bsx", &text).await;
			if edit_index == 10 {
				kept = Some(holds(&mut world));
			}
		}
		outline(&world, root).xpect_eq("<main><i>40</i></main>");
		holds(&mut world).xpect_eq(kept.unwrap());
	}

	/// How many entities and scenes `world` holds.
	fn holds(world: &mut World) -> (usize, usize) {
		(
			world.iter_entities().count(),
			world.resource::<PrefabCache>().len(),
		)
	}

	/// A document changed over and over is held as it is now, never once a
	/// change, and an unchanged one stays.
	#[beet_core::test]
	async fn a_replaced_scene_is_dropped() {
		let (mut world, source, root) = load(
			&[
				("Card.bsx", "<i>0</i>"),
				("main.bsx", r#"<main><Instance document="./Card"/></main>"#),
			],
			Launched,
		)
		.await;
		let held = world.resource::<PrefabCache>().len();
		for edit_index in 1..=5 {
			let text = format!("<i>{edit_index}</i>");
			edit(&mut world, &source, "Card.bsx", &text).await;
			outline(&world, root)
				.xpect_eq(format!("<main><i>{edit_index}</i></main>"));
			world.resource::<PrefabCache>().len().xpect_eq(held);
		}
	}

	/// What still stands on a replaced scene keeps it: a page showing it,
	/// though hidden, and a load holding it. It goes with the first change
	/// after the last of them.
	#[beet_core::test]
	async fn a_replaced_scene_still_shown_is_kept() {
		let (mut world, source, root) = load(
			&[
				("Card.bsx", "<i>one</i>"),
				("main.bsx", r#"<main><Instance document="./Card"/></main>"#),
			],
			Launched,
		)
		.await;
		let linked = world.get::<LinkedPackage>(root).unwrap().clone();
		let one = card(&world, root);
		let page = world
			.spawn((Held, TransientScene {
				package: linked.key(),
				path: fwd_path!("Card.bsx"),
				cid: one.clone(),
				keys: default(),
			}))
			.id();
		edit(&mut world, &source, "Card.bsx", "<i>two</i>").await;
		let two = card(&world, root);
		let loading = world
			.resource::<PrefabCache>()
			.get(&linked.key(), &fwd_path!("Card.bsx"), &two)
			.unwrap();
		edit(&mut world, &source, "Card.bsx", "<i>three</i>").await;
		let three = card(&world, root);
		let cids = [one, two, three];
		versions(&world, &linked, &cids).xpect_eq(3);

		world.entity_mut(page).despawn();
		drop(loading);
		edit(&mut world, &source, "Card.bsx", "<i>four</i>").await;
		versions(&world, &linked, &cids).xpect_eq(0);
		outline(&world, root).xpect_eq("<main><i>four</i></main>");
	}

	/// A page linked before a change is answered from the package it was
	/// linked to, its scene loaded again where it was dropped.
	#[beet_core::test]
	async fn a_dropped_scene_loads_again() {
		let (mut world, source, root) = load(
			&[
				("Card.bsx", "<i>one</i>"),
				("main.bsx", r#"<main><Instance document="./Card"/></main>"#),
			],
			Launched,
		)
		.await;
		let before = world.get::<LinkedPackage>(root).unwrap().clone();
		let one = card(&world, root);
		edit(&mut world, &source, "Card.bsx", "<i>two</i>").await;
		versions(&world, &before, &[one.clone()]).xpect_eq(0);
		world
			.run_async_local_then(async move |world| {
				let document = DocPath::from(fwd_path!("Card.bsx"));
				before.prefab(&world, &document).await
			})
			.await
			.unwrap()
			.cid()
			.clone()
			.xpect_eq(one);
	}

	/// A package that fails to reload keeps serving what it last loaded, its
	/// root saying why, until one succeeds, a change taken back included.
	#[cfg(feature = "compile")]
	#[beet_core::test]
	async fn a_failed_reload_says_why() {
		let (mut world, source, root) =
			load(&[("main.bsx", "<p>one</p>")], Launched).await;
		RaisedErrors::record(&mut world);
		edit(&mut world, &source, "main.bsx", "<p").await;
		RaisedErrors::take().len().xpect_eq(1);
		let failure = world.get::<ReloadFailure>(root).unwrap().clone();
		failure.reason.as_str().xpect_contains("main.bsx");
		outline(&world, root).xpect_eq("<p>one</p>");
		edit(&mut world, &source, "main.bsx", "<p>one</p>").await;
		world.query_once::<&ReloadFailure>().xpect_empty();
		edit(&mut world, &source, "main.bsx", "<p").await;
		RaisedErrors::take().len().xpect_eq(1);
		edit(&mut world, &source, "main.bsx", "<b>two</b>").await;
		world.query_once::<&ReloadFailure>().xpect_empty();
		RaisedErrors::take().xpect_empty();
	}

	/// A package named otherwise, or for the first time, is reloaded as the
	/// one its sources now make, and each edit after it is followed.
	#[beet_core::test]
	async fn a_renamed_package_is_followed() {
		let main =
			|name: &str| format!(r#"{name}<Instance document="Card.bsx"/>"#);
		let (mut world, source, _root) = load(
			&[("main.bsx", &main("")), ("Card.bsx", "<i>one</i>")],
			Launched,
		)
		.await;
		edit(
			&mut world,
			&source,
			"main.bsx",
			&main(r#"<Package name="todos"/>"#),
		)
		.await;
		let card = |world: &mut World| {
			let root = root(world);
			world
				.get::<LinkedPackage>(root)
				.unwrap()
				.package()
				.package()
				.name
				.as_str()
				.xpect_eq("todos");
			let built = built(world, "Card.bsx");
			built.len().xpect_eq(1);
			outline(world, built[0])
		};
		card(&mut world).xpect_contains("one");
		edit(&mut world, &source, "Card.bsx", "<i>two</i>").await;
		card(&mut world).xpect_contains("two");
	}

	/// A source changed beside another change to the package, ie an edit
	/// landing, is compiled by the one reload of both.
	#[beet_core::test]
	async fn a_source_changed_beside_an_edit_is_compiled() {
		let (mut world, source, root) =
			load(&[("main.bsx", "<i>one</i>")], Launched).await;
		world.entity_mut(root).insert(PackageLoading);
		source
			.insert(&fwd_path!("main.bsx"), "<i>two</i>".to_string())
			.await
			.unwrap();
		world.update_local();
		PackageWatchPlugin::changed_above(&mut world, root);
		world.entity_mut(root).remove::<PackageLoading>();
		settle(&mut world).await;
		let root = self::root(&mut world);
		outline(&world, root).xpect_contains("two");
	}

	/// A package still loading as this process asks what another wrote is read
	/// again once it has loaded, as it may have been read before that.
	#[cfg(feature = "std")]
	#[beet_core::test]
	async fn a_package_still_loading_is_followed() {
		let (mut world, _source, root) =
			load(&[("main.bsx", "<i>one</i>")], Launched).await;
		world
			.entity_mut(root)
			.insert(PackageLoading)
			.remove::<LinkedPackage>();
		world
			.run_async_local_then(async move |world| {
				PackageWatchPlugin::follow_records(&world).await
			})
			.await;
		// latched until it has loaded
		world.entity(root).contains::<PackageChanged>().xpect_true();
	}

	/// A rename read as an editor's write lands is read again and followed,
	/// never left until a source next changes.
	#[beet_core::test]
	async fn a_rename_overtaken_by_an_edit_is_followed() {
		let main =
			|name: &str| format!(r#"{name}<Instance document="Card.bsx"/>"#);
		let (mut world, source, root) = load(
			&[("main.bsx", &main("")), ("Card.bsx", "<i>one</i>")],
			Launched,
		)
		.await;
		// no reload of the world's own beside the one driven here
		world.entity_mut(root).insert(PackageLoading);
		source
			.insert(&fwd_path!("main.bsx"), main(r#"<Package name="todos"/>"#))
			.await
			.unwrap();
		let compile = world.get::<SourceCompile>(root).unwrap().clone();
		let reload = world
			.run_async_local_then(async move |world| {
				let report = compile.compile_changed().await.unwrap();
				let renamed = compile.open(report).await.unwrap();
				PackageReload::read(&world, root, Some(renamed)).await
			})
			.await
			.unwrap()
			.unwrap();
		// the change was taken as the reload began
		world
			.entity_mut(root)
			.remove::<(PackageChanged, PackageLoading)>();
		PackageReloading::overtake(&mut world);
		reload.land(&mut world).unwrap();
		settle(&mut world).await;
		let root = self::root(&mut world);
		world
			.get::<LinkedPackage>(root)
			.unwrap()
			.package()
			.package()
			.name
			.as_str()
			.xpect_eq("todos");
	}

	/// A runtime is of the version its package declares, an edit of it
	/// included, and of none where it declares none.
	#[cfg(feature = "compile")]
	#[beet_core::test]
	async fn the_runtime_is_of_its_packages_version() {
		let (mut world, source, _root) = load(
			&[("main.bsx", r#"<Package name="todos" version="0.1.0"/>"#)],
			Launched,
		)
		.await;
		world.init_resource::<RuntimeConfig>();
		let version =
			|world: &World| world.resource::<RuntimeConfig>().version.clone();
		edit(
			&mut world,
			&source,
			"main.bsx",
			r#"<Package name="todos" version="0.2.0"/>"#,
		)
		.await;
		version(&world).xpect_eq(Some("0.2.0".into()));
		edit(
			&mut world,
			&source,
			"main.bsx",
			r#"<Package name="todos"/>"#,
		)
		.await;
		version(&world).xpect_none();
	}

	/// Run frames and tasks until no change is latched or reloading.
	async fn settle(world: &mut World) {
		for _ in 0..40 {
			world.update_local();
			AsyncRunner::settle_async_tasks(world).await;
			let idle = world.resource::<PackageReloading>().running == 0
				&& world.query_once::<&PackageChanged>().is_empty();
			if idle {
				world.update_local();
				return;
			}
		}
		panic!("the package never settled");
	}

	/// Write `text` at `path` in `source`, then settle.
	async fn edit(
		world: &mut World,
		source: &BlobStore,
		path: &str,
		text: &str,
	) {
		source
			.insert(&FwdPath::new(path).unwrap(), text.to_string())
			.await
			.unwrap();
		settle(world).await;
	}

	/// The entry root, the one root carrying [`Launched`].
	fn root(world: &mut World) -> Entity {
		world
			.query_filtered::<Entity, With<Launched>>()
			.single(world)
			.unwrap()
	}

	/// The root of what the instance of `path` under `root` built.
	fn built(world: &mut World, path: &str) -> Vec<Entity> {
		world
			.query_once::<&Activation>()
			.into_iter()
			.filter(|activation| activation.path.as_str() == path)
			.map(|activation| activation.root)
			.collect()
	}

	/// What the package record linked at `root` warns of, each as text.
	fn warnings(world: &World, root: Entity) -> Vec<String> {
		world
			.get::<LinkedPackage>(root)
			.unwrap()
			.package()
			.body()
			.try_get::<CompileWarnings>()
			.unwrap()
			.unwrap_or_default()
			.0
			.iter()
			.map(ToString::to_string)
			.collect()
	}

	/// Write `text` as the scene of `path`, the patches an edit made as
	/// text needs over its compiled scene, then settle.
	async fn edit_scene(
		world: &mut World,
		root: Entity,
		path: &str,
		text: &str,
	) {
		let linked = world.get::<LinkedPackage>(root).unwrap().clone();
		let body = DocParsers::of(world)
			.body(&MediaBytes::new_bsx(text))
			.unwrap();
		let path = FwdPath::new(path).unwrap();
		let parsers = DocParsers::of(world);
		world
			.run_async_local_then(async move |_| {
				linked.write_patches(&parsers, &path, &body).await
			})
			.await
			.unwrap();
		settle(world).await;
	}

	/// An edit is the user's version, its patches laid over every compile:
	/// of another document, and of its own source, which then says that the
	/// source moved under each patch, naming both scenes. The patched
	/// document resolves again only when its scene moves.
	#[beet_core::test]
	async fn an_edit_is_kept_across_compiles() {
		let (mut world, source, root) = load(
			&[
				("Card.bsx", "<i>one</i>"),
				("Other.bsx", "<b/>"),
				(
					"main.bsx",
					r#"<main><Instance document="./Card"/><Instance document="./Other"/></main>"#,
				),
			],
			Launched,
		)
		.await;
		let resolves =
			|world: &World| world.resource::<ResolveCache>().resolves();
		edit_scene(&mut world, root, "Card.bsx", "<i>two</i>").await;
		outline(&world, root).xpect_eq("<main><i>two</i><b></b></main>");
		resolves(&world).xpect_eq(1);
		edit(&mut world, &source, "Other.bsx", "<u/>").await;
		outline(&world, root).xpect_eq("<main><i>two</i><u></u></main>");
		resolves(&world).xpect_eq(1);
		let card = fwd_path!("Card.bsx");
		let made_against = world
			.get::<LinkedPackage>(root)
			.unwrap()
			.package()
			.files()
			.scene(&card)
			.unwrap()
			.record
			.body
			.clone();
		warnings(&world, root).xpect_empty();

		edit(&mut world, &source, "Card.bsx", "<i>three</i>").await;
		outline(&world, root).xpect_eq("<main><i>two</i><u></u></main>");
		resolves(&world).xpect_eq(2);
		let compiled = world
			.get::<LinkedPackage>(root)
			.unwrap()
			.package()
			.files()
			.scene(&card)
			.unwrap()
			.record
			.body
			.clone();
		warnings(&world, root)
			.join("\n")
			.xpect_contains("the source changed under the patch at `Card.bsx#")
			.xpect_contains(made_against.as_str())
			.xpect_contains(compiled.as_str());
	}

	/// A schema-only document nothing instantiates follows its edit: a state
	/// document naming it as its rows' item validates against the edited
	/// fields.
	#[beet_core::test]
	async fn a_schema_only_document_follows_its_edit() {
		let (mut world, _, root) = load(
			&[
				("Item.bsx", r#"<StringField name="label"/>"#),
				("main.bsx", "<main/>"),
			],
			Launched,
		)
		.await;
		world.spawn((
			ChildOf(root),
			DocumentSchema::new(ValueSchema::List(ListSchema {
				item: Box::new(ValueSchema::document(fwd_path!("Item.bsx"))),
				..default()
			})),
		));
		settle(&mut world).await;
		let item = fwd_path!("Item.bsx");
		let fields = |world: &World| match world
			.resource::<SchemaRegistry>()
			.lookup_located(None, &item)
			.found()
		{
			Some(ValueSchema::Struct(schema)) => schema.fields.len(),
			other => panic!("expected a struct, got {other:?}"),
		};
		fields(&world).xpect_eq(1);
		edit_scene(
			&mut world,
			root,
			"Item.bsx",
			r#"<StringField name="label"/><BoolField name="done"/>"#,
		)
		.await;
		fields(&world).xpect_eq(2);
	}

	/// An edit passing through fields that do not fold, a field added before
	/// it is named, is the user's version all the same: written, its schema
	/// the one it was edited from, the refusal a diagnostic on the edit, and
	/// the edit naming the field folds again.
	#[beet_core::test]
	async fn an_unfolded_edit_is_written() {
		let (mut world, _, root) = load(
			&[
				(
					"Item.bsx",
					r#"<StringField name="label"/><i>{$prop:label}</i>"#,
				),
				(
					"main.bsx",
					r#"<main><Instance document="./Item" props={label:"x"}/></main>"#,
				),
			],
			Launched,
		)
		.await;
		let item = fwd_path!("Item.bsx");
		let located = |world: &World| {
			world
				.resource::<SchemaRegistry>()
				.lookup_located(None, &item)
				.found()
				.cloned()
		};
		let before = located(&world).unwrap();
		edit_scene(
			&mut world,
			root,
			"Item.bsx",
			r#"<StringField name="label"/><BoolField/><i>{$prop:label}</i>"#,
		)
		.await;
		located(&world).xpect_eq(Some(before));
		// an instance refuses until the fields fold again
		outline(&world, root).xpect_contains("<pre>");
		warnings(&world, root)[0]
			.as_str()
			.xpect_contains("a root field and named fields")
			.xpect_contains("keeps the meta its source compiles to");
		edit_scene(
			&mut world,
			root,
			"Item.bsx",
			r#"<StringField name="label"/><BoolField name="done"/><i>{$prop:label}</i>"#,
		)
		.await;
		outline(&world, root).xpect_eq("<main><i>x</i></main>");
		let ValueSchema::Struct(schema) = located(&world).unwrap() else {
			panic!("a struct root");
		};
		schema.fields.len().xpect_eq(2);
		warnings(&world, root).xpect_empty();
	}

	/// An edit to a field is an edit to the schema: the shown scene's
	/// schema follows, a passing instance reloads under the new default, and
	/// an instance the new schema refuses renders the refusal in its place
	/// and is a warning naming the instance, the field and the patched
	/// document, which a compile laying the patches over raises again.
	#[beet_core::test]
	async fn an_edited_field_is_the_schema() {
		let (mut world, source, root) = load(
			&[
				(
					"Card.bsx",
					r#"<StringField name="title" default="one"/><i>{$prop:title}</i>"#,
				),
				(
					"main.bsx",
					r#"<main><Instance document="./Card"/><Instance document="./Card" props={title:"mine"}/></main>"#,
				),
			],
			Launched,
		)
		.await;
		outline(&world, root).xpect_eq("<main><i>one</i><i>mine</i></main>");
		edit_scene(
			&mut world,
			root,
			"Card.bsx",
			r#"<StringField name="title" default="two"/><i>{$prop:title}</i>"#,
		)
		.await;
		outline(&world, root).xpect_eq("<main><i>two</i><i>mine</i></main>");
		let card = fwd_path!("Card.bsx");
		let props = |world: &World| {
			let linked = world.get::<LinkedPackage>(root).unwrap();
			let (_, cid) = linked
				.package()
				.scene(&DocPath::from(card.clone()))
				.unwrap();
			world
				.resource::<PrefabCache>()
				.get(&linked.key(), &card, &cid)
				.unwrap()
				.schema()
				.cloned()
		};
		let ValueSchema::Struct(schema) = props(&world).unwrap().schema else {
			panic!("a struct root");
		};
		schema.fields[0]
			.on_missing
			.clone()
			.xpect_eq(Some(OnMissing::Default(Value::str("two"))));
		warnings(&world, root).xpect_empty();

		edit_scene(
			&mut world,
			root,
			"Card.bsx",
			r#"<U8Field name="title" default=2/><i>{$prop:title}</i>"#,
		)
		.await;
		outline(&world, root).xpect_eq(
			"<main><i>2</i><pre>Card.bsx takes `title` as a `u8`, not a string</pre></main>",
		);
		warnings(&world, root)[0]
			.as_str()
			.xpect_contains("main.bsx at")
			.xpect_contains("Card.bsx takes `title` as a `u8`, not a string")
			.xpect_contains("under the patches to `Card.bsx`");

		// a compile laying the patches over raises it again, never
		// refusing, the entry reloading onto a fresh root
		edit(&mut world, &source, "main.bsx", r#"<main><Instance document="./Card"/><Instance document="./Card" props={title:"mine"}/><b/></main>"#).await;
		let root = self::root(&mut world);
		warnings(&world, root)
			.iter()
			.filter(|warning| warning.contains("takes `title` as a `u8`"))
			.count()
			.xpect_eq(1);
	}

	/// A launch from source keeps the patches the last process wrote, and a
	/// discard restores what the source compiles to, its instances
	/// reloading.
	#[beet_core::test]
	async fn an_edit_survives_a_restart_until_discarded() {
		let memory = InMemoryBlobStore::new();
		let source = BlobStore::new(memory.clone());
		for (path, text) in [
			("Card.bsx", "<i>one</i>"),
			("main.bsx", r#"<main><Instance document="./Card"/></main>"#),
		] {
			source
				.insert(&FwdPath::new(path).unwrap(), text.to_string())
				.await
				.unwrap();
		}
		let (mut world, root) = launch_over(memory.clone(), Launched).await;
		edit_scene(&mut world, root, "Card.bsx", "<i>two</i>").await;
		drop(world);
		source
			.insert(&fwd_path!("Card.bsx"), "<i>three</i>".to_string())
			.await
			.unwrap();

		let (mut world, root) = launch_over(memory, Launched).await;
		outline(&world, root).xpect_eq("<main><i>two</i></main>");
		let linked = world.get::<LinkedPackage>(root).unwrap().clone();
		let parsers = DocParsers::of(&world);
		world
			.run_async_local_then(async move |_| {
				linked.discard_patches(&parsers, "Card.bsx").await
			})
			.await
			.unwrap()
			.xpect_eq(1);
		world
			.run_async_local_then(async move |world| {
				LinkedPackage::reload(&world, root, false).await
			})
			.await
			.unwrap();
		settle(&mut world).await;
		outline(&world, root).xpect_eq("<main><i>three</i></main>");
		let linked = world.get::<LinkedPackage>(root).unwrap().clone();
		linked.package().patches().is_empty().xpect_true();
		let card = fwd_path!("Card.bsx");
		linked
			.package()
			.scene(&DocPath::from(card.clone()))
			.unwrap()
			.1
			.xpect_eq(
				linked
					.package()
					.files()
					.scene(&card)
					.unwrap()
					.record
					.body
					.clone(),
			);
	}

	/// An edit made and written while a reload runs is not reverted by what
	/// that reload read before it, which lands nothing and reads again.
	#[beet_core::test]
	async fn an_edit_written_during_a_reload_outlives_it() {
		let (mut world, _, root) = load(
			&[
				("Card.bsx", "<i>one</i>"),
				("main.bsx", r#"<main><Instance document="./Card"/></main>"#),
			],
			Launched,
		)
		.await;
		let linked = world.get::<LinkedPackage>(root).unwrap().clone();
		let card = DocPath::from(fwd_path!("Card.bsx"));
		let prefab = linked.held(&mut world, &card).unwrap().unwrap();
		let host = world.spawn(ChildOf(root)).id();
		SceneDocument::open(&mut world, host, &prefab).unwrap();
		// another runtime moves the record, and the reload reads it
		let body = DocParsers::of(&world)
			.body(&MediaBytes::new_bsx("<i>three</i>"))
			.unwrap();
		let parsers = DocParsers::of(&world);
		let reload = world
			.run_async_local_then(async move |world| {
				linked
					.write_patches(&parsers, &fwd_path!("Card.bsx"), &body)
					.await
					.unwrap();
				PackageReload::read(&world, root, None).await
			})
			.await
			.unwrap()
			.unwrap();
		// an edit made and written since
		let scene = &mut world.get_mut::<Record>(host).unwrap().value;
		let text = SceneEntities::of(scene)
			.unwrap()
			.keys()
			.unwrap()
			.into_iter()
			.find(|key| key.as_str().contains("#text"))
			.unwrap();
		SceneEntities::of_mut(scene)
			.unwrap()
			.insert_component(text, &DefId::of::<Value>(), "two")
			.unwrap();
		RecordSync::settle(&mut world);
		SceneDocument::hold_write(&mut world, host);
		SceneDocument::land_write(&mut world, host);

		reload.land(&mut world).unwrap();
		outline(&world, root).xpect_eq("<main><i>two</i></main>");
		// what the package holds is read again, this edit never reaching it
		settle(&mut world).await;
		outline(&world, root).xpect_eq("<main><i>three</i></main>");
	}

	/// An instance whose document an editor is still writing sits a reload out,
	/// since the editor's next write brings the record to what the instance
	/// shows: a record read between two of its writes is already behind it,
	/// and reloading to it would revert the page under the cursor.
	#[beet_core::test]
	async fn an_instance_an_editor_is_writing_sits_out_a_reload() {
		let (mut world, _, root) = load(
			&[
				("Card.bsx", "<i>one</i>"),
				("main.bsx", r#"<main><Instance document="./Card"/></main>"#),
			],
			Launched,
		)
		.await;
		let linked = world.get::<LinkedPackage>(root).unwrap().clone();
		let card = DocPath::from(fwd_path!("Card.bsx"));
		let prefab = linked.held(&mut world, &card).unwrap().unwrap();
		// another runtime moves the record, unheard as yet
		let body = DocParsers::of(&world)
			.body(&MediaBytes::new_bsx("<i>three</i>"))
			.unwrap();
		let other = linked.clone();
		let parsers = DocParsers::of(&world);
		world
			.run_async_local_then(async move |_| {
				other
					.write_patches(&parsers, &fwd_path!("Card.bsx"), &body)
					.await
			})
			.await
			.unwrap();
		// an edit applied to the instance, its write in flight
		let host = world.spawn(ChildOf(root)).id();
		SceneDocument::open(&mut world, host, &prefab).unwrap();
		let scene = &mut world.get_mut::<Record>(host).unwrap().value;
		let text = SceneEntities::of(scene)
			.unwrap()
			.keys()
			.unwrap()
			.into_iter()
			.find(|key| key.as_str().contains("#text"))
			.unwrap();
		SceneEntities::of_mut(scene)
			.unwrap()
			.insert_component(text, &DefId::of::<Value>(), "two")
			.unwrap();
		RecordSync::settle(&mut world);
		SceneDocument::hold_write(&mut world, host);
		outline(&world, root).xpect_eq("<main><i>two</i></main>");

		// the reload reads the record behind the edit
		world
			.run_async_local_then(async move |world| {
				LinkedPackage::reload(&world, root, false).await
			})
			.await
			.unwrap();
		settle(&mut world).await;
		outline(&world, root).xpect_eq("<main><i>two</i></main>");
	}

	/// An edit to a document reloads every instance of it, and no other.
	#[beet_core::test]
	async fn an_edit_reloads_every_instance_of_it() {
		let (mut world, source, root) = load(
			&[
				("Card.bsx", "<i/>"),
				("Other.bsx", "<b/>"),
				(
					"main.bsx",
					r#"<main><Instance document="./Card"/><Instance document="./Card"/><Instance document="./Other"/></main>"#,
				),
			],
			Launched,
		)
		.await;
		let other = built(&mut world, "Other.bsx");
		edit(&mut world, &source, "Card.bsx", "<em/>").await;
		outline(&world, root)
			.xpect_eq("<main><em></em><em></em><b></b></main>");
		built(&mut world, "Other.bsx").xpect_eq(other);
		self::root(&mut world).xpect_eq(root);
	}

	/// An instance at work keeps its scene however its document or one it
	/// nests changes, and shows the newest of each as its hold is removed, one
	/// changed back since among them.
	#[beet_core::test]
	async fn a_held_instance_reloads_once_let_go() {
		let (mut world, source, root) = load(
			&[
				("Leaf.bsx", "<i/>"),
				("Card.bsx", r#"<p><Instance document="./Leaf"/></p>"#),
				("Other.bsx", "<b/>"),
				(
					"main.bsx",
					r#"<main><Instance document="./Card"/><Instance document="./Other"/></main>"#,
				),
			],
			Launched,
		)
		.await;
		let card = built(&mut world, "Card.bsx")[0];
		let site = world.get::<ChildOf>(card).unwrap().parent();
		world.entity_mut(site).insert(HoldReload);
		edit(&mut world, &source, "Leaf.bsx", "<em/>").await;
		edit(&mut world, &source, "Other.bsx", "<u/>").await;
		outline(&world, root).xpect_eq("<main><p><i></i></p><u></u></main>");
		// a nested change alone reloads what it is nested in no further
		world.entity_mut(site).remove::<HoldReload>();
		outline(&world, root).xpect_eq("<main><p><em></em></p><u></u></main>");
		built(&mut world, "Card.bsx").xpect_eq(vec![card]);

		world.entity_mut(site).insert(HoldReload);
		let nested = r#"<Instance document="./Leaf"/>"#;
		for card in [format!("<h1>{nested}</h1>"), format!("<h2>{nested}</h2>")]
		{
			edit(&mut world, &source, "Card.bsx", &card).await;
		}
		outline(&world, root).xpect_eq("<main><p><em></em></p><u></u></main>");
		world.entity_mut(site).remove::<HoldReload>();
		outline(&world, root)
			.xpect_eq("<main><h2><em></em></h2><u></u></main>");

		world.entity_mut(site).insert(HoldReload);
		for card in ["<h3/>".to_string(), format!("<h2>{nested}</h2>")] {
			edit(&mut world, &source, "Card.bsx", &card).await;
		}
		world.entity_mut(site).remove::<HoldReload>();
		outline(&world, root)
			.xpect_eq("<main><h2><em></em></h2><u></u></main>");
	}

	/// The content authored under an instance moves into the new scene's slots,
	/// the same entities.
	#[beet_core::test]
	async fn slot_children_move_with_the_reload() {
		let (mut world, source, root) = load(
			&[
				("Card.bsx", "<section><slot/></section>"),
				(
					"main.bsx",
					r#"<main><Instance document="./Card"><p>body</p></Instance></main>"#,
				),
			],
			Launched,
		)
		.await;
		let body = world
			.query_once::<(Entity, &Element)>()
			.into_iter()
			.find(|(_, element)| element.tag() == "p")
			.unwrap()
			.0;
		edit(
			&mut world,
			&source,
			"Card.bsx",
			"<article><slot/></article>",
		)
		.await;
		outline(&world, root)
			.xpect_eq("<main><article><p>body</p></article></main>");
		world
			.get::<ChildOf>(body)
			.map(ChildOf::parent)
			.and_then(|parent| world.get::<Element>(parent))
			.map(|element| element.tag().to_string())
			.xpect_eq(Some("article".to_string()));
	}

	/// What a user set on an inline record survives its instance's reload,
	/// read back through [`Records`] by its place, and the author's changed
	/// default reaches a field the user never set.
	#[beet_core::test]
	async fn an_inline_record_survives_a_reload() {
		let card = |label: &str, extra: &str| {
			format!(
				r#"<section><div {{Record{{value: {{count: 0, label: "{label}"}}}}}}/>{extra}</section>"#
			)
		};
		let (mut world, source, _) = load(
			&[
				("Card.bsx", &card("a", "")),
				("main.bsx", r#"<main><Instance document="./Card"/></main>"#),
			],
			(
				Launched,
				PackageStore::root(BlobStore::temp()),
				UserTableStore,
				InMemoryTableStore::new(),
			),
		)
		.await;
		let record = |world: &mut World| {
			world
				.query_once::<(&Element, &Record)>()
				.into_iter()
				.find(|(element, _)| element.tag() == "div")
				.map(|(_, record)| record.value.clone())
				.unwrap()
		};
		for mut record in world
			.query_filtered::<&mut Record, With<Element>>()
			.iter_mut(&mut world)
		{
			record
				.value
				.set_path(&[FieldSegment::key("count")], 5)
				.unwrap();
		}
		settle(&mut world).await;
		edit(&mut world, &source, "Card.bsx", &card("b", "<footer/>")).await;
		record(&mut world).xpect_eq(value!({ "count": 5, "label": "b" }));
	}

	/// A user's patch, written to the user's space on its first write and not
	/// before, survives the author's next compile, which their new entity
	/// arrives beside.
	#[beet_core::test]
	async fn a_users_patch_survives_the_authors_next_compile() {
		let (mut world, source, _) = load(
			&[("main.bsx", "<main><p>one</p></main>")],
			(
				Launched,
				PackageStore::root(BlobStore::temp()),
				UserTableStore,
				InMemoryTableStore::new(),
			),
		)
		.await;
		let entry = root(&mut world);
		let mine = world.get::<TableStore>(entry).unwrap().clone();
		let upstream = async || {
			mine.get(
				UpstreamRecord::COLLECTION.as_str(),
				UpstreamRecord::rkey(),
			)
			.await
			.unwrap()
		};
		upstream().await.xpect_none();
		let text = world
			.query_once::<(Entity, &Value)>()
			.into_iter()
			.find(|(_, value)| **value == Value::str("one"))
			.map(|(entity, _)| entity)
			.unwrap();
		let key = world
			.get::<Activation>(entry)
			.unwrap()
			.keys
			.get_file_key(text)
			.unwrap()
			.clone();
		let target = SceneAddress::of_component(DefId::of::<Value>())
			.with_place([key])
			.with_scene(DocPath::parse("main.bsx").unwrap());
		world
			.run_async_local_then(async move |world| {
				SceneLayers::put_patch(
					&world.entity(entry),
					PatchRecord::new(target, PatchOp::Set(Value::str("two"))),
				)
				.await
			})
			.await
			.unwrap();
		settle(&mut world).await;
		outline(&world, entry).xpect_eq("<main><p>two</p></main>");
		upstream().await.xpect_some();

		edit(
			&mut world,
			&source,
			"main.bsx",
			"<main><p>one</p><b/></main>",
		)
		.await;
		let entry = root(&mut world);
		outline(&world, entry).xpect_eq("<main><p>two</p><b></b></main>");
	}

	/// A document referencing a changed plain file reloads with it, and one
	/// referencing a changed document by anything but an instance does not,
	/// whatever uses that document binding its new scene.
	#[beet_core::test]
	async fn an_importer_reloads_with_its_import() {
		let (mut world, source, _) = load(
			&[
				("style.css", "a {}"),
				(
					"Page.bsx",
					r#"<section><Instance document="./Card"/><Uses document="style.css"/></section>"#,
				),
				("Layout.bsx", "<html><slot/></html>"),
				("Card.bsx", "<i/>"),
				(
					"main.bsx",
					r#"<main><Instance document="./Page"/><Uses document="Layout.bsx"/></main>"#,
				),
			],
			Launched,
		)
		.await;
		let page = built(&mut world, "Page.bsx");
		edit(&mut world, &source, "style.css", "a { color: red }").await;
		let edited = built(&mut world, "Page.bsx");
		edited.xpect_not_eq(page);
		let main = built(&mut world, "main.bsx");
		edit(&mut world, &source, "Card.bsx", "<b/>").await;
		built(&mut world, "Page.bsx").xpect_eq(edited);
		built(&mut world, "main.bsx").xpect_eq(main);
	}

	/// The entry reloads onto a fresh root standing up with the launch's
	/// components, the old one despawned, one a world holds one of (the
	/// package store) among them.
	#[beet_core::test]
	async fn the_entry_reloads_onto_a_fresh_root() {
		let (mut world, source, root) = load(
			&[("main.bsx", "<main>one</main>")],
			(Launched, PackageStore, BlobStore::temp()),
		)
		.await;
		edit(&mut world, &source, "main.bsx", "<main>two</main>").await;
		world.get_entity(root).is_err().xpect_true();
		let fresh = self::root(&mut world);
		outline(&world, fresh).xpect_eq("<main>two</main>");
		world.get::<LinkedPackage>(fresh).is_some().xpect_true();
		world.get::<PackageStore>(fresh).is_some().xpect_true();
		world
			.get::<Activation>(fresh)
			.unwrap()
			.path
			.as_str()
			.xpect_eq("main.bsx");
	}

	/// A launch whose sources did not compile builds its entry once a fix
	/// lands, the compile it holds watching them all along.
	#[beet_core::test]
	async fn a_broken_entry_builds_once_fixed() {
		let mut world =
			(AsyncPlugin, RecordPlugin, StorePlugin, SceneStorePlugin)
				.into_world();
		let memory = InMemoryBlobStore::new();
		let source = BlobStore::new(memory.clone());
		source
			.insert(&fwd_path!("main.bsx"), "<main {")
			.await
			.unwrap();
		let compile = SourceCompile::new(
			PackageCompiler::new(
				DocParsers::of(&world).clone(),
				PackageLoader::local_pds(&source),
			),
			source.clone(),
			fwd_path!("main.bsx"),
			BlobCache::new(BlobStore::temp()),
		);
		world.spawn((Launched, compile.clone()));
		compile.link().await.xpect_err();
		world.spawn(memory);
		edit(&mut world, &source, "main.bsx", "<main>fixed</main>").await;
		let root = root(&mut world);
		outline(&world, root).xpect_eq("<main>fixed</main>");
	}

	/// An edit to a package other processes may write compiles it once, its
	/// sources listed as often as one compile lists them.
	#[cfg(not(target_arch = "wasm32"))]
	#[beet_core::test]
	async fn an_edit_compiles_once() {
		let mut world =
			(AsyncPlugin, RecordPlugin, StorePlugin, SceneStorePlugin)
				.into_world();
		let dir = TempDir::new().unwrap();
		let directory = FsStore::new(dir.path().clone());
		let counting = CountingBlobStore::new(directory.clone());
		let source = BlobStore::new(counting.clone());
		let entry = fwd_path!("main.bsx");
		source.insert(&entry, "<main>one</main>").await.unwrap();
		let (pds, lock) = PackageLoader::shared_pds(&BlobStore::new(directory))
			.await
			.unwrap();
		lock.is_some().xpect_true();
		let compile = SourceCompile::new(
			PackageCompiler::new(DocParsers::of(&world).clone(), pds),
			source.clone(),
			entry.clone(),
			BlobCache::new(BlobStore::temp()),
		)
		.with_lock(lock);
		let root = world.spawn((Launched, compile.clone())).id();
		world
			.run_async_local_then({
				let compile = compile.clone();
				async move |world| {
					compile.link().await?.build_entry(&world, root).await
				}
			})
			.await
			.unwrap();
		let lists = || counting.calls(BlobOp::List);
		source.insert(&entry, "<main>two</main>").await.unwrap();
		let before = lists();
		compile.compiler.compile(&source, &entry).await.unwrap();
		let one = lists() - before;
		one.xpect_greater_than(0);

		source.insert(&entry, "<main>three</main>").await.unwrap();
		let before = lists();
		world
			.run_async_local_then(async move |world| {
				LinkedPackage::reload(&world, root, true).await
			})
			.await
			.unwrap();
		(lists() - before).xpect_eq(one);
		let root = self::root(&mut world);
		outline(&world, root).xpect_eq("<main>three</main>");
	}

	/// A change that leaves every scene as it was reloads nothing.
	#[beet_core::test]
	async fn an_unchanged_compile_reloads_nothing() {
		let (mut world, source, _) = load(
			&[
				("Card.bsx", "<i/>"),
				("main.bsx", r#"<main><Instance document="./Card"/></main>"#),
			],
			Launched,
		)
		.await;
		let card = built(&mut world, "Card.bsx");
		edit(&mut world, &source, "Card.bsx", "<i/>").await;
		edit(&mut world, &source, "notes.txt", "hi").await;
		built(&mut world, "Card.bsx").xpect_eq(card);
	}
}
