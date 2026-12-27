//! [`ServedRuntime`]: a package's runtime as its users' devices reach it.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_scene::prelude::*;
use bevy::tasks::futures_lite;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::atomic::Ordering;

/// A package's runtime served over http in a thread of its own, its tables,
/// its users' records among them, in SQLite files beneath a directory: for a
/// suite over a package keeping its users' records (`kept="runtime"`).
pub struct ServedRuntime {
	/// Its records service, which an account's PDS proxies a call to.
	pub service: SmolStr,
	/// Where it is served.
	pub url: String,
	/// The world serving it.
	pub world: AsyncWorld,
	/// The router serving it, the one its `HttpServer` holds where the entry
	/// has commands of its own, else the entry's.
	pub router: AsyncEntity,
	/// The entry's outermost router, whose url space its operator's verbs are
	/// in.
	pub entry: AsyncEntity,
	/// Whether it answers nobody.
	down: Arc<AtomicBool>,
}

impl ServedRuntime {
	/// One of the package `document` declares, `main.bsx` beside whatever else
	/// is in `store`, keeping its tables in `dir`, its callers' dids resolved by
	/// `resolver`.
	pub async fn spawn(
		document: String,
		store: &BlobStore,
		dir: &TempDir,
		resolver: DidResolver,
	) -> Self {
		Self::spawn_kept(document, store, dir, resolver, None).await
	}

	/// [`spawn`](Self::spawn), its tables kept in `bucket` too where one is
	/// given, in place of any the document names ([`RollupTo`]).
	pub async fn spawn_kept(
		document: String,
		store: &BlobStore,
		dir: &TempDir,
		resolver: DidResolver,
		bucket: Option<BlobStore>,
	) -> Self {
		Self::spawn_with(document, store, dir, resolver, bucket, |_| {}).await
	}

	/// [`spawn_kept`](Self::spawn_kept), its `App` given what the package
	/// names besides, ie a downstream's own plugin, before it loads.
	pub async fn spawn_with(
		document: String,
		store: &BlobStore,
		dir: &TempDir,
		resolver: DidResolver,
		bucket: Option<BlobStore>,
		setup: impl 'static + Send + FnOnce(&mut App),
	) -> Self {
		store
			.insert(&fwd_path!("main.bsx"), document)
			.await
			.unwrap();
		// awaited, since every test of the suite shares this thread
		let (loaded, load) = OnceValue::oneshot();
		let (store, tables) = (store.clone(), dir.path().clone());
		std::thread::spawn(move || {
			let mut app = App::new();
			app.add_plugins((WakeRunnerPlugin::minimal(), RouterPlugin));
			setup(&mut app);
			if let Some(bucket) = bucket.clone() {
				// a deploy's own is no store on this machine
				app.world_mut().add_observer(
					move |ev: On<Insert<RollupTo>>,
					      kept: Query<&RollupTo>,
					      mut commands: Commands|
					      -> Result {
						commands
							.entity(kept.get(ev.entity)?.0)
							.insert(bucket.clone());
						OK
					},
				);
			}
			let entry = futures_lite::future::block_on(async {
				let source =
					ResolvedEntry::source(store, fwd_path!("main.bsx"));
				let world = app.world_mut();
				let entry =
					entry_build::load_entry_owned(world, source).await.unwrap();
				AsyncRunner::settle_async_tasks(world).await;
				entry
			});
			let world = app.world_mut();
			// the outermost url space, beneath a server where the entry is one
			let verbs = world
				.with_state::<(Query<Entity, With<Router>>, Query<&ChildOf>), _>(
					|(routers, parents)| {
						routers.iter().find(|router| {
							let mut above = parents.iter_ancestors(*router);
							above.all(|entity| !routers.contains(entity))
						})
					},
				)
				.expect("the document holds no router");
			let router = world
				.query_filtered::<&Children, With<HttpServer>>()
				.iter(world)
				.flatten()
				.copied()
				.find(|child| world.entity(*child).contains::<Router>())
				.unwrap_or(verbs);
			let declared = world
				.query_filtered::<Entity, With<DurableObjectStore>>()
				.single(world)
				.unwrap();
			world
				.entity_mut(declared)
				.insert(DurableObjectStore::new("TABLES").with_dir(tables));
			if bucket.is_some()
				&& !world.entity(declared).contains::<RollupTo>()
			{
				let bucket = world.spawn_empty().id();
				world.entity_mut(declared).insert(RollupTo(bucket));
			}
			world.insert_resource(resolver);
			world
				.entity_mut(entry)
				.insert(SecretStore::new(MemorySecretStore::default()));
			world.flush();
			let async_world = world.resource::<AsyncWorld>().clone();
			loaded.signal((async_world, router, verbs));
			app.run();
		});
		let (world, router, entry) =
			load.answer().await.expect("the document did not load");
		let served = world.entity(router);
		let down = Arc::new(AtomicBool::new(false));
		let is_down = down.clone();
		let url = HttpServer::spawn_test(exchange_ext::handler_async(
			move |request: Request| {
				let served = served.clone();
				let is_down = is_down.load(Ordering::SeqCst);
				async move {
					match is_down {
						true => StatusCode::SERVICE_UNAVAILABLE.into_response(),
						false => served.exchange(request).await,
					}
				}
			},
		))
		.await
		// the name Bluesky's PDS asks this machine by without tls
		.replace("127.0.0.1", "localhost");
		let homepage = Url::parse(&url).unwrap();
		let service = RecordsClient::service(homepage.authority().unwrap());
		world
			.with(move |world: &mut World| {
				world.resource_mut::<RuntimeConfig>().homepage = Some(homepage);
			})
			.await;
		Self {
			service,
			url,
			router: world.entity(router),
			entry: world.entity(entry),
			world,
			down,
		}
	}

