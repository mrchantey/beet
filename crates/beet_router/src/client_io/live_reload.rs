//! Dev-mode live reload: subscribe to the package store, refresh the world, tell
//! clients.
//!
//! The trigger is a [`BlobEvent`], not a filesystem watcher: the package store's own
//! watcher (fs notify, in-memory broadcast, localStorage) emits one, drained into
//! the global `On<BlobEvent>` by [`StorePlugin`]. So an in-memory or remote store
//! drives reloads the same way a local dir does, and nothing here touches the
//! filesystem directly.

use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_net::sockets::Message;
#[cfg(test)]
use beet_net::sockets::MessageSend;

/// The [`ClientIoBroadcast`] payload instructing clients to reload the page.
pub(crate) const RELOAD_MESSAGE: &str = "reload";

/// Dev-mode live reload for a no-code site, placed on the site root (which carries
/// the site [`BlobStore`]). Any change to that store surfaces as a [`BlobEvent`]
/// (emitted by the store's watcher). The change itself is applied by the blob
/// reactions the event's propagation fires (an edited page's route re-reads
/// itself, a created or removed file rescans its dir, see [`BlobReactions`], and
/// an instantiated document is forgotten, so its next use reads it again); this component adds the dev loop around them: once
/// they settle, broadcast `RELOAD_MESSAGE` over the world's [`ClientIo`]
/// channel (spawned as a child if none exists), run the render diagnostics and
/// repaint the in-world navigators. The
/// [`LiveReloadScript`](super::LiveReloadScript) widget turns the broadcast into
/// a browser reload.
///
/// Store-agnostic: the reload reads the site content through the resolved store, so
/// a filesystem, in-memory, or remote backing all reload identically.
#[derive(Debug, Clone, Component)]
pub struct LiveReload {
	/// Store paths matching an exclude never trigger a reload; defaults to the
	/// `.git`/`dist`/`target` dirs, the churn a served site never edits, matched
	/// by segment so a `targets.md` page still reloads.
	pub filter: GlobFilter,
}

impl Default for LiveReload {
	fn default() -> Self {
		Self {
			filter: GlobFilter::default()
				.with_exclude_dir(".git")
				.with_exclude_dir("dist")
				.with_exclude_dir("target"),
		}
	}
}

impl LiveReload {
	/// A live reload with the default exclude filter.
	pub fn new() -> Self { Self::default() }
}

/// Marks a [`LiveReload`] root with a change pending: the debounce latch (a
/// burst of `BlobEvent`s folds into one reload), carrying whether any change was
/// *structural* (the entry document or one it instantiates per the installed
/// [`EntryReloader`]), which upgrades the reload to a full teardown+rebuild.
///
/// This is the only bespoke reload state: "a reload is in flight" is not a
/// second marker but the pending/settle primitive itself. The reactions a
/// change fires park [`TemplatePending`] dependencies under the root (a route
/// re-read, a dir rescan each hold a [`PendingGuard`]), and
/// [`process_live_reloads`] defers dispatch while any set under the root is
/// non-empty, so a change landing mid-reload only re-latches here and drives
/// exactly one follow-up once the tree settles.
#[derive(Debug, Default, Component)]
pub(crate) struct NeedsReload {
	/// Whether any latched change was structural, driving the full
	/// teardown+rebuild rather than the light content re-fire.
	pub structural: bool,
	/// Every store path the burst changed, narrowing the content reload's
	/// render diagnostics to the pages those files back.
	pub changed: HashSet<FwdPath>,
}

