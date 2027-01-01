//! [`CopyServer`]: the packages a runtime offers, each copy somebody makes of
//! one served beside it.
use crate::prelude::*;
use beet_action::prelude::*;
use beet_core::exports::async_channel;
use beet_core::exports::futures_lite;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_scene::prelude::*;

/// Serves each copy somebody made of a package this one offers, its
/// `starters`, each a package of its own in a folder beneath it:
///
/// ```bsx
/// <Collection name="org.beet.core.packageCopy" owner="package" key="tid"
/// 	read="signed-in" create="signed-in" delete="author"/>
/// <CallOnReady {(HttpServer, CopyServer{starters:["shared-list"]})}>..</CallOnReady>
/// ```
///
/// A copy is a record ([`PackageCopy`]), so a page makes one with
/// `target.create_record('org.beet.core.packageCopy', {starter: 'shared-list'})`
/// and it is served from then on, across restarts, its address written into
/// its record as it is first reached. One whose record is removed stops.
///
/// ## What a copy is
/// The starter as it stands compiled into its owner's own space, launched a
/// second time in this process: a world, a thread and a port of its own, the
/// same binary's `App` ([`LaunchApp`]). So nothing of the runtime offering it,
/// nor of another copy, is in it:
/// - its `admin` is whoever made it, and its members are who they let in;
/// - its rows are in databases of its own, `.records/copies/<owner>/<key>`
///   beside the entry offering it;
/// - its origin is its own, and with it who is signed in there.
///
/// A copy runs the starter alone, never a program its owner wrote: worlds of
/// one process are no wall between programs that don't trust each other.
///
/// ## What it takes
/// A runtime launched from its source directory, which the starters are
/// compiled from, and a starter whose package tables are a
/// `<DurableObjectStore {PackageTableStore}/>`. Its server starts with
/// [`HttpServer`], listening where it does.
#[derive(Debug, Clone, PartialEq, Component, Reflect)]
#[reflect(Component, Default)]
#[component(on_add = hook_ext::component_hook(CopyServer::add_facet))]
pub struct CopyServer {
	/// The folder of each package offered, by which a copy names it,
	/// ie `shared-list`, beneath the entry's own.
	pub starters: Vec<FwdPath>,
	/// The first port a copy is served at, each taking the next free.
	pub port: u16,
}

impl Default for CopyServer {
	fn default() -> Self {
		Self {
			starters: Vec::new(),
			port: Self::PORT,
		}
	}
}

impl CopyServer {
	/// The first port where none is written.
	pub const PORT: u16 = 8400;
	/// Where each owner's compiled copies are, a folder each, beside the
	/// entry's own compiled form.
	const REPOS: FwdPath = fwd_path!(".beet/copies");
	/// Where each copy's rows are, beneath its owner's folder, so a key made
	/// again by somebody else opens nothing of its first owner's.
	const TABLES: FwdPath = fwd_path!(".records/copies");

	fn add_facet(&self) -> impl FnOnce(&mut EntityCommands) + use<> {
		let copies = self.clone();
		move |entity: &mut EntityCommands| {
			RunningSet::<Request, Response>::add(
				entity,
				"copies",
				|request: &Request| BootParams::selects(request, "http", true),
				move |entity, _request, shutdown| {
					let copies = copies.clone();
					Box::pin(async move {
						let serving = async {
							CopyHost::new(entity, copies).await?.serve().await
						};
						futures_lite::future::or(serving, async {
							shutdown.wait().await;
							OK
						})
						.await
					})
				},
			);
		}
	}

	/// The folder of the starter a copy names.
	fn starter(&self, name: &str) -> Result<&FwdPath> {
		self.starters
			.iter()
			.find(|starter| starter.as_str() == name)
			.ok_or_else(|| {
				bevyhow!(
					"`{name}` is no starter offered here: {}",
					self.starters
						.iter()
						.map(|starter| format!("`{starter}`"))
						.collect::<Vec<_>>()
						.join(", ")
				)
			})
	}
}

/// The copies being served, for as long as it is held.
struct CopyHost {
	entity: AsyncEntity,
	copies: CopyServer,
	/// Reads each copy's record and writes its address.
	writer: RecordWriter,
	/// Told as a copy is made or removed.
	changed: async_channel::Receiver<()>,
	/// The source directory, and the entry in it.
	source: BlobStore,
	entry: FwdPath,
	app: LaunchApp,
	/// Each served by its record's key, stopped as it drops.
	serving: HashMap<Rkey, RunningCopy>,
}

