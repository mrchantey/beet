//! Store changes over the channel: a server tells its clients its package
//! store changed, and a runtime reading the same files through a store with
//! no watch of its own hears them as its store's [`BlobEvent`]s.

use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
#[cfg(all(feature = "http", not(target_arch = "wasm32")))]
use beet_scene::prelude::*;

/// Watches the store beside it through a server's channel: a connection to
/// it ([`ClientIo::connect`]) whose every [`StoreChange`] becomes a
/// [`BlobEvent`] on that store, so what reads the store reacts as it does to
/// a file watcher's. How a browser runtime reading its package through an
/// [`HttpStore`] hears the server's edits, its package then reloading through
/// the usual two stages.
///
/// ```ignore
/// world.spawn((ClientIoWatch, package_store, ClientIo::connect(url)));
/// ```
#[derive(Debug, Default, Clone, Component)]
#[require(ClientIoConnection)]
pub struct ClientIoWatch;

impl ClientIoWatch {
	/// The attribute a page holding a runtime that watches its store carries
	/// on its root element from when its channel opens, so the page's own
	/// script leaves the reload to it ([`ClientIoScript`]), and reloads for a
	/// change the runtime could not have heard.
	pub const RUNTIME_ATTRIBUTE: &'static str = "data-beet-runtime";

	/// Watch `store` through the channel of the server at `origin`.
	pub fn new(store: BlobStore, origin: &Url) -> impl Bundle {
		(Self, store, ClientIo::connect(ClientIo::url(origin)))
	}

	/// Watch `store` through the channel of the server the page this process
	/// runs in was served by, the page marked as holding a runtime
	/// ([`Self::RUNTIME_ATTRIBUTE`]) once it opens.
	///
	/// ## Errors
	/// Errors when the process runs in no page.
	#[cfg(target_arch = "wasm32")]
	pub fn page(store: BlobStore) -> Result<impl Bundle> {
		let origin = Url::parse(document_ext::origin()?)?;
		(
			Self::new(store, &origin),
			OnSpawn::observe(
				|_: On<beet_net::sockets::SocketReady>| -> Result {
					document_ext::set_root_attribute(
						Self::RUNTIME_ATTRIBUTE,
						"",
					)
				},
			),
		)
			.xok()
	}
}

/// Observer: a [`StoreChange`] arriving on a [`ClientIoWatch`]'s connection
/// is a [`BlobEvent`] on the store it watches.
pub(crate) fn feed_watched_stores(
	ev: On<StoreChange>,
	watches: Query<&BlobStore, With<ClientIoWatch>>,
	mut commands: Commands,
) {
	if let Ok(store) = watches.get(ev.target()) {
		commands.trigger(ev.event().clone().into_event(store.clone()));
	}
}

#[cfg(all(feature = "http", not(target_arch = "wasm32")))]
/// The package store's changes not yet sent to the server's clients, held
/// until its packages have caught up with them.
#[derive(Debug, Default, Resource)]
pub(crate) struct UnsentStoreChanges(pub(crate) Vec<StoreChange>);

#[cfg(all(feature = "http", not(target_arch = "wasm32")))]
/// Observer: every change to the package store is held for every client of
/// every [`ClientIo`], its path within the package store, so a client reading
/// the same files through a store of its own hears it, its compiled form's
/// records among them ([`send_store_changes`]).
pub(crate) fn broadcast_store_changes(
	ev: On<BlobEvent>,
	stores: Query<&BlobStore, With<PackageStore>>,
	channels: Query<(), With<ClientIo>>,
	mut unsent: ResMut<UnsentStoreChanges>,
) {
	if channels.is_empty() {
		return;
	}
	for store in stores.iter().filter(|store| store.did_change(ev.event())) {
		let Some(path) = ev
			.root_relative_path()
			.as_str()
			.strip_prefix(store.subfolder().as_str())
			.map(|path| path.trim_start_matches('/'))
			.and_then(|path| FwdPath::new(path).ok())
		else {
			continue;
		};
		unsent.0.push(StoreChange {
			path,
			kind: ev.kind,
		});
	}
}