/// The async tail of the latest reload on a [`LiveReload`] root: settle the
/// rescan, broadcast, run the render diagnostics, repaint the in-world
/// navigators. Inserted per reload, so the next reload's insert drops the
/// previous tail and cancels it at its next await: a burst of saves never
/// reports the routes a later reload swapped out as errors, and a route check
/// in flight finishes and cleans up on its own (see
/// [`CheckReport::check_routes_in`]).
#[derive(Component)]
struct ReloadTail(#[allow(dead_code)] AsyncTask);

/// Observer: a spawned [`LiveReload`] gets a child [`ClientIo`] channel if the
/// world has none (its store's watcher already emits the change events, so no
/// per-site filesystem watcher is wired here).
pub(crate) fn start_live_reload(
	ev: On<Insert<LiveReload>>,
	channels: Query<&ClientIo>,
	mut commands: Commands,
) {
	if channels.is_empty() {
		commands.spawn((ChildOf(ev.entity), ClientIo));
	}
}

/// Observer: a [`BlobEvent`] landed; latch [`NeedsReload`] onto every
/// [`LiveReload`] site whose store owns the changed object (minus excluded
/// churn, and the files a table store in it keeps its rows in), upgrading an already-latched marker to structural rather than
/// clobbering it, so a structural change is never demoted by a following
/// content change in the same burst.
pub(crate) fn reload_site_on_change(
	ev: On<BlobEvent>,
	mut sites: Query<(
		Entity,
		&LiveReload,
		&BlobStore,
		Option<&mut NeedsReload>,
	)>,
	#[cfg(feature = "json")] tables: Query<&TableStore>,
	reloader: Option<Res<EntryReloader>>,
	mut commands: Commands,
) {
	#[cfg(feature = "json")]
	if tables.iter().any(|tables| tables.holds_blob(ev.event())) {
		return;
	}
	let structural = reloader
		.as_ref()
		.is_some_and(|reloader| reloader.is_structural(&ev.path));
	sites
		.iter_mut()
		.filter(|(_, site, store, _)| {
			store.did_change(ev.event()) && site.filter.passes(ev.path.as_str())
		})
		.for_each(|(entity, _, _, needs)| {
			debug!("package store changed, reloading: {}", ev.path);
			match needs {
				Some(mut needs) => {
					needs.structural |= structural;
					needs.changed.insert(ev.path.clone());
				}
				None => {
					commands.entity(entity).insert(NeedsReload {
						structural,
						changed: [ev.path.clone()].into_iter().collect(),
					});
				}
			}
		});
}

/// Drive the latched reloads once per tick: dispatch each [`NeedsReload`] site
/// whose subtree has settled (no [`TemplatePending`] set under the root is
/// outstanding), so an in-flight reload's own parked dependencies defer the
/// follow-up rather than a bespoke in-flight marker. A request being served
/// defers nothing: a content reload swaps routes under it and the route it
/// holds answers before it retires (see [`Retired`]). A structural change (the
/// entry document or one it instantiates) takes the full
/// teardown+rebuild; a content change re-fires in place.
pub(crate) fn process_live_reloads(world: &mut World) {
	let latched = world
		.with_state::<Query<Entity, (With<NeedsReload>, With<LiveReload>)>, _>(
			|query| query.iter().collect::<Vec<_>>(),
		);
	for root in latched {
		if subtree_pending(world, root) {
			continue;
		}
		let Some(needs) = world.entity_mut(root).take::<NeedsReload>() else {
			continue;
		};
		if needs.structural {
			rebuild_entry(world, root);
		} else {
			reload_site(world, root, needs.changed);
		}
	}
}

/// Whether any [`TemplatePending`] set on `root` or a descendant is outstanding,
/// ie a build or reload under this root has not settled yet.
fn subtree_pending(world: &mut World, root: Entity) -> bool {
	world
		.entity_mut(root)
		.iter_descendants_inclusive()
		.into_iter()
		.any(|entity| {
			world
				.get::<TemplatePending>(entity)
				.is_some_and(|pending| !pending.is_empty())
		})
}

/// The dev loop after a content change: the blob reactions have already
/// re-read what changed (see [`LiveReload`]), so this settles them and then
/// broadcasts [`RELOAD_MESSAGE`] to connected clients. `root` is the
/// [`LiveReload`] entity carrying the store, `changed` the store paths that
/// drove the reload (empty for an unconditional one).
///
/// The render diagnostics that follow are scoped to the pages the changed files
/// back where every change maps to one (a markdown edit re-checks its page, not
/// the site). The tail runs as the root's [`ReloadTail`], so the next reload
/// cancels it and a burst of saves never reports the routes it swapped out as
/// errors.
pub(crate) fn reload_site(
	world: &mut World,
	root: Entity,
	changed: HashSet<FwdPath>,
) {
	if !world.entity(root).contains::<BlobStore>() {
		warn!("live reload root {root} has no BlobStore");
		return;
	}
	// the in-world TUI navigators (no `ClientIo` client) to repaint directly.
	let navigators = in_world_navigators(world);
	let mut entity = world.entity_mut(root);
	let tail = entity.run_task(move |entity| async move {
		// the dev loop: settle the reactions' async re-reads and rescans (a web
		// client reloads on the broadcast and immediately re-requests its routes,
		// which must be the rescanned set rather than the one about to be swapped
		// out), then broadcast, surface render diagnostics (an unknown tag, dead
		// link or unknown class an edit introduced logs loudly), then repaint each
		// in-world navigator *after* the diagnostics so its freshly-built page is
		// the last render of each shared node (else the diagnostics' ephemeral
		// cleanup races the repaint and blanks the live TUI).
		let world = entity.world();
		// a changed document is a new scene: compile the package again and
		// relink it, so the next request binds what the source now holds
		if let Err(err) = entry_build::relink_entry(world, entity.id()).await {
			error!("live reload compile failed: {err}");
		}
		TemplatePending::settle(world).await;
		let routes = world
			.with(move |world: &mut World| {
				broadcast_reload(world);
				changed_routes(world, &changed)
			})
			.await;
		log_all_render_diagnostics(world, routes).await;
		for navigator in navigators {
			if let Err(err) = Navigator::reload(world.entity(navigator)).await {
				error!("live reload repaint failed: {err}");
			}
		}
		Ok(())
	});
	entity.insert(ReloadTail(tail));
}

/// The [`BlobPage`] routes serving exactly the `changed` store paths, ie the
/// pages a content reload needs to re-check; `None` (check everything) when any
/// change backs no page directly, eg a layout every page wears, or when
/// nothing specific changed.
fn changed_routes(
	world: &mut World,
	changed: &HashSet<FwdPath>,
) -> Option<HashSet<Entity>> {
	if changed.is_empty() {
		return None;
	}
	// each live route's root-relative store path, off its blob (a retired route
	// still answering a request backs no page now)
	let by_path = world.with_state::<Query<
		(Entity, &Blob),
		(With<BlobPage>, Without<Retired>),
	>, _>(|routes| {
		routes
			.iter()
			.map(|(entity, blob)| {
				(blob.store().subdir().join(blob.path()), entity)
			})
			.collect::<HashMap<_, _>>()
	});
	changed
		.iter()
		.map(|path| by_path.get(path).copied())
		.collect::<Option<HashSet<_>>>()
}

/// Broadcast [`RELOAD_MESSAGE`] to every connected [`ClientIo`] client.
fn broadcast_reload(world: &mut World) {
	let channels =
		world.with_state::<Query<Entity, With<ClientIo>>, _>(|query| {
			query.iter().collect::<Vec<_>>()
		});
	for channel in channels {
		world
			.entity_mut(channel)
			.trigger_target(ClientIoBroadcast(Message::text(RELOAD_MESSAGE)));
	}
}

/// The in-world [`Navigator`] entities (the live-TUI navigators that browse the
/// app's own routes with no socket client), to repaint on reload as the TUI
/// counterpart of the [`ClientIo`] reload broadcast.
///
/// Empty for an HTTP-only app, so the reload repaint is inert outside the live TUI.
fn in_world_navigators(world: &mut World) -> Vec<Entity> {
	world.with_state::<Query<(Entity, &Navigator)>, _>(|query| {
		query
			.iter()
			.filter(|(_, nav)| {
				matches!(nav.transport(), NavigatorTransport::InWorld { .. })
			})
			.map(|(entity, _)| entity)
			.collect()
	})
}

#[cfg(test)]
mod test {
	use super::*;
	use beet_action::prelude::*;
	use beet_ui::prelude::*;

	/// A router world with the live-reload observers + reload system, plus the
	/// `PackageConfig` the reload's render diagnostics read (see `site_layout`).
	fn reload_world() -> World {
		let mut world =
			(MinimalPlugins, AsyncPlugin, RouterPlugin).into_world();
		world.init_resource::<PackageConfig>();
		world
	}

	/// Write a site fixture (`templates/` + `routes/`) in a fresh [`TempDir`],
	/// returning it.
	fn site_fixture() -> TempDir {
		let root = TempDir::new_ws().unwrap();
		fs_ext::write(
			root.join("templates/Card.bsx"),
			"<section>first card</section>",
		)
		.unwrap();
		fs_ext::write(root.join("routes/index.md"), "# Home\n\nwelcome")
			.unwrap();
		fs_ext::write(
			root.join("routes/card.bsx"),
			r#"<main><Instance document="../templates/Card"/></main>"#,
		)
		.unwrap();
		root
	}

	/// Spawn a watched site: a router serving `routes/` from `store` (an `FsStore`,
	/// `InMemoryBlobStore`, ...) beside `extra`, marked [`LiveReload`] so
	/// `start_live_reload` gives it a [`ClientIo`] child, its package compiled
	/// and linked as a launch links it before anything watches it. Returns the
	/// root entity, which carries the store.
	async fn spawn_site<T: Component + Clone + BlobProvider>(
		world: &mut World,
		store: T,
		extra: impl Bundle,
	) -> Entity {
		let blobs = BlobStore::new(store.clone());
		let linked = test_package::link(world, &blobs).await;
		let loaded =
			LoadedEntry(ResolvedEntry::source(blobs, fwd_path!("main.bsx")));
		world
			.spawn((
				store,
				extra,
				linked,
				loaded,
				Router::with_defaults(),
				LiveReload::new(),
				children![RoutesDir::new(fwd_path!("routes"))],
			))
			.flush()
	}

	/// Surface a change to `path` in `store` the way its watcher would: the
	/// event routes through the propagation observers into the blob reactions
	/// and the reload latch, without waiting on notify.
	fn touch(
		world: &mut World,
		store: &BlobStore,
		path: &str,
		kind: BlobEventKind,
	) {
		world.trigger(BlobEvent::new(
			store.base(),
			FwdPath::new(path).unwrap(),
			kind,
		));
	}

	/// Run one frame (the reactions and the reload dispatch) and settle the
	/// tasks they spawned.
	async fn react(world: &mut World) {
		world.update_local();
		AsyncRunner::settle_async_tasks(world).await;
	}

	/// Editing a document a page instantiates and adding a route each reach the
	/// next request, the routes swapped. Reads the edits back through the
	/// `FsStore`, so nothing here touches the filesystem after the writes.
	#[beet_core::test]
	async fn reload_forgets_documents_and_swaps_routes() {
		let mut world = reload_world();
		let site_dir = site_fixture();
		let store = BlobStore::new(FsStore::new(site_dir.clone()));
		let root =
			spawn_site(&mut world, FsStore::new(site_dir.clone()), ()).await;
		// the RoutesDir scan is async, so settle it before reading the tree
		AsyncRunner::settle_async_tasks(&mut world).await;
		let routes_dir =
			world.with_state::<Query<Entity, With<RoutesDir>>, _>(|query| {
				query.single().unwrap()
			});
		world
			.entity(root)
			.get::<RouteTree>()
			.unwrap()
			.find(&["docs"])
			.xpect_none();

		let card = async |world: &mut World| {
			world
				.entity_mut(root)
				.exchange(Request::get("card").with_accept(MediaType::Html))
				.await
				.unwrap_str()
				.await
		};
		card(&mut world).await.xpect_contains("first card");

		// mutate the site: a new route and an edited document
		fs_ext::write(site_dir.join("routes/docs/intro.md"), "# Intro")
			.unwrap();
		fs_ext::write(
			site_dir.join("templates/Card.bsx"),
			"<section>second card</section>",
		)
		.unwrap();
		touch(
			&mut world,
			&store,
			"routes/docs/intro.md",
			BlobEventKind::Created,
		);
		touch(
			&mut world,
			&store,
			"templates/Card.bsx",
			BlobEventKind::Changed,
		);
		react(&mut world).await;

		// the new route landed in the rebuilt tree
		world
			.entity(root)
			.get::<RouteTree>()
			.unwrap()
			.find(&["docs", "intro"])
			.xpect_some();
		// the old routes swapped out exactly once, none lingering retired
		world
			.entity(routes_dir)
			.get::<Children>()
			.unwrap()
			.len()
			.xpect_eq(3);
		world.query_once::<&Retired>().len().xpect_eq(0);
		// the edited document is read again
		card(&mut world).await.xpect_contains("second card");
	}

	/// A row written to a table store kept in the watched package store reloads
	/// nothing, its first write and the next alike, where a page beside it
	/// does.
	#[cfg(feature = "json")]
	#[beet_core::test]
	async fn a_row_written_beside_a_site_reloads_nothing() {
		let mut world = reload_world();
		let root = spawn_site(
			&mut world,
			InMemoryBlobStore::new(),
			JsonTableStore::default(),
		)
		.await;
		AsyncRunner::settle_async_tasks(&mut world).await;
		let tables = world.get::<TableStore>(root).unwrap().clone();
		let blobs = world.get::<BlobStore>(root).unwrap().clone();
		for tables in [tables.clone(), tables.partition("chat").unwrap()] {
			for row in ["one", "two"] {
				tables
					.put(
						"rows",
						StoredRow::new(row, Row::default()).unwrap(),
						Precondition::Any,
					)
					.await
					.unwrap();
				// the store's own event, drained as a watcher's is
				world.update_local();
				AsyncRunner::settle_async_tasks(&mut world).await;
				world.entity(root).contains::<ReloadTail>().xpect_false();
			}
		}
		blobs
			.exists(&fwd_path!("chat.json"))
			.await
			.unwrap()
			.xpect_true();
		blobs
			.insert(&fwd_path!("routes/about.md"), "# About")
			.await
			.unwrap();
		tick_until(&mut world, |world| {
			world.entity(root).contains::<ReloadTail>()
		})
		.await;
	}

	/// Drive the world frame by frame until `done` answers true, panicking if
	/// it never does.
	async fn tick_until(world: &mut World, done: impl Fn(&World) -> bool) {
		for _ in 0..1000 {
			if done(world) {
				return;
			}
			world.update_local();
			AsyncRunner::tick(world).await;
		}
		panic!("condition never met");
	}

	/// A request in flight when a content reload lands keeps its route: the
	/// swap retires the old route rather than despawning it, the parked
	/// handler answers from it, and only then does it despawn, leaving the
	/// tree serving the rescanned set with no [`Retired`] entity behind.
	#[beet_core::test]
	async fn request_in_flight_survives_the_swap() {
		let mut world = reload_world();
		let site_dir = site_fixture();
		let root =
			spawn_site(&mut world, FsStore::new(site_dir.clone()), ()).await;
		AsyncRunner::settle_async_tasks(&mut world).await;
		let home_of = |world: &World| {
			RouteTree::of(world, root)
				.unwrap()
				.find(&[] as &[&str])
				.unwrap()
				.entity
		};
		let home = home_of(&world);
		// a gate every dispatch parks on, holding its route, opened once the
		// swap has landed
		let (open, gate) = OnceValue::<()>::oneshot();
		let gate = Store::new(Some(gate));
		let parked = Store::new(false);
		world
			.entity_mut(root)
			.get_mut_or_default::<MiddlewareList<Request, Response>>()
			.add({
				let (gate, parked) = (gate.clone(), parked.clone());
				move |request: Request, next: Next<Request, Response>| {
					let (gate, parked) = (gate.clone(), parked.clone());
					async move {
						parked.set(true);
						if let Some(gate) = gate.take() {
							gate.wait().await;
						}
						next.call(request).await
					}
				}
			});
		let response = Store::<Option<Response>>::default();
		let task = world.entity_mut(root).run_task({
			let response = response.clone();
			move |entity| async move {
				let res = entity.exchange(Request::get("")).await;
				response.set(Some(res));
			}
		});
		tick_until(&mut world, |_| parked.get()).await;

		// reload under the parked request: a page created beside the held one
		// rescans the dir, whose swap retires it (an edit to the held page alone
		// would refresh it in place)
		fs_ext::write(site_dir.join("routes/index.md"), "# Home\n\nedited")
			.unwrap();
		fs_ext::write(site_dir.join("routes/about.md"), "# About").unwrap();
		let store = BlobStore::new(FsStore::new(site_dir.clone()));
		touch(
			&mut world,
			&store,
			"routes/about.md",
			BlobEventKind::Created,
		);
		tick_until(&mut world, |world| {
			world.entity(home).contains::<Retired>()
		})
		.await;
		// hidden from dispatch, alive for the request holding it
		world.entity(home).contains::<RouteHidden>().xpect_true();
		home_of(&world).xpect_not_eq(home);
		world
			.get::<RouteInFlight>(home)
			.unwrap()
			.is_idle()
			.xpect_false();

		// released: the request answers from the retired route (a page, not
		// the 500 a despawned route answers), which then despawns, leaving
		// only the rescanned set
		open.signal(());
		AsyncRunner::settle_async_tasks(&mut world).await;
		task.is_finished().xpect_true();
		let response = response.take().unwrap();
		response.status().xpect_eq(StatusCode::OK);
		response.unwrap_str().await.xpect_contains("Home");
		world.get_entity(home).is_err().xpect_true();
		world.query_once::<&Retired>().len().xpect_eq(0);
		world
			.entity_mut(root)
			.exchange_str(Request::get(""))
			.await
			.xpect_contains("edited");
	}

	/// The store drives reloads, not the filesystem: an [`InMemoryBlobStore`]'s own
	/// watcher emits a [`BlobEvent`] on a write, which flows through the global event
	/// pipeline ([`StorePlugin`]) into a reload that rescans the store. Proves the
	/// in-memory watcher path and the store-agnostic live-reload integration.
	#[beet_core::test]
	async fn blob_event_drives_in_memory_reload() {
		let mut world = reload_world();
		let store = InMemoryBlobStore::new();
		// seed an initial route, then spawn the site over the same backing
		let handle = BlobStore::new(store.clone());
		handle
			.insert(&fwd_path!("routes/index.md"), "# Home")
			.await
			.unwrap();
		let root = spawn_site(&mut world, store, ()).await;
		// subscribe the in-memory watcher + settle the initial RoutesDir scan
		world.update_local();
		AsyncRunner::settle_async_tasks(&mut world).await;
		world
			.entity(root)
			.get::<RouteTree>()
			.unwrap()
			.find(&["about"])
			.xpect_none();

		// add a route through the store: the in-memory watcher emits a `BlobEvent`,
		// drained next update into the reload-on-change observer.
		handle
			.insert(&fwd_path!("routes/about.md"), "# About")
			.await
			.unwrap();
		// drain the event (PreUpdate) -> mark NeedsReload -> reload (Update), then
		// settle the async rescan.
		world.update_local();
		AsyncRunner::settle_async_tasks(&mut world).await;
		// the reload rescanned the store, so the new route is in the rebuilt tree
		world
			.entity(root)
			.get::<RouteTree>()
			.unwrap()
			.find(&["about"])
			.xpect_some();
	}

	/// A content reload narrows its diagnostics to the pages the changed files
	/// back: a markdown edit maps to its one route, while a template (which any
	/// page may use) or an unknown file widens the pass to every route.
	#[beet_core::test]
	async fn changed_routes_narrow_to_the_edited_pages() {
		let mut world = reload_world();
		let site_dir = site_fixture();
		let root =
			spawn_site(&mut world, FsStore::new(site_dir.clone()), ()).await;
		AsyncRunner::settle_async_tasks(&mut world).await;
		let home = world
			.entity(root)
			.get::<RouteTree>()
			.unwrap()
			.find(&[] as &[&str])
			.unwrap()
			.entity;
		let changed = |paths: &[&str]| {
			paths
				.iter()
				.map(|path| FwdPath::new(*path).unwrap())
				.collect()
		};
		changed_routes(&mut world, &changed(&["routes/index.md"]))
			.xpect_eq(Some([home].into_iter().collect()));
		changed_routes(&mut world, &changed(&["templates/Card.bsx"]))
			.xpect_none();
		changed_routes(
			&mut world,
			&changed(&["routes/index.md", "routes/missing.md"]),
		)
		.xpect_none();
		changed_routes(&mut world, &default()).xpect_none();
	}

	#[beet_core::test]
	async fn broadcasts_reload_to_clients() {
		let mut world = reload_world();
		let site_dir = site_fixture();
		let root =
			spawn_site(&mut world, FsStore::new(site_dir.clone()), ()).await;
		AsyncRunner::settle_async_tasks(&mut world).await;
		// the `ClientIo` channel `start_live_reload` spawned as the root's child
		let channel =
			world.with_state::<Query<Entity, With<ClientIo>>, _>(|query| {
				query.single().unwrap()
			});
		let received = Store::<Vec<Message>>::default();
		let captor = received.clone();
		world.spawn(ChildOf(channel)).observe_any(
			move |ev: On<MessageSend>| {
				captor.push(ev.event().inner().clone());
			},
		);

		reload_site(&mut world, root, default());
		AsyncRunner::settle_async_tasks(&mut world).await;

		received.get().xpect_eq(vec![Message::text(RELOAD_MESSAGE)]);
	}

	#[beet_core::test]
	fn spawns_a_channel_when_none_exists() {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		// no pre-set ClientIo: `start_live_reload` spawns one as the root's child
		let root = world
			.spawn((
				InMemoryBlobStore::new(),
				Router::with_defaults(),
				LiveReload::new(),
			))
			.flush();
		let channel = world
			.with_state::<Query<Entity, With<ClientIo>>, _>(|query| {
				query.single()
			})
			.unwrap();
		world
			.entity(channel)
			.get::<ChildOf>()
			.unwrap()
			.parent()
			.xpect_eq(root);
	}

	/// A deck fixture: zero-padded card files under `slides/` (deliberately
	/// out-of-order on disk) backing a [`CardDeck`] router. Returns the site dir.
	fn deck_fixture() -> TempDir {
		let root = TempDir::new_ws().unwrap();
		fs_ext::write(root.join("slides/02-beta.md"), "# Beta").unwrap();
		fs_ext::write(root.join("slides/01-alpha.md"), "# Alpha first")
			.unwrap();
		root
	}

	/// The card path segments of a router's [`RouteTree`], in child order.
	fn card_order(world: &mut World, router: Entity) -> Vec<String> {
		world
			.entity(router)
			.get::<RouteTree>()
			.unwrap()
			.children
			.iter()
			.filter(|child| child.node().is_some())
			.filter_map(|child| child.path.iter().last())
			.map(|seg| seg.name().to_string())
			.collect()
	}

	/// A live reload of a deck router preserves its [`CardDeck`] marker and keeps
	/// the cards in sorted order: the respawn replaces the route children, not the
	/// router, so the marker survives and the rebuilt tree is still ordered.
	#[beet_core::test]
	async fn reload_preserves_card_deck_marker_and_order() {
		let mut world = reload_world();
		let site_dir = deck_fixture();
		// a deck router marked for live reload: the CardDeck marker (declared in the
		// deck's markup spread); the package store on the root backs the `RoutesDir` scan
		// by ancestry.
		let router = world
			.spawn((
				FsStore::new(site_dir.clone()),
				Router,
				CardDeck,
				LiveReload::new(),
				children![RoutesDir::new(fwd_path!("slides"))],
			))
			.flush();
		// the RoutesDir scan is async, so settle it before reading the tree
		AsyncRunner::settle_async_tasks(&mut world).await;
		card_order(&mut world, router)
			.xpect_eq(vec!["01-alpha".to_string(), "02-beta".to_string()]);

		// a new card: its creation rescans the deck's dir.
		fs_ext::write(site_dir.join("slides/03-gamma.md"), "# Gamma").unwrap();
		let store = BlobStore::new(FsStore::new(site_dir.clone()));
		touch(
			&mut world,
			&store,
			"slides/03-gamma.md",
			BlobEventKind::Created,
		);
		react(&mut world).await;

		// the marker survived the route respawn ...
		world.entity(router).contains::<CardDeck>().xpect_true();
		// ... and the rebuilt tree still lists the cards in sorted order.
		card_order(&mut world, router).xpect_eq(vec![
			"01-alpha".to_string(),
			"02-beta".to_string(),
			"03-gamma".to_string(),
		]);
	}

	/// The live TUI stack: charcell pipeline + per-frame repaint + in-world nav.
	/// `RouterPlugin` brings the charcell/template/async plugins and the live
	/// reload observers; the page host + navigator need the realtime/nav plugins.
	fn tui_app() -> App {
		let mut app = App::new();
		app.add_plugins((
			MinimalPlugins,
			RouterPlugin,
			RealtimeParsePlugin,
			PageHostPlugin,
			NavigatorPlugin,
		));
		// the reload's render diagnostics paint the layout chrome (header/sidebar)
		// outside the request middleware that normally seeds it, so a bare live
		// render world must seed `PackageConfig` itself (see `site_layout`).
		app.init_resource::<PackageConfig>();
		app
	}

	/// Drive the app until the host frame contains `needle`, returning the frame.
	///
	/// The painted buffer is snapshotted between frames so the first match is
	/// caught before any later repaint can blank it.
	async fn drive_until(app: &mut App, host: Entity, needle: &str) -> String {
		let mut matched = None;
		drive_while(app, |app| {
			let frame = app
				.world()
				.get::<DoubleBuffer>(host)
				.unwrap()
				.current_buffer()
				.render_plain();
			matched = frame.contains(needle).then_some(frame);
			matched.is_some()
		})
		.await;
		matched
			.unwrap_or_else(|| panic!("host frame never contained '{needle}'"))
	}

	/// Drive the app frame by frame until `done` holds, answering whether it
	/// did.
	///
	/// Each frame updates the app, ticks the async runtime, then yields a slice of
	/// real time so the route scan + repaint's blocking store I/O can land.
	/// Rather than a fixed time budget (a busy shared task pool can stretch the
	/// async work arbitrarily), it gives up only once the runtime has gone idle
	/// for several frames with `done` still false, ie the work has landed and
	/// will never satisfy it.
	async fn drive_while(
		app: &mut App,
		mut done: impl FnMut(&App) -> bool,
	) -> bool {
		let mut idle_without_match = 0;
		for _ in 0..10_000 {
			app.update();
			AsyncRunner::tick(app.world()).await;
			time_ext::sleep_millis(1).await;
			if done(app) {
				return true;
			}
			idle_without_match =
				if app.world().resource::<AsyncSpawner>().in_flight() == 0 {
					idle_without_match + 1
				} else {
					0
				};
			if idle_without_match >= 16 {
				break;
			}
		}
		false
	}

	/// Editing a card repaints the live terminal: after the watched change
	/// respawns the routes, the in-world navigator re-fetches its current card and
	/// the page host paints the edited content, with the `CardDeck` marker intact.
	#[cfg(feature = "markdown")]
	#[beet_core::test]
	async fn tui_reload_repaints_current_card() {
		use bevy::math::UVec2;

		let mut app = tui_app();
		let site_dir = deck_fixture();
		// the package store on the router root backs the `RoutesDir` scan by ancestry.
		let router = app
			.world_mut()
			.spawn((
				FsStore::new(site_dir.clone()),
				Router,
				CardDeck,
				LiveReload::new(),
				children![RoutesDir::new(fwd_path!("slides"))],
			))
			.flush();
		// settle the async RoutesDir scan so the route tree exists before the
		// navigator resolves its initial page; otherwise the navigator's one-shot
		// initial load hits the not-yet-built tree, paints the error page, and never
		// retries (the TUI boot settles the same way before composing the host).
		AsyncRunner::settle_async_tasks(app.world_mut()).await;
		// the host with its in-world navigator co-located, opened on the first card,
		// as the TUI boot composes them.
		let host = app
			.world_mut()
			.spawn((
				PageHost::bundle(UVec2::new(40, 8)),
				Navigator::in_world(router, "/01-alpha"),
			))
			.id();
		drive_until(&mut app, host, "Alpha first").await;

		// edit the current card on disk, then drive the store-change reload.
		fs_ext::write(site_dir.join("slides/01-alpha.md"), "# Alpha edited")
			.unwrap();
		let store = BlobStore::new(FsStore::new(site_dir.clone()));
		touch(
			app.world_mut(),
			&store,
			"slides/01-alpha.md",
			BlobEventKind::Changed,
		);
		// the navigator re-fetches the current card and the host repaints it.
		drive_until(&mut app, host, "Alpha edited")
			.await
			.xnot()
			.xpect_contains("Alpha first");
		// the marker survived the respawn, so card nav still works.
		app.world()
			.entity(router)
			.contains::<CardDeck>()
			.xpect_true();
	}

	/// Card nav clamps at the first card and steps without skipping: prev on the
	/// opening card stays put (a deck does not wrap), next then advances to the
	/// second card, and prev returns to the first. Regression for prev stepping
	/// "past" the first card (onto the home or an error page) and a following next
	/// then skipping it.
	#[cfg(feature = "markdown")]
	#[beet_core::test]
	async fn card_nav_clamps_at_first_and_steps_without_skip() {
		use bevy::input::ButtonState;
		use bevy::input::keyboard::Key;
		use bevy::input::keyboard::KeyCode;
		use bevy::input::keyboard::KeyboardInput;
		use bevy::math::UVec2;

		let mut app = tui_app();
		let site_dir = deck_fixture();
		// the package store on the root backs the `RoutesDir` scan by ancestry.
		let router = app
			.world_mut()
			.spawn((
				FsStore::new(site_dir.clone()),
				Router,
				CardDeck,
				children![RoutesDir::new(fwd_path!("slides"))],
			))
			.flush();
		AsyncRunner::settle_async_tasks(app.world_mut()).await;
		let host = app
			.world_mut()
			.spawn((
				PageHost::bundle(UVec2::new(40, 8)),
				Navigator::in_world(router, "/01-alpha"),
			))
			.id();
		drive_until(&mut app, host, "Alpha first").await;

		// the card the navigator currently shows (its path segments joined).
		fn current_card(app: &App, host: Entity) -> String {
			app.world()
				.entity(host)
				.get::<Navigator>()
				.unwrap()
				.current_url()
				.path()
				.join("/")
		}
		// press an arrow (card_nav reads `key_code`), then drive until card_nav's
		// queued async navigation moves the navigator, or the runtime idles
		// without it moving, as a clamped step does.
		async fn press(app: &mut App, host: Entity, code: KeyCode) {
			let before = current_card(app, host);
			app.world_mut().write_message(KeyboardInput {
				key_code: code,
				logical_key: Key::ArrowLeft,
				state: ButtonState::Pressed,
				text: None,
				repeat: false,
				window: host,
			});
			drive_while(app, |app| current_card(app, host) != before).await;
		}

		// prev on the first card clamps: still Alpha, never the home or beta.
		press(&mut app, host, KeyCode::ArrowLeft).await;
		current_card(&app, host).xpect_eq("01-alpha");
		// next advances to the second card (not skipped).
		press(&mut app, host, KeyCode::ArrowRight).await;
		current_card(&app, host).xpect_eq("02-beta");
		// prev returns to the first card.
		press(&mut app, host, KeyCode::ArrowLeft).await;
		current_card(&app, host).xpect_eq("01-alpha");
	}
}