/// A copy being served, its thread ending as this drops.
struct RunningCopy {
	port: u16,
	_stop: async_channel::Sender<()>,
}

impl CopyHost {
	/// ## Errors
	/// Errors where the package declares no collection of copies or no tables
	/// to keep it in, or was launched from no source directory, and in a
	/// binary that builds no second `App`.
	async fn new(entity: AsyncEntity, copies: CopyServer) -> Result<Self> {
		let (told, changed) = async_channel::bounded(1);
		let (tables, compile, app) = entity
			.with_state::<(
				PackageTableStoreQuery,
				AncestorQuery<&SourceCompile>,
				Option<Res<LaunchApp>>,
			), _>(|entity, (tables, compiles, app)| -> Result<_> {
				(
					tables.declaration(entity)?,
					compiles.get(entity).cloned().map_err(|_| {
						bevyhow!(
							"a `<CopyServer/>` compiles what it offers, so its \
							 runtime is launched from a source directory, never \
							 a compiled package"
						)
					})?,
					app.map(|app| app.clone()).ok_or_else(|| {
						bevyhow!(
							"this binary builds no second `App` to serve a copy \
							 by: insert `LaunchApp` where it builds its own"
						)
					})?,
				)
					.xok()
			})
			.await??;
		let tables = entity.world().entity(tables);
		tables
			.with(move |mut tables| {
				tables.observe_any(move |ev: On<CollectionChange>| {
					if ev.event().collection == PackageCopy::COLLECTION {
						// one waiting is told of this too
						told.try_send(()).ok();
					}
				});
			})
			.await?;
		let decl = PackageCollections::of(&entity)
			.await?
			.collections
			.get(&PackageCopy::COLLECTION)
			.cloned()
			.ok_or_else(|| {
				bevyhow!(
					"a `<CopyServer/>` serves the records of \
					 `<Collection name=\"{}\" owner=\"package\"/>`, which the \
					 package doesn't declare",
					PackageCopy::COLLECTION
				)
			})?;
		let store = tables.get(|store: &TableStore| store.clone()).await?;
		Self {
			writer: RecordWriter::new(store, decl, Caller::Package),
			source: compile.source,
			entry: compile.entry,
			serving: default(),
			entity,
			copies,
			changed,
			app,
		}
		.xok()
	}

	/// Serve every copy there is and each made since, for as long as it is
	/// awaited.
	async fn serve(mut self) -> Result {
		// what was recorded before this launch was written by an earlier one,
		// and by nobody but whoever made the record since
		let mut is_first = true;
		loop {
			let records = self.writer.list().await?;
			self.serving
				.retain(|key, _| records.iter().any(|copy| copy.key == *key));
			for copy in records {
				if self.serving.contains_key(&copy.key) {
					continue;
				}
				let key = copy.key.clone();
				// one that fails leaves the others served
				if let Err(err) = self.launch(copy, is_first).await {
					self.entity
						.world()
						.handle_command_error::<Self>(bevyhow!(
							"the copy `{key}` is not served: {err}"
						))
						.await;
				}
			}
			is_first = false;
			self.changed.recv().await?;
		}
	}

	/// Serve the copy `copy` is the record of, and say there where: at the
	/// address it holds already where that `is_kept`.
	async fn launch(&mut self, copy: StoredRecord, is_kept: bool) -> Result {
		let Some(owner) = copy.author.clone() else {
			bevybail!("nobody made it, so it would belong to nobody");
		};
		let recorded = copy
			.value
			.get("address")
			.and_then(|address| address.as_str().ok())
			.and_then(|address| Url::parse(address).ok());
		let host = self
			.entity
			.get(|server: &HttpServer| server.host)
			.await
			.unwrap_or([127, 0, 0, 1]);
		let port = self.port(host, recorded.as_ref().filter(|_| is_kept))?;
		let folder = EmulatorPds::name_of(&owner);
		let package =
			self.compile(owner, copy.value["starter"].as_str()?).await?;
		let homepage = self.homepage(port).await?;
		let tables = Self::local(
			&self.source,
			&self.entry,
			&CopyServer::TABLES
				.join_segment(&folder)
				.join_segment(&EmulatorPds::name_of(&copy.key)),
		)?;
		let (stop, stopped) = async_channel::bounded(1);
		let (listens, listening) = async_channel::bounded(1);
		let launch = CopyLaunch {
			resolved: ResolvedEntry::package(&package)?,
			homepage: homepage.clone(),
			tables,
			port,
			host,
			listens,
			stopped,
		};
		let app = self.app.clone();
		std::thread::Builder::new()
			.name(format!("copy {}", copy.key))
			.spawn(move || {
				app.build().add_plugins(launch).run();
			})?;
		// its thread ending is the other way this resolves
		listening
			.recv()
			.await
			.map_err(|_| bevyhow!("its launch ended, saying why in the log"))?;
		if recorded.as_ref() != Some(&homepage) {
			let address = value!({ "address": (homepage.to_string()) });
			self.writer
				.apply(&copy.key, vec![RecordOp::Set { value: address }], None)
				.await?;
		}
		info!("a copy of `{}` is served at {homepage}", package.name);
		self.serving
			.insert(copy.key, RunningCopy { port, _stop: stop });
		OK
	}

