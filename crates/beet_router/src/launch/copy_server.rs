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
/// 	read="author" create="signed-in" delete="author"/>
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
/// same binary's `App` ([`LaunchApp`]). So what a copy keeps is in no other,
/// nor in the runtime offering it:
/// - its `admin` is whoever made it, and its members are who they let in;
/// - its rows are in databases of its own, `.records/copies/<owner>/<key>`
///   beside the entry offering it;
/// - its origin is its own, and with it who is signed in there. Its port is
///   its for good ([`CopyPort`]), given to no other once it is removed, so a
///   link to one never opens another's.
///
/// A copy runs the starter alone, never a program its owner wrote: worlds of
/// one process are no wall between programs that don't trust each other.
///
/// ## What it takes
/// - a runtime launched from its source directory, which the starters are
///   compiled from;
/// - a homepage on this machine, a copy being reached by its port there and
///   signed in to at no other address in the clear;
/// - a starter whose package tables are a
///   `<DurableObjectStore {PackageTableStore}/>`.
///
/// Its server starts with [`HttpServer`], listening where it does.
#[derive(Debug, Clone, PartialEq, Component, Reflect)]
#[reflect(Component, Default)]
#[component(on_add = hook_ext::component_hook(CopyServer::add_facet))]
pub struct CopyServer {
	/// The folder of each package offered, by which a copy names it,
	/// ie `shared-list`, beneath the entry's own.
	pub starters: Vec<FwdPath>,
	/// The first port a copy is served at, each after it taking a higher one.
	pub port: u16,
	/// The most copies served of one person's, those they made first.
	pub max_each: usize,
	/// The most copies served, each a world held in memory.
	pub max_copies: usize,
}