	/// The partition of `account`, as the runtime itself has it.
	pub async fn partition(&self, account: &Did) -> TableStore {
		Self::partition_of(&self.router, account).await
	}

	/// The partition of `account`, as the package `entity` belongs to has it.
	pub async fn partition_of(
		entity: &AsyncEntity,
		account: &Did,
	) -> TableStore {
		let package = PackageCollections::of(entity).await.unwrap();
		RuntimeTableStore::resolve(entity)
			.await
			.unwrap()
			.partition(
				RuntimeTableStore::partition_id(account, &package.package)
					.unwrap(),
			)
			.unwrap()
	}

	/// Resolves once everything it holds of `account`, and of whom it keeps
	/// records for, is in its bucket.
	pub async fn kept(&self, account: &Did) {
		self.partition(account).await.kept().await.unwrap();
		PackageTableStore::resolve(&self.router)
			.await
			.unwrap()
			.kept()
			.await
			.unwrap();
	}

	/// The answer of one of the verbs of whoever runs this, a route of the
	/// entry's own url space that no page reaches.
	pub async fn verb(&self, verb: &str, params: &[(&str, &str)]) -> Value {
		Self::verb_of(&self.entry, verb, params).await
	}

	/// [`verb`](Self::verb) of an operator's own runtime over the package,
	/// `entry` its outermost router.
	pub async fn verb_of(
		entry: &AsyncEntity,
		verb: &str,
		params: &[(&str, &str)],
	) -> Value {
		let mut request = Request::post(verb);
		for (name, value) in params {
			request = request.with_param(*name, *value);
		}
		entry
			.exchange(request)
			.await
			.into_result()
			.await
			.unwrap()
			.json()
			.await
			.unwrap()
	}

	/// Whether it answers nobody from here, as one out of reach.
	pub fn set_down(&self, is_down: bool) {
		self.down.store(is_down, Ordering::SeqCst);
	}

	/// Run what is due by the clock, as one whose own server listens does.
	pub async fn listen(&self) {
		self.world
			.with(|world: &mut World| {
				let addr = std::net::SocketAddr::from(([127, 0, 0, 1], 0));
				world.spawn(Listening(addr.into()));
			})
			.await;
	}

	/// End it, what it keeps staying.
	pub async fn stop(self) {
		self.world
			.with(|world: &mut World| {
				world.write_message(AppExit::Success);
			})
			.await;
	}
}