	/// The port of the address `recorded`, else the first at `host` nothing
	/// listens at.
	fn port(&self, host: [u8; 4], recorded: Option<&Url>) -> Result<u16> {
		let first = self.copies.port;
		let is_free =
			|port: &u16| self.serving.values().all(|copy| copy.port != *port);
		recorded
			.and_then(|url| url.port())
			.filter(|port| *port >= first && is_free(port))
			.or_else(|| {
				(first..).filter(is_free).find(|port| {
					std::net::TcpListener::bind((
						std::net::Ipv4Addr::from(host),
						*port,
					))
					.is_ok()
				})
			})
			.ok_or_else(|| bevyhow!("no port from {first} up is free"))
	}

	/// The starter `name` compiled as a package of `owner`'s, unchanged where
	/// it already is.
	async fn compile(&self, owner: Did, name: &str) -> Result<PackageUri> {
		let folder = Self::beside(&self.entry, self.copies.starter(name)?);
		let repos = Self::local(
			&self.source,
			&self.entry,
			&CopyServer::REPOS.join_segment(&EmulatorPds::name_of(&owner)),
		)?;
		let store = StoreUri::parse(&format!("fs:{repos}"))?;
		let pds = EmulatorPds::new(owner.clone(), BlobStore::from_uri(&store)?)
			.locked()
			.await?
			.xmap(Pds::new);
		let compiler = self
			.entity
			.world()
			.with(move |world: &mut World| {
				PackageCompiler::of_world(world, pds)
			})
			.await;
		let entry = compiler.entry_of(&self.source, &folder).await?;
		let report = compiler.compile(&self.source, &entry).await?;
		PackageUri {
			did: owner,
			space: Some(SpaceRef::PACKAGE),
			name: report.package.name,
			variant: PackageVariant::Branch(BranchName::MAIN),
			pds: Some(Box::new(store)),
		}
		.xok()
	}

	/// The origin of the copy at `port`, on the host this runtime is reached
	/// by.
	async fn homepage(&self, port: u16) -> Result<Url> {
		let host = self
			.entity
			.world()
			.with(|world: &mut World| {
				world
					.get_resource::<RuntimeConfig>()
					.and_then(|config| config.homepage.as_ref())
					.and_then(|homepage| homepage.host().map(SmolStr::from))
			})
			.await
			.unwrap_or_else(|| "127.0.0.1".into());
		Url::parse(&format!("http://{host}:{port}"))
	}

	/// `path` beside the entry at `entry`.
	fn beside(entry: &FwdPath, path: &FwdPath) -> FwdPath {
		match entry.parent() {
			Some(folder) => folder.join(path),
			None => path.clone(),
		}
	}

	/// `path` beside the entry on this machine's disk.
	fn local(
		source: &BlobStore,
		entry: &FwdPath,
		path: &FwdPath,
	) -> Result<AbsPath> {
		source
			.local_path(&Self::beside(entry, path))
			.ok_or_else(|| {
				bevyhow!(
					"a copy is kept in the folder of the entry offering it, and \
				 this one is on no disk"
				)
			})
	}
}

/// Drives an `App` as the launch of one copy: loads it held, gives it what is
/// its own, then starts its server alone, whatever this process was launched
/// with.
#[derive(Clone)]
struct CopyLaunch {
	resolved: ResolvedEntry,
	/// Its origin.
	homepage: Url,
	/// Where its databases are.
	tables: AbsPath,
	port: u16,
	host: [u8; 4],
	/// Told once it listens.
	listens: async_channel::Sender<()>,
	/// Closed once it is to end.
	stopped: async_channel::Receiver<()>,
}