impl Default for CopyServer {
	fn default() -> Self {
		Self {
			starters: Vec::new(),
			port: Self::PORT,
			max_each: 10,
			max_copies: 100,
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
						let mut host = CopyHost::new(entity, copies).await?;
						futures_lite::future::or(host.serve(), async {
							shutdown.wait().await;
							OK
						})
						.await?;
						host.stop().await;
						OK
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

/// The port one copy is served at, kept in the offering package's tables for
/// good: the runtime's own bookkeeping beneath the records, whose addresses are
/// written from it.
#[derive(Debug, Clone, Serialize, Deserialize, TypePath)]
struct CopyPort {
	/// The copy, by its owner and its record's key.
	copy: SmolStr,
	port: u16,
}

impl CopyPort {
	/// `owner`'s copy at `key`, parted by what no did holds.
	fn name_of(owner: &Did, key: &Rkey) -> SmolStr {
		format!("{owner}~{key}").into()
	}
}

impl TableStoreRow for CopyPort {
	fn table_name() -> SmolStr { "org.beet.router.copyPort".into() }
	fn key(&self) -> TableKey { self.copy.clone().into() }
}

/// The copies being served, for as long as it is held.
struct CopyHost {
	entity: AsyncEntity,
	copies: CopyServer,
	/// Reads each copy's record and writes its address.
	writer: RecordWriter,
	/// The port of every copy there ever was.
	ports: Table<CopyPort>,
	/// Told as a copy is made, is removed or ends.
	tell: async_channel::Sender<()>,
	told: async_channel::Receiver<()>,
	/// The source directory, and the entry in it.
	source: BlobStore,
	entry: FwdPath,
	app: LaunchApp,
	/// Each served by its record's key.
	serving: HashMap<Rkey, RunningCopy>,
	/// Each that couldn't be.
	failed: HashMap<Rkey, FailedCopy>,
}

/// A copy that couldn't be served.
struct FailedCopy {
	/// Why, as it was last logged.
	why: String,
	/// When it was last tried.
	tried: Instant,
}

/// A copy being served, its thread ending once this drops.
struct RunningCopy {
	_stop: async_channel::Sender<()>,
	/// Closed once its thread has ended, whatever ended it.
	ended: async_channel::Receiver<()>,
}

impl RunningCopy {
	/// How long a copy may take to end.
	const ENDS_WITHIN: Duration = Duration::from_secs(10);

	/// End it, its port free again once this resolves.
	async fn stop(self) {
		let Self { _stop, ended } = self;
		drop(_stop);
		async_ext::timeout(Self::ENDS_WITHIN, ended.recv())
			.await
			.ok();
	}
}

/// Held by a copy's thread, saying it ended as it does, a panic's unwinding
/// included.
struct TellEnd {
	ended: async_channel::Sender<()>,
	tell: async_channel::Sender<()>,
}

impl Drop for TellEnd {
	fn drop(&mut self) {
		self.ended.close();
		self.tell.try_send(()).ok();
	}
}

impl CopyHost {
	/// How long until a copy that couldn't be served is tried again.
	const RETRY: Duration = Duration::from_secs(30);
	/// How long a copy may take to listen.
	const LISTENS_WITHIN: Duration = Duration::from_secs(60);

	/// ## Errors
	/// Errors where the package declares no collection of copies or no tables
	/// to keep it in, was launched from no source directory or is reached by a
	/// homepage that isn't this machine's, and in a binary that builds no
	/// second `App`.
	async fn new(entity: AsyncEntity, copies: CopyServer) -> Result<Self> {
		let (tell, told) = async_channel::bounded(1);
		let (tables, compile, app, homepage) = entity
			.with_state::<(
				PackageTableStoreQuery,
				AncestorQuery<&SourceCompile>,
				Option<Res<LaunchApp>>,
				Option<Res<RuntimeConfig>>,
			), _>(|entity, (tables, compiles, app, config)| -> Result<_> {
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
					config.and_then(|config| config.homepage.clone()),
				)
					.xok()
			})
			.await??;
		if let Some(homepage) = homepage
			&& !homepage.is_loopback()
		{
			bevybail!(
				"a `<CopyServer/>` gives each copy a port of its own, which \
				 nobody can sign in to at `{homepage}`: serve it where its \
				 homepage is this machine's, ie `http://127.0.0.1:8080`"
			);
		}
		let tables = entity.world().entity(tables);
		let changed = tell.clone();
		tables
			.with(move |mut tables| {
				tables.observe_any(move |ev: On<CollectionChange>| {
					if ev.event().collection == PackageCopy::COLLECTION {
						// one waiting is told of this too
						changed.try_send(()).ok();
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
			ports: store.table::<CopyPort>(),
			writer: RecordWriter::new(store, decl, Caller::Package).held_only(),
			source: compile.source,
			entry: compile.entry,
			serving: default(),
			failed: default(),
			entity,
			copies,
			tell,
			told,
			app,
		}
		.xok()
	}

	/// Serve every copy there is and each made since, for as long as it is
	/// awaited.
	async fn serve(&mut self) -> Result {
		loop {
			let is_whole = match self.update().await {
				Ok(()) => self.failed.is_empty(),
				// the records did not read: what is served still is
				Err(err) => {
					self.warn(err).await;
					false
				}
			};
			let told = async { self.told.recv().await.is_ok() };
			match is_whole {
				true => told.await,
				false => {
					futures_lite::future::or(told, async {
						time_ext::sleep(Self::RETRY).await;
						true
					})
					.await
				}
			};
		}
	}

	/// End every copy.
	async fn stop(mut self) {
		for (_, copy) in self.serving.drain() {
			copy.stop().await;
		}
	}

	async fn warn(&self, err: BevyError) {
		self.entity
			.world()
			.handle_command_error::<Self>(
				err.with_severity(bevy::ecs::error::Severity::Warning),
			)
			.await;
	}

	/// Serve each copy there is a record of and no other, one that fails
	/// leaving the rest served.
	async fn update(&mut self) -> Result {
		let records = self.writer.list().await?;
		let is_held =
			|key: &Rkey| records.iter().any(|record| record.key == *key);
		// those removed, and those whose thread ended by itself
		let over = self
			.serving
			.extract_if(|key, copy| !is_held(key) || copy.ended.is_closed())
			.collect::<Vec<_>>();
		for (_, copy) in over {
			copy.stop().await;
		}
		self.failed.retain(|key, _| is_held(key));

		let mut each = HashMap::<Option<Did>, usize>::default();
		for record in records {
			let nth = each.entry(record.author.clone()).or_default();
			*nth += 1;
			if self.serving.contains_key(&record.key)
				|| self
					.failed
					.get(&record.key)
					.is_some_and(|failed| failed.tried.elapsed() < Self::RETRY)
			{
				continue;
			}
			let served = match *nth > self.copies.max_each
				|| self.serving.len() >= self.copies.max_copies
			{
				true => Err(bevyhow!(
					"no more than {} copies are served, {} of one person's",
					self.copies.max_copies,
					self.copies.max_each
				)),
				false => self.launch(&record).await,
			};
			let key = record.key.clone();
			match served {
				Ok(copy) => {
					self.failed.remove(&key);
					self.serving.insert(key, copy);
				}
				Err(err) => self.fail(record, err).await?,
			}
		}
		OK
	}

	/// Say that the copy `record` names couldn't be served, logging why where
	/// it isn't what was last logged. One removed meanwhile is no failure.
	async fn fail(&mut self, record: StoredRecord, err: BevyError) -> Result {
		let key = record.key;
		if self.writer.read(&key).await?.is_none() {
			return OK;
		}
		let why = err.to_string();
		if self.failed.get(&key).is_none_or(|failed| failed.why != why) {
			self.warn(bevyhow!("the copy `{key}` is not served: {why}"))
				.await;
		}
		self.failed.insert(key.clone(), FailedCopy {
			why,
			tried: Instant::now(),
		});
		if record.value.get("failed") != Some(&Value::Bool(true)) {
			self.write(&key, value!({ "failed": true })).await?;
		}
		OK
	}

	/// Write `value` into the record at `key`, refused where it was removed.
	async fn write(&self, key: &Rkey, value: Value) -> Result {
		self.writer
			.apply(key, vec![RecordOp::Set { value }], None)
			.await?;
		OK
	}

	/// Serve the copy `record` names, and say there where.
	async fn launch(&self, record: &StoredRecord) -> Result<RunningCopy> {
		let key = &record.key;
		let Some(owner) = record.author.clone() else {
			bevybail!("nobody made it, so it would belong to nobody");
		};
		let starter = self.copies.starter(record.value["starter"].as_str()?)?;
		let host = self.host().await?;
		let folder = EmulatorPds::name_of(&owner);
		let port = self.port(&owner, key, host).await?;
		let homepage = self.homepage(port).await?;
		let tables = Self::local(
			&self.source,
			&self.entry,
			&CopyServer::TABLES
				.join_segment(&folder)
				.join_segment(&EmulatorPds::name_of(key)),
		)?;
		let resolved = self.compile(owner, starter).await?;

		let (stop, stopped) = async_channel::bounded(1);
		let (ends, ended) = async_channel::bounded(1);
		let (listens, listening) = async_channel::bounded(1);
		let launch = CopyLaunch {
			resolved,
			homepage: homepage.clone(),
			tables,
			port,
			host,
			listens,
			stopped,
		};
		let app = self.app.clone();
		let tell_end = TellEnd {
			ended: ends,
			tell: self.tell.clone(),
		};
		std::thread::Builder::new()
			.name(format!("copy {key}"))
			.spawn(move || {
				let _tell_end = tell_end;
				app.build().add_plugins(launch).run();
			})?;
		let copy = RunningCopy { _stop: stop, ended };
		// its thread ending is the other way this resolves
		let launched =
			async_ext::timeout(Self::LISTENS_WITHIN, listening.recv()).await;
		let answered = match launched {
			Ok(Ok(launched)) => launched,
			Ok(Err(_)) => Err(bevyhow!("its launch ended before it listened")),
			Err(err) => Err(err.into()),
		};
		let is_told = |field: &str, value: Value| {
			record.value.get(field).unwrap_or(&Value::Null) == &value
		};
		let address = Value::str(homepage.to_string());
		let told = match answered {
			Ok(())
				if is_told("address", address.clone())
					&& !is_told("failed", true.into()) =>
			{
				OK
			}
			Ok(()) => {
				self.write(
					key,
					value!({ "address": (address), "failed": false }),
				)
				.await
			}
			Err(err) => Err(err),
		};
		if let Err(err) = told {
			copy.stop().await;
			return Err(err);
		}
		info!("a copy of `{starter}` is served at {homepage}");
		copy.xok()
	}

	/// The address this runtime listens at, once it does.
	async fn host(&self) -> Result<[u8; 4]> {
		loop {
			let listening = self
				.entity
				.with_state::<Query<&Listening>, _>(|entity, listening| {
					listening
						.get(entity)
						.ok()
						.map(|listening| listening.0.socket_addr())
				})
				.await?;
			match listening {
				Some(Some(addr)) => {
					return match addr.ip() {
						std::net::IpAddr::V4(ip) => ip.octets().xok(),
						std::net::IpAddr::V6(_) => [127, 0, 0, 1].xok(),
					};
				}
				Some(None) => bevybail!(
					"its host listens at no port of this machine's to serve \
					 a copy beside"
				),
				None => time_ext::sleep(Duration::from_millis(20)).await,
			}
		}
	}

	/// The port of `owner`'s copy at `key`: the one it has had, else the
	/// first above every other's that nothing listens at, its from now on.
	async fn port(
		&self,
		owner: &Did,
		key: &Rkey,
		host: [u8; 4],
	) -> Result<u16> {
		let copy = CopyPort::name_of(owner, key);
		if let Some(held) = self.ports.get(copy.clone()).await? {
			return held.port.xok();
		}
		let mut scan = Scan::default();
		let mut highest = None;
		loop {
			let page = self.ports.scan(scan.clone()).await?;
			highest = highest.max(page.rows.iter().map(|held| held.port).max());
			match page.cursor {
				Some(cursor) => scan.cursor = Some(cursor),
				None => break,
			}
		}
		let first = match highest {
			Some(highest) => highest
				.checked_add(1)
				.map(|above| above.max(self.copies.port)),
			None => Some(self.copies.port),
		};
		let port = first
			.into_iter()
			.flat_map(|first| first..=u16::MAX)
			.find(|port| {
				std::net::TcpListener::bind((
					std::net::Ipv4Addr::from(host),
					*port,
				))
				.is_ok()
			})
			.ok_or_else(|| {
				bevyhow!("no port from {} up is free", self.copies.port)
			})?;
		self.ports.push(CopyPort { copy, port }).await?;
		port.xok()
	}

	/// `starter` compiled as a package of `owner`'s, unchanged where it
	/// already is, and pinned to that: a later copy of theirs compiled from a
	/// starter changed since leaves this one's pages as its server is.
	async fn compile(
		&self,
		owner: Did,
		starter: &FwdPath,
	) -> Result<ResolvedEntry> {
		let folder = Self::beside(&self.entry, starter);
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
		ResolvedEntry::package(&PackageUri {
			did: owner,
			space: Some(SpaceRef::PACKAGE),
			name: report.package.name,
			variant: PackageVariant::Branch(BranchName::MAIN),
			pds: Some(Box::new(store)),
		})?
		.pinned(Some(&report.package_record.cid))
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
	/// Told once it listens, or why it never will.
	listens: async_channel::Sender<Result>,
	/// Closed once it is to end.
	stopped: async_channel::Receiver<()>,
}

impl Plugin for CopyLaunch {
	fn build(&self, app: &mut App) {
		let launch = self.clone();
		let listens = self.listens.clone();
		app.add_observer(move |_: On<Insert<Listening>>| {
			listens.try_send(OK).ok();
		})
		.add_systems(Startup, move |world: &mut World| {
			let launch = launch.clone();
			let stopped = launch.stopped.clone();
			world.run_async_local(async move |world: AsyncWorld| {
				stopped.recv().await.ok();
				world.write_message(AppExit::Success).await;
			});
			world.run_async_local(async move |world: AsyncWorld| {
				let listens = launch.listens.clone();
				if let Err(err) = launch.run(&world).await {
					// one that listened says why it ended in the log
					if let Err(unheard) = listens.try_send(Err(err))
						&& let Err(err) = unheard.into_inner()
					{
						error!("a copy ended: {err}");
					}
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
	read="author" create="signed-in" delete="author"/>
<CallOnReady {(HttpServer{port:0, canonical:false}, CopyServer{starters:["notes"], port:PORT, max_each:2})}>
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

	/// The packages offered from `dir`, loaded held, each copy at `port` or
	/// above, a case's own, and the entity serving them.
	async fn host(dir: &TempDir, port: u16) -> (World, Entity) {
		let store = BlobStore::new(FsStore::new(dir.path().clone()));
		let host = HOST.replace("PORT", &port.to_string());
		for (path, text) in
			[("main.bsx", host), ("notes/main.bsx", STARTER.to_string())]
		{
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

	/// Starts `server`, and a handle on its copies as `caller` changes them.
	async fn start(server: &AsyncEntity, caller: Caller) -> RecordWriter {
		let start = server.clone();
		server
			.world()
			.run_async_local(async move |_| {
				let request = Request::get("")
					.with_param("server", "http")
					.with_param("port", "0");
				CallOnReady::call(start, request).await
			})
			.await;
		copies(server, caller).await
	}

	fn key(key: &str) -> Rkey { Rkey::parse(key).unwrap() }

	/// Start a copy of `starter` at `key`.
	async fn create(copies: &RecordWriter, key: &str, starter: &str) {
		let value = value!({ "starter": starter });
		copies
			.apply(&self::key(key), vec![RecordOp::Create { value }], None)
			.await
			.unwrap();
	}

	async fn remove(copies: &RecordWriter, key: &str) {
		copies
			.apply(&self::key(key), vec![RecordOp::Delete], None)
			.await
			.unwrap();
	}

	/// What the record at `key` says in `field`, once it says so.
	async fn said(copies: &RecordWriter, key: &str, field: &str) -> Value {
		loop {
			let copy = copies.read(&self::key(key)).await.unwrap().unwrap();
			match copy.value.get(field) {
				Some(Value::Null | Value::Bool(false)) | None => {
					time_ext::sleep(Duration::from_millis(20)).await
				}
				Some(said) => break said.clone(),
			}
		}
	}

	async fn address(copies: &RecordWriter, key: &str) -> String {
		said(copies, key, "address")
			.await
			.as_str()
			.unwrap()
			.to_string()
	}

	async fn ends(address: &str) {
		while notes(address).await.is_some() {
			time_ext::sleep(Duration::from_millis(20)).await;
		}
	}

	/// A copy is served as its record is made, a package of whoever made it
	/// with rows of its own, and stops as the record is removed.
	#[beet_core::test(timeout_ms = 60_000)]
	async fn serves_a_copy_for_as_long_as_its_record() {
		let dir = TempDir::new().unwrap();
		let (mut world, server) = host(&dir, 8500).await;
		let folder = dir.path().clone();
		world
			.run_async_local_then(async move |world| {
				let server = world.entity(server);
				let copies = start(&server, Caller::Account(ada())).await;
				create(&copies, "first", "notes").await;
				create(&copies, "second", "notes").await;
				let first = address(&copies, "first").await;
				let second = address(&copies, "second").await;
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
				let rows =
					folder.join(".records/copies/did@web@ada.example/first");
				fs_ext::exists(&rows).unwrap().xpect_true();

				remove(&copies, "first").await;
				ends(&first).await;
				notes(&second).await.xpect_some();
				// what was in it stays, and its address is nobody else's
				fs_ext::exists(&rows).unwrap().xpect_true();
				create(&copies, "third", "notes").await;
				let third = address(&copies, "third").await;
				[first, second.clone()].contains(&third).xpect_false();

				// stopped, its host stops each copy with it
				server
					.with(|mut server| {
						server.remove::<Running<Response>>();
					})
					.await?;
				ends(&second).await;
				OK
			})
			.await
			.unwrap();
	}

	/// A copy removed as it starts is not served, and no address brings its
	/// record back.
	#[beet_core::test(timeout_ms = 60_000)]
	async fn a_copy_removed_as_it_starts_stays_removed() {
		let dir = TempDir::new().unwrap();
		let (mut world, server) = host(&dir, 8600).await;
		world
			.run_async_local_then(async move |world| {
				let server = world.entity(server);
				let copies = start(&server, Caller::Account(ada())).await;
				create(&copies, "first", "notes").await;
				// its port is taken before it compiles
				let ports = server
					.with_state::<PackageTableStoreQuery, _>(
						|server, tables| tables.get(server),
					)
					.await??
					.table::<CopyPort>();
				while ports.scan(default()).await?.rows.is_empty() {
					time_ext::sleep(Duration::from_millis(1)).await;
				}
				remove(&copies, "first").await;
				// each is launched in turn, so the first is over by now
				create(&copies, "second", "notes").await;
				address(&copies, "second").await;
				copies.read(&key("first")).await?.xpect_none();
				let first = ports
					.get(CopyPort::name_of(&ada(), &key("first")))
					.await?
					.unwrap()
					.port;
				notes(&format!("http://127.0.0.1:{first}/"))
					.await
					.xpect_none();
				OK
			})
			.await
			.unwrap();
	}

	/// A copy of what is not offered says it failed, and another is served
	/// beside it, up to as many as one person may have.
	#[beet_core::test(timeout_ms = 60_000)]
	async fn a_copy_that_fails_says_so() {
		let dir = TempDir::new().unwrap();
		let (mut world, server) = host(&dir, 8700).await;
		RaisedErrors::record(&mut world);
		world
			.run_async_local_then(async move |world| {
				let server = world.entity(server);
				let copies = start(&server, Caller::Account(ada())).await;
				create(&copies, "first", "lists").await;
				said(&copies, "first", "failed").await;
				create(&copies, "second", "notes").await;
				address(&copies, "second").await;
				create(&copies, "third", "notes").await;
				said(&copies, "third", "failed").await;
				OK
			})
			.await
			.unwrap();
		let raised = RaisedErrors::take().xfmt_debug();
		raised.as_str().xpect_contains("`lists` is no starter");
		raised.as_str().xpect_contains("2 of one person's");
	}
}