#[cfg(all(feature = "http", not(target_arch = "wasm32")))]
/// System: send the held store changes to every client of every
/// [`ClientIo`] once every package has caught up with them
/// ([`PackageWatchPlugin::is_settled`]), so a client's next request, a page
/// reloading or a runtime reading the compiled form, is answered from what
/// the change made.
pub(crate) fn send_store_changes(world: &mut World) -> Result {
	if !PackageWatchPlugin::is_settled(world) {
		return Ok(());
	}
	let unsent =
		core::mem::take(&mut world.resource_mut::<UnsentStoreChanges>().0);
	let channels =
		world.with_state::<Query<Entity, With<ClientIo>>, _>(|query| {
			query.iter().collect::<Vec<_>>()
		});
	for change in unsent {
		let message = ClientIoBroadcast::new(&change)?;
		for channel in &channels {
			world.entity_mut(*channel).trigger_target(message.clone());
		}
	}
	Ok(())
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;
	#[cfg(all(feature = "http", not(target_arch = "wasm32")))]
	use beet_net::sockets::*;
	// explicit: `sockets::Message` must win over bevy's `Message` trait
	#[cfg(all(feature = "http", not(target_arch = "wasm32")))]
	use beet_net::sockets::Message;

	/// A change to the package store reaches every client as a store change
	/// within it once the packages have caught up, and a store that is not
	/// the package store's reaches none.
	#[cfg(all(feature = "http", not(target_arch = "wasm32")))]
	#[beet_core::test]
	fn broadcasts_package_store_changes() {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let base = BlobStore::temp();
		world.spawn((PackageStore, base.with_subfolder(fwd_path!("site"))));
		let channel = world.spawn(ClientIo).id();
		let sent = Store::<Vec<Message>>::default();
		let captor = sent.clone();
		world.spawn(ChildOf(channel)).observe_any(
			move |ev: On<MessageSend>| captor.push(ev.event().inner().clone()),
		);
		world.trigger(BlobEvent::new(
			base.clone(),
			fwd_path!("site/routes/index.md"),
			BlobEventKind::Changed,
		));
		world.trigger(BlobEvent::new(
			BlobStore::temp(),
			fwd_path!("site/routes/index.md"),
			BlobEventKind::Changed,
		));
		world.flush();
		sent.get().xpect_empty();
		world.update_local();
		let sent = sent.get();
		let [Message::Text(text)] = sent.as_slice() else {
			panic!("one message, got {sent:?}");
		};
		let union =
			OpenUnion::try_from(Value::parse_json(text).unwrap()).unwrap();
		union.r#type().xpect_eq(StoreChange::DEF);
		union
			.fields()
			.get("path")
			.unwrap()
			.as_str()
			.unwrap()
			.xpect_eq("routes/index.md");
	}

	/// A package of `documents` served from memory over a free port, its
	/// entry `main.bsx` serving `/package` and the channel, as a launch
	/// serves it: answers the origin and the store, which emits each write.
	#[cfg(all(feature = "compile", not(target_arch = "wasm32")))]
	async fn serve_package(documents: &[(&str, &str)]) -> (Url, BlobStore) {
		let port = HttpServer::free_port().unwrap();
		let memory = InMemoryBlobStore::new();
		let source = BlobStore::new(memory.clone());
		let main = format!(
			r#"<CallOnReady {{HttpServer{{port:{port}, canonical:false}}}}><Router><Route path="package" {{ServePackage}}/><ClientIoRoute/><Instance document="./Card"/><Instance document="./Other"/></Router></CallOnReady>"#
		);
		for (path, text) in documents
			.iter()
			.copied()
			.chain([("main.bsx", main.as_str())])
		{
			source
				.insert(&FwdPath::new(path).unwrap(), text.to_string())
				.await
				.unwrap();
		}
		let served = source.clone();
		std::thread::spawn(move || {
			let mut app = App::new();
			app.add_plugins((
				WakeRunnerPlugin::minimal(),
				ServerPlugin,
				RouterPlugin,
			));
			app.world_mut().spawn(memory);
			app.world_mut().run_async_local(async move |world| {
				entry_build::load_entry(
					&world,
					&ResolvedEntry::source(served, fwd_path!("main.bsx")),
					BlobCache::new(BlobStore::temp()),
					PackageStore,
				)
				.await
				.map(|_| ())
			});
			app.run();
		});
		let origin = Url::parse(format!("http://127.0.0.1:{port}")).unwrap();
		for _ in 0..100 {
			let served =
				Request::get(origin.clone().push("package").push("main.bsx"))
					.send()
					.await
					.is_ok_and(|response| response.status().is_success());
			if served {
				break;
			}
			time_ext::sleep_millis(100).await;
		}
		(origin, source)
	}

	/// The documents [`serve_package`]'s entry uses.
	#[cfg(all(feature = "compile", not(target_arch = "wasm32")))]
	const CARDS: &[(&str, &str)] =
		&[("Card.bsx", "<i>first</i>"), ("Other.bsx", "<b>other</b>")];

	/// A runtime reading its package over http, watching it through the
	/// channel of the server serving it, reloads the instance of a document the
	/// server's edit changed, nothing else reloading and nothing fetched
	/// again by hand: one store change reaching a runtime in another world.
	#[cfg(all(feature = "compile", not(target_arch = "wasm32")))]
	#[beet_core::test(timeout_ms = 60_000)]
	async fn a_runtime_over_http_follows_its_server() {
		use beet_scene::prelude::*;
		let (origin, source) = serve_package(CARDS).await;
		let package =
			BlobStore::new(HttpStore::new(origin.clone().push("package")));
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let resolved =
			ResolvedEntry::source(package.clone(), fwd_path!("main.bsx"));
		let root = world
			.run_async_local_then(async move |world| {
				entry_build::load_entry(
					&world,
					&resolved,
					BlobCache::new(BlobStore::temp()),
					Inert,
				)
				.await
			})
			.await
			.unwrap();
		world.spawn(ClientIoWatch::new(package, &origin));
		let built = |world: &mut World, path: &str| {
			world
				.query_once::<&Activation>()
				.into_iter()
				.find(|activation| activation.path.as_str() == path)
				.map(|activation| activation.root)
				.unwrap()
		};
		let other = built(&mut world, "Other.bsx");
		let text = |world: &mut World| {
			world
				.query_once::<&Value>()
				.into_iter()
				.filter_map(|value| value.as_str().ok().map(str::to_string))
				.collect::<Vec<_>>()
		};
		text(&mut world).contains(&"first".to_string()).xpect_true();
		// the channel joined, then the server's edit
		for _ in 0..20 {
			world.update_local();
			AsyncRunner::tick(&world).await;
			time_ext::sleep_millis(50).await;
		}
		source
			.insert(&fwd_path!("Card.bsx"), "<i>second</i>")
			.await
			.unwrap();
		let mut reloaded = false;
		for _ in 0..200 {
			world.update_local();
			AsyncRunner::tick(&world).await;
			if text(&mut world).contains(&"second".to_string()) {
				reloaded = true;
				break;
			}
			time_ext::sleep_millis(50).await;
		}
		reloaded.xpect_true();
		built(&mut world, "Other.bsx").xpect_eq(other);
		world.get_entity(root).is_ok().xpect_true();
	}

	/// A browser's edits: a runtime reading a served package through a replica
	/// of it writes an edit's patches into the replica's local half, beside the
	/// scene they resolve to and the package record, reading only the
	/// records the edit touches from the server, never walking the package,
	/// and a fresh replica over the same halves reads the edit back laid over
	/// the published package, which the server holds as it was.
	#[cfg(all(feature = "compile", not(target_arch = "wasm32")))]
	#[beet_core::test(timeout_ms = 60_000)]
	async fn an_edit_through_a_served_replica_reads_back() {
		use beet_scene::prelude::*;
		let (origin, _) = serve_package(CARDS).await;
		let counting =
			CountingBlobStore::new(HttpStore::new(origin.push("package")));
		let upstream = BlobStore::new(counting.clone());
		let local = BlobStore::temp();
		let replica = || {
			BlobStore::new(StoreReplica::new(local.clone(), upstream.clone()))
		};
		let world = (AsyncPlugin, RouterPlugin).into_world();
		let body = DocParsers::of(&world)
			.body(&MediaBytes::new_bsx("<i>edited</i>"))
			.unwrap();
		let card = DocPath::from(fwd_path!("Card.bsx"));
		let linked = entry_build::open_compiled(
			&replica(),
			&fwd_path!("main.bsx"),
			BlobCache::new(BlobStore::temp()),
		)
		.await
		.unwrap()
		.expect("the served package holds its compiled form");
		let original = linked.package().scene(&card).unwrap().1;
		// a walk of the package is a listing, and an edit lists only the
		// branch's patches and reads only the records it touches, so fewer
		// objects than the package holds
		let objects = upstream.list().await.unwrap().len();
		let listings = |counting: &CountingBlobStore| {
			[BlobOp::List, BlobOp::ListFolder, BlobOp::ListStats]
				.map(|op| counting.calls(op))
				.into_iter()
				.sum::<usize>()
		};
		let (listed, read) = (listings(&counting), counting.calls(BlobOp::Get));
		let edited = linked
			.write_patches(
				&DocParsers::of(&world),
				&fwd_path!("Card.bsx"),
				&body,
			)
			.await
			.unwrap();
		listings(&counting).xpect_eq(listed + 1);
		(counting.calls(BlobOp::Get) - read < objects).xpect_true();
		// the edit's cost is its own scene's, whatever the package weighs:
		// its patch, and the scene record it resolves to and its blob,
		// beside the repo's bookkeeping
		let written = local.list().await.unwrap();
		let count = |part: &str| {
			written
				.iter()
				.filter(|key| key.as_str().contains(part))
				.count()
		};
		count("/records/org.beet.patch/").xpect_eq(1);
		count("/records/org.beet.scene/").xpect_eq(1);
		count("/blobs/").xpect_eq(1);
		edited.xpect_not_eq(original.clone());
		entry_build::open_compiled(
			&replica(),
			&fwd_path!("main.bsx"),
			BlobCache::new(BlobStore::temp()),
		)
		.await
		.unwrap()
		.unwrap()
		.package()
		.scene(&card)
		.unwrap()
		.1
		.xpect_eq(edited);
		entry_build::open_compiled(
			&upstream,
			&fwd_path!("main.bsx"),
			BlobCache::new(BlobStore::temp()),
		)
		.await
		.unwrap()
		.unwrap()
		.package()
		.scene(&card)
		.unwrap()
		.1
		.xpect_eq(original);
	}

	/// A store change arriving on a watch is a blob event on the store it
	/// watches.
	#[beet_core::test]
	fn a_watch_feeds_its_store() {
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		let store = BlobStore::temp();
		let seen = Store::<Vec<FwdPath>>::default();
		let captor = seen.clone();
		let watched = store.clone();
		world.add_observer(move |ev: On<BlobEvent>| {
			if watched.did_change(ev.event()) {
				captor.push(ev.path.clone());
			}
		});
		let watch = world.spawn((ClientIoWatch, store)).id();
		world.entity_mut(watch).trigger_target(StoreChange {
			path: fwd_path!("main.bsx"),
			kind: BlobEventKind::Changed,
		});
		world.flush();
		seen.get().xpect_eq(vec![fwd_path!("main.bsx")]);
	}
}