impl Plugin for CopyLaunch {
	fn build(&self, app: &mut App) {
		let launch = self.clone();
		let listens = self.listens.clone();
		app.add_observer(move |_: On<Insert<Listening>>| {
			listens.try_send(()).ok();
		})
		.add_systems(Startup, move |world: &mut World| {
			let launch = launch.clone();
			let stopped = launch.stopped.clone();
			world.run_async_local(async move |world: AsyncWorld| {
				stopped.recv().await.ok();
				world.write_message(AppExit::Success).await;
			});
			world.run_async_local(async move |world: AsyncWorld| {
				if let Err(err) = launch.run(&world).await {
					error!("{err}");
					world.write_message(AppExit::error()).await;
				}
			});
		});
	}
}

impl CopyLaunch {
	async fn run(self, world: &AsyncWorld) -> Result {
		let root = entry_build::load_entry(
			world,
			&self.resolved,
			BlobCache::local(),
			(Inert, PackageStore),
		)
		.await?;
		TemplatePending::settle(world).await;
		let request = Request::get("")
			.with_param("server", "http")
			.with_param("port", &self.port.to_string())
			.with_param(
				"host",
				&self.host.map(|part| part.to_string()).join("."),
			);
		let server = world
			.with(move |world: &mut World| self.prepare(world, root))
			.await?;
		CallOnReady::call(world.entity(server), request).await
	}

	/// Give the loaded copy its origin and its databases, no longer held,
	/// answering its server.
	fn prepare(self, world: &mut World, root: Entity) -> Result<Entity> {
		// held only as it loads, so its server starts by the call alone
		world.entity_mut(root).remove::<Inert>();
		world.resource_mut::<RuntimeConfig>().homepage = Some(self.homepage);
		let tables =
			world.with_state::<PackageTableStoreQuery, _>(|tables| {
				tables.declaration(root)
			})?;
		let Some(store) = world.get::<DurableObjectStore>(tables).cloned()
		else {
			bevybail!(
				"a starter keeps its rows in a `<DurableObjectStore \
				 {{PackageTableStore}}/>`, which each copy is given its own of"
			);
		};
		world.entity_mut(tables).insert(store.with_dir(self.tables));
		let server = world
			.with_state::<(
				Query<&Children>,
				Query<(), (With<HttpServer>, With<CallOnReady>)>,
			), _>(|(children, servers)| {
				children
					.iter_descendants(root)
					.find(|entity| servers.contains(*entity))
			})
			.ok_or_else(|| {
				bevyhow!(
					"a starter declares the server it is reached by, \
					 `<CallOnReady {{HttpServer}}>`"
				)
			})?;
		// the runtime offering it keeps the process's own loopback
		if let Some(mut server) = world.get_mut::<HttpServer>(server) {
			server.canonical = false;
		}
		server.xok()
	}
}

#[cfg(test)]
mod test {
	use super::*;
	use crate::launch::entry_build::test_package;

	const HOST: &str = r#"<RuntimeConfig homepage="http://127.0.0.1:8080"/>
<Collection name="org.beet.core.packageCopy" owner="package" key="any"
	read="signed-in" create="signed-in" delete="author"/>
<CallOnReady {(HttpServer{port:0, canonical:false}, CopyServer{starters:["notes"]})}>
	<DurableObjectStore binding="HOST" {PackageTableStore}/>
	<Router><ServeRecords/></Router>
</CallOnReady>"#;

	const STARTER: &str = r#"<Package name="notes" version="0.1.0"/>
<Collection name="org.beet.core.packageMember" owner="package"
	read="members" create="role:admin" delete="role:admin"/>
<Collection name="org.beet.beetmania.note" owner="package" key="any"
	read="anyone" create="anyone">
	<StringField name="text"/>
</Collection>
<CallOnReady {(HttpServer{port:8080}, SweepDescendants)}>
	<DurableObjectStore binding="STARTER" {PackageTableStore}/>
	<Router>
		<ServeRecords/>
		<Route path="/" {FixedPage}><h1>Notes</h1></Route>
	</Router>
</CallOnReady>"#;

	fn app() -> App {
		let mut app = App::new();
		app.add_plugins((
			WakeRunnerPlugin::minimal(),
			AsyncPlugin,
			RouterPlugin,
		));
		app
	}

	/// The packages offered from `dir`, loaded held, and the entity serving
	/// them.
	async fn host(dir: &TempDir) -> (World, Entity) {
		let store = BlobStore::new(FsStore::new(dir.path().clone()));
		for (path, text) in [("main.bsx", HOST), ("notes/main.bsx", STARTER)] {
			store
				.insert(&FwdPath::new(path).unwrap(), text)
				.await
				.unwrap();
		}
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		world.insert_resource(LaunchApp::new(app));
		let entry = ResolvedEntry::source(store, fwd_path!("main.bsx"));
		let root = test_package::load_resolved(
			&mut world,
			entry,
			(Inert, RequestHost, PackageStore),
		)
		.await;
		let tables = world.with_state::<PackageTableStoreQuery, _>(|tables| {
			tables.declaration(root).unwrap()
		});
		let declared = world.get::<DurableObjectStore>(tables).unwrap().clone();
		world
			.entity_mut(tables)
			.insert(declared.with_dir(dir.path().join("host")));
		let server = world.query_once::<(Entity, &CopyServer)>()[0].0;
		(world, server)
	}

	fn ada() -> Did { Did::parse("did:web:ada.example").unwrap() }

	/// The records of copies as `caller` changes them.
	async fn copies(server: &AsyncEntity, caller: Caller) -> RecordWriter {
		let decl = PackageCollections::of(server)
			.await
			.unwrap()
			.collections
			.get(&PackageCopy::COLLECTION)
			.unwrap()
			.clone();
		let tables = server
			.with_state::<PackageTableStoreQuery, _>(|server, tables| {
				tables.get(server).unwrap()
			})
			.await
			.unwrap();
		RecordWriter::new(tables, decl, caller)
	}

	/// What the notes at `address` answer, `None` where nothing listens.
	async fn notes(address: &str) -> Option<String> {
		Request::get(format!(
			"{address}xrpc/org.beet.records.listRecords?collection=org.beet.beetmania.note"
		))
		.send()
		.await
		.ok()?
		.into_result()
		.await
		.ok()?
		.text()
		.await
		.ok()
	}

	/// A copy is served as its record is made, a package of whoever made it
	/// with rows of its own, and stops as the record is removed.
	#[beet_core::test(timeout_ms = 60_000)]
	async fn serves_a_copy_for_as_long_as_its_record() {
		let dir = TempDir::new().unwrap();
		let (mut world, server) = host(&dir).await;
		let folder = dir.path().clone();
		world
			.run_async_local_then(async move |world| {
				let server = world.entity(server);
				let start = server.clone();
				world.run_async_local(async move |_| {
					let request = Request::get("")
						.with_param("server", "http")
						.with_param("port", "0");
					CallOnReady::call(start, request).await
				})
				.await;
				let copies = copies(&server, Caller::Account(ada())).await;
				let address = async |key: &str| {
					let key = Rkey::parse(key).unwrap();
					let starter = value!({ "starter": "notes" });
					copies
						.apply(
							&key,
							vec![RecordOp::Create { value: starter }],
							None,
						)
						.await
						.unwrap();
					loop {
						let copy = copies.read(&key).await.unwrap().unwrap();
						match copy.value.get("address") {
							Some(Value::Str(address)) => {
								break address.to_string();
							}
							_ => {
								time_ext::sleep(Duration::from_millis(20)).await
							}
						}
					}
				};
				let first = address("first").await;
				let second = address("second").await;
				first.clone().xpect_not_eq(second.clone());

				// what is written in one is in it alone
				Request::post(format!(
					"{first}xrpc/org.beet.records.changeRecord?collection=org.beet.beetmania.note&rkey=milk"
				))
				.with_body(
					MediaType::Json
						.serialize(&RecordChange::new(vec![RecordOp::Create {
							value: value!({ "text": "milk" }),
						}]))
						.unwrap(),
				)
				.with_content_type(MediaType::Json)
				.send()
				.await
				.unwrap()
				.into_result()
				.await
				.unwrap();
				notes(&first).await.unwrap().xpect_contains("milk");
				notes(&second).await.unwrap().xnot().xpect_contains("milk");
				fs_ext::exists(folder.join(".records/copies/did@web@ada.example/first")).unwrap().xpect_true();
				// whose it is
				fs_ext::exists(folder.join(".beet/copies")).unwrap().xpect_true();

				copies
					.apply(
						&Rkey::parse("first").unwrap(),
						vec![RecordOp::Delete],
						None,
					)
					.await
					.unwrap();
				while notes(&first).await.is_some() {
					time_ext::sleep(Duration::from_millis(20)).await;
				}
				notes(&second).await.xpect_some();
				fs_ext::exists(folder.join(".records/copies/did@web@ada.example/first")).unwrap().xpect_true();
				server
					.with(|mut server| {
						server.remove::<Running<Response>>();
					})
					.await
			})
			.await
			.unwrap();
	}
}
