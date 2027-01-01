use crate::prelude::*;
use beet_core::prelude::*;
use serde::Deserialize;
use serde::Serialize;

/// A table store whose every partition is a Cloudflare Durable Object: one
/// object per partition, named by `id_from_name(<partition>)` (`@` for the
/// declaration's own), owning that partition's SQLite storage and answering
/// the [`TableWire`] protocol over it. The Worker routes and does stateless
/// work; anything that reads then writes a partition runs in its object, as a
/// partition action: a route marked [`PartitionAction`] in this
/// declaration's package, sent through the store (`_action` on the wire) and answered
/// one request at a time with the partition's rows, through a world of the
/// same entry the object builds on its first action. Natively the
/// [`PartitionHost`] answers both the same way. The net crate's README,
/// "Tables", has the rules a partition action keeps.
///
/// A declaration of several backends, resolved once when it is inserted into
/// the [`TableStore`] landing beside it, so nothing forwards one method at a
/// time:
/// - in a Worker (`wasm32` with `cloudflare`), a [`TableWireClient`] sending
///   each request to its partition's object through the namespace `binding`;
/// - natively, with local service access, the same client over an
///   in-process [`PartitionHost`] keeping each partition as a SQLite file
///   under `dir` (by default the workspace's `target/stores/<binding>`), its
///   requests to one partition answered one at a time as an object answers
///   its own: the objects' stand-in, as a local store is a Dynamo table's.
///   Its [`PartitionHandlerCell`] lands beside the table store, for the
///   router crate to fill with a handler running the package's actions, and
///   each collection a write changes is a [`CollectionChange`] on it;
/// - natively, with remote service access, the same client over http to
///   the [`mount`](Self::mounts) of the launch's stage, the `{ServeTables}`
///   its Worker serves it under, each request signed with the package's
///   [`RuntimeKey`] once it resolves, and without one a client refusing
///   every request naming the field;
/// - in a [`DurableObjectWorld`], the world a Worker's objects run their
///   actions in, a client refusing every request naming [`PartitionScope`],
///   beside the [`PartitionHandlerCell`] running the package's actions.
///
/// Its fallback differs from that of a bucket or a Dynamo table, which any
/// process can reach and so is a block, the launch's [`ServiceAccess`] picking
/// the remote or its local form. A Durable Object's storage is reached
/// directly only from its Worker, so a native runtime reaches the deployed
/// objects through the Worker's signed mount, and locally falls back to
/// SQLite files.
///
/// So a runtime moves between a native host and Cloudflare by where it runs,
/// and nothing that reads the store knows which. The Worker's deploy renders
/// the binding and its `new_sqlite_classes` migration for the one object
/// class beet exports, [`DurableObjectStore::CLASS`].
///
/// ```html
/// <DurableObjectStore bx:ref="tables" binding="TABLES" mounts=[
/// 	{url:"https://beetmania.beet.org/_tables", stage:"prod"},
/// 	{url:"https://dev.beetmania.beet.org/_tables", stage:"dev"},
/// ]/>
/// ```
///
/// Rows alone: bytes belong in a bucket (`R2WorkersStore`), a Durable Object's
/// row being at most 8MB.
#[derive(Debug, Clone, Get, Component, Reflect)]
#[reflect(Component, Default)]
#[component(on_insert = DurableObjectStore::on_insert)]
pub struct DurableObjectStore {
	/// The Durable Object namespace binding, ie `TABLES` in `env.TABLES`.
	binding: SmolStr,
	/// Where the native host keeps its databases, by default the
	/// workspace's `target/stores/<binding>`.
	#[reflect(default)]
	dir: Option<AbsPath>,
	/// Where the Worker serves this store, by stage: how a native runtime
	/// under remote access reaches the deployed objects of its own stage
	/// ([`mount_at`](Self::mount_at)).
	#[reflect(default)]
	mounts: Vec<TableMount>,
	/// The [`R2Binding`] of the bucket its [`RollupTo`] names, which each
	/// object keeps its partition through: read off the document as this
	/// lands.
	#[reflect(ignore)]
	rollup_binding: Option<SmolStr>,
	/// Whether it names a [`RollupTo`] at all, so a Worker refuses one no
	/// binding reaches rather than keep nothing.
	#[reflect(ignore)]
	rolls_up: bool,
}

/// The url of the `{ServeTables}` a Worker serves a [`DurableObjectStore`]
/// under, ie `https://beet.org/_tables`, at the one [`stage`](Self::stage)
/// whose Worker answers there, every stage when absent, as a
/// `<DnsRecord>` is published: so each stage's native runtimes reach their
/// own stage's objects and never another's.
#[derive(Debug, Clone, PartialEq, Reflect)]
pub struct TableMount {
	/// The mount's url.
	pub url: Url,
	/// The one stage whose Worker serves the mount, every stage when absent.
	#[reflect(default)]
	pub stage: Option<StageName>,
}

impl Default for DurableObjectStore {
	fn default() -> Self { Self::new("TABLES") }
}

impl DurableObjectStore {
	/// The object class every partition is an instance of, the one a Worker
	/// built from beet exports.
	pub const CLASS: &'static str = "BeetTableObject";
	/// The object name of the declaration's own partition: never a partition
	/// id, whose alphabet has no `@`.
	pub const ROOT: &'static str = "@";
	/// The path below an object that a runtime joins its changes at, which no
	/// [`TableWire`] request names.
	#[cfg_attr(
		not(all(target_arch = "wasm32", feature = "cloudflare")),
		allow(dead_code)
	)]
	pub(crate) const CHANGES: &'static str = "_changes";
	/// The parameter a runtime joins with, each collection some read only in
	/// part.
	#[cfg_attr(
		not(all(target_arch = "wasm32", feature = "cloudflare")),
		allow(dead_code)
	)]
	pub(crate) const PARTLY_READ: &'static str = "partlyRead";
	/// What every object supports: a SQLite file's tables, and hosting
	/// partition actions, now and at a time.
	pub(crate) const CAPABILITIES: [Capability; 4] = [
		Capability::AtomicApply,
		Capability::Indexes,
		Capability::Actions,
		Capability::Wakes,
	];

	/// The store of the namespace `binding`.
	pub fn new(binding: impl Into<SmolStr>) -> Self {
		Self {
			binding: binding.into(),
			dir: None,
			mounts: Vec::new(),
			rollup_binding: None,
			rolls_up: false,
		}
	}

	/// Keep the native host's databases under `dir`.
	pub fn with_dir(mut self, dir: impl Into<AbsPath>) -> Self {
		self.dir = Some(dir.into());
		self
	}

	/// Reach the deployed objects through the `{ServeTables}` at `url`
	/// under remote access, at every stage.
	pub fn with_mount(self, url: Url) -> Self { self.with_mount_at(url, None) }

	/// Reach the deployed objects through the `{ServeTables}` at `url`
	/// under remote access, at `stage` alone where given.
	pub fn with_mount_at(mut self, url: Url, stage: Option<StageName>) -> Self {
		self.mounts.push(TableMount { url, stage });
		self
	}

	/// The mount a runtime at `stage` reaches the objects through: the first
	/// naming the stage, else the first naming none.
	pub fn mount_at(&self, stage: &StageName) -> Option<&Url> {
		self.mounts
			.iter()
			.find(|mount| mount.stage.as_ref() == Some(stage))
			.or_else(|| self.mounts.iter().find(|mount| mount.stage.is_none()))
			.map(|mount| &mount.url)
	}

	/// The client of this store under `access`, resolved once, and the cell
	/// its host runs its partition actions from where that host is this
	/// process: in a [`DurableObjectWorld`] a client refusing naming
	/// [`PartitionScope`] and the cell the objects' actions run from; in a
	/// Worker the object client whatever `access`; natively local the
	/// [`PartitionHost`]; and remote `None` when a mount is declared for
	/// `stage`, its signed client ([`remote_client`](Self::remote_client))
	/// waiting on the package's runtime key, else a client refusing naming
	/// the field. A build with neither backend refuses every request, so a
	/// document declaring the store loads in any build, a deploy's included.
	fn resolve(
		&self,
		access: ServiceAccess,
		stage: &StageName,
		object_world: bool,
		rollup: Option<BlobStore>,
	) -> Option<(TableWireClient, HostParts)> {
		if object_world {
			return (
				self.refusing(
					"is the host running this partition action, which reads \
					 its partition through its `PartitionScope` \
					 (`PartitionScope::of`, or the extractor) and never \
					 through a stub, which would wait on it",
				),
				HostParts {
					cell: PartitionHandlerCell::default().xsome(),
					..default()
				},
			)
				.xsome();
		}
		cfg_if! {
			if #[cfg(all(target_arch = "wasm32", feature = "cloudflare"))] {
				// each object keeps its own partition, through the bucket's
				// binding
				let _ = (access, stage, rollup);
				if self.rolls_up && self.rollup_binding.is_none() {
					return (
						self.refusing(
							"names a `RollupTo` bucket its objects cannot \
							 reach: spread `R2Binding(\"..\")` on the bucket's \
							 declaration",
						),
						HostParts::default(),
					)
						.xsome();
				}
				(
					Self::object_client(
						self.binding.clone(),
						self.rollup_binding.clone(),
					),
					HostParts::default(),
				)
					.xsome()
			} else {
				match (access, self.mount_at(stage)) {
					(ServiceAccess::Local, _) => self.local(rollup).xsome(),
					(ServiceAccess::Remote, Some(_)) => None,
					(ServiceAccess::Remote, None) => {
						(self.refusing(&self.no_mount(stage)), HostParts::default()).xsome()
					}
				}
			}
		}
	}

	/// The client of the deployed objects through the mount of `stage`
	/// ([`mount_at`](Self::mount_at)), each request signed with `keyring`:
	/// how a native runtime under remote access reaches them.
	///
	/// ## Errors
	/// Errors naming the field when the declaration has no mount for
	/// `stage`.
	#[cfg(feature = "std")]
	pub fn remote_client(
		&self,
		stage: &StageName,
		keyring: RuntimeKeyring,
	) -> Result<TableWireClient> {
		let mount = self
			.mount_at(stage)
			.ok_or_else(|| bevyhow!("{}", self.no_mount(stage)))?;
		TableWireTransport::http(
			mount.to_string(),
			RuntimeKeyClient::new(keyring),
		)?
		.xmap(TableWireClient::new)
		.with_capabilities(Self::CAPABILITIES.to_vec())
		.xok()
	}

	/// Why a store with no mount for `stage` refuses under remote access.
	fn no_mount(&self, stage: &StageName) -> String {
		format!(
			"`DurableObjectStore` `{}` is reached under remote access through \
			 its Worker's `ServeTables`, and declares no `mounts` entry for \
			 the stage `{stage}`: add that mount's url, ie \
			 `mounts=[{{url:\"https://beet.org/_tables\", stage:\"{stage}\"}}]`",
			self.binding
		)
	}

	/// The client of the [`PartitionHost`] under [`dir`](Self::dir) and the
	/// cell it runs its actions from, else a client refusing for want of the
	/// `sqlite` feature.
	#[allow(
		dead_code,
		reason = "every build but a Worker's resolves through it"
	)]
	fn local(&self, rollup: Option<BlobStore>) -> (TableWireClient, HostParts) {
		cfg_if! {
			if #[cfg(feature = "sqlite")] {
				let dir = match &self.dir {
					Some(dir) => dir.clone(),
					None => match ServiceAccess::local_store_dir(&self.binding) {
						Ok(dir) => dir.into_abs(),
						Err(err) => {
							return (self.refusing(&err.to_string()), HostParts::default());
						}
					},
				};
				let host = PartitionHost::new(dir);
				let host = match rollup {
					Some(bucket) => match host.with_rollup(bucket) {
						Ok(host) => host,
						Err(err) => {
							return (
								self.refusing(&err.to_string()),
								HostParts::default(),
							);
						}
					},
					None => host,
				};
				(
					TableWireClient::new(host.transport())
						.with_capabilities(Self::CAPABILITIES.to_vec()),
					HostParts {
						cell: host.handler_cell().clone().xsome(),
						clock: host.clock().xsome(),
						changes: host.changes().clone().xsome(),
					},
				)
			} else {
				let _ = rollup;
				(
					self.refusing(
						"runs as Durable Objects in a Worker (a wasm build with \
						 `cloudflare`) or as SQLite files natively (the `sqlite` \
						 feature), and this build has neither",
					),
					HostParts::default(),
				)
			}
		}
	}

	/// A client refusing every request, saying why.
	fn refusing(&self, why: &str) -> TableWireClient {
		let message = format!("`DurableObjectStore` `{}` {why}", self.binding);
		TableWireClient::new(TableWireTransport::new(
			format!("durable-object:{}", self.binding),
			move |_request| {
				let message = message.clone();
				Box::pin(async move { Err(bevyhow!("{message}")) })
					as SendBoxedFuture<Result<Response>>
			},
		))
		.with_capabilities(Self::CAPABILITIES.to_vec())
	}

	/// Land the [`TableStore`] over the client under the launch's
	/// [`ServiceAccess`].
	fn on_insert(mut world: DeferredWorld, cx: HookContext) {
		TableLanding(Self::declare).queue(&mut world, cx.entity);
	}

	/// Land the store `entity` declares.
	fn declare(entity: &mut EntityWorldMut) {
		let Some(mut store) = entity.get::<Self>().cloned() else {
			return;
		};
		#[cfg(feature = "std")]
		let (access, stage) = {
			let config = BootstrapConfig::get();
			(config.service_access, config.stage.clone())
		};
		#[cfg(not(feature = "std"))]
		let (access, stage) = (ServiceAccess::Local, StageName::default());
		let object_world =
			entity.world().contains_resource::<DurableObjectWorld>();
		// a partition is kept by whatever hosts it, so by neither the objects'
		// own world nor a client of a deployed one
		if object_world || access == ServiceAccess::Remote {
			return store.land(access, stage, object_world, None, entity);
		}
		RollupTo::resolve(entity, move |entity, bucket| {
			store.rolls_up = bucket.is_some();
			store.rollup_binding =
				entity.get::<RollupTo>().and_then(|bucket| {
					entity
						.world()
						.get::<R2Binding>(bucket.0)
						.map(|binding| binding.name().clone())
				});
			store.land(access, stage, object_world, bucket, entity);
			OK
		})
	}

	/// Land the [`TableStore`] over the [resolved](Self::resolve) client on
	/// `entity`, beside its host's [`PartitionHandlerCell`] for the
	/// package's actions to fill. The signed client of a mount
	/// lands once the package's runtime key resolves, whose keyring lands
	/// through the command queue too, so the declarations' order never
	/// matters; a consumer resolving the package's tables waits it out.
	fn land(
		self,
		access: ServiceAccess,
		stage: StageName,
		object_world: bool,
		rollup: Option<BlobStore>,
		entity: &mut EntityWorldMut,
	) {
		match self.resolve(access, &stage, object_world, rollup) {
			Some((client, parts)) => {
				if let Some(cell) = parts.cell {
					entity.insert(cell);
				}
				if let Some(clock) = parts.clock {
					entity.insert(clock);
				}
				if let Some(changes) = parts.changes {
					entity.insert(changes);
				}
				TableStore::new(client).land(entity)
			}
			#[cfg(feature = "std")]
			None => {
				entity.run_async(async move |entity| -> Result {
					let client = self.remote_client(
						&stage,
						RuntimeKey::resolve(&entity).await?,
					)?;
					entity
						.with(move |mut entity| {
							TableStore::new(client).land(&mut entity)
						})
						.await
				});
			}
			#[cfg(not(feature = "std"))]
			None => {}
		}
	}
}

/// Marks the world a Worker's Durable Objects run their partition actions
/// in, a `FetchWorld` of the Worker's own entry apart from the Worker's
/// world: each [`DurableObjectStore`] lands in it as the host of its
/// objects' actions, its [`PartitionHandlerCell`] running the package's
/// [`PartitionAction`] routes, and its [`TableStore`] refusing naming
/// [`PartitionScope`], so an action never reaches its own object, or
/// another, through a stub.
#[derive(Debug, Default, Clone, Copy, Resource)]
pub struct DurableObjectWorld;

impl Plugin for DurableObjectWorld {
	fn build(&self, app: &mut App) { app.insert_resource(*self); }
}

impl DurableObjectWorld {
	/// Run the partition action `request` addresses, its
	/// [`PartitionScope`] and [`DurableObjectAddress`] among its extensions,
	/// through the handler of the declaration of its object's binding,
	/// driving `world` until it answers. A binding with no handler answers
	/// `501` naming it, as a host with no handler does.
	///
	/// ## Errors
	/// Errors when the request carries no address, or as the action does.
	#[cfg(feature = "std")]
	pub async fn call(world: &mut World, request: Request) -> Result<Response> {
		let address = request
			.extensions
			.get::<DurableObjectAddress>()
			.cloned()
			.ok_or_else(|| {
				bevyhow!(
					"`{}` reached a Durable Object's world with no \
					 `DurableObjectAddress`, which the object inserts from the \
					 Worker's request",
					request.path_string()
				)
			})?;
		let handler = world
			.with_state::<Query<(&DurableObjectStore, &PartitionHandlerCell)>, _>(
				|stores| {
					stores
						.iter()
						.filter(|(store, _)| store.binding == address.binding)
						.find_map(|(_, cell)| cell.get().cloned())
				},
			);
		match handler {
			Some(handler) => {
				world
					.run_async_then(async move |_| handler.call(request).await)
					.await
			}
			None => TableWire::no_handler(&format!(
				"`DurableObjectStore` `{}`",
				address.binding
			))
			.xok(),
		}
	}
}

/// What a store whose partitions are hosted by this process lands beside its
/// client.
#[derive(Default)]
struct HostParts {
	/// Where it finds what runs their actions.
	cell: Option<PartitionHandlerCell>,
	/// The clock running their wakes.
	clock: Option<PartitionClock>,
	/// The collections of the declaration's own partition as each changes.
	changes: Option<PartitionChanges>,
}

/// The object a request to a [`DurableObjectStore`] reaches, which an object
/// is never told otherwise: its namespace binding and its partition, `None`
/// the declaration's own. The Worker's client sends it beside each request,
/// and the object answering carries it in the request's extensions, so its
/// partition actions run through the router of its own declaration
/// ([`DurableObjectWorld::call`]) and its [`PartitionScope`] names its
/// partition.
#[derive(Debug, Clone, PartialEq, Eq, Get, Serialize, Deserialize)]
pub struct DurableObjectAddress {
	/// The namespace binding, ie `TABLES`.
	binding: SmolStr,
	/// The partition, `None` the declaration's own.
	partition: Option<PartitionId>,
	/// The binding of the bucket the object keeps its partition in
	/// ([`RollupTo`]), `None` where it keeps it nowhere else.
	rollup: Option<SmolStr>,
}

impl DurableObjectAddress {
	/// The object of `partition` in the namespace `binding`.
	pub fn new(
		binding: impl Into<SmolStr>,
		partition: Option<PartitionId>,
	) -> Self {
		Self {
			binding: binding.into(),
			partition,
			rollup: None,
		}
	}

	/// This object, keeping its partition in the bucket bound as `rollup`.
	pub fn with_rollup(mut self, rollup: Option<SmolStr>) -> Self {
		self.rollup = rollup;
		self
	}

	/// The header naming the object's namespace binding.
	const BINDING: &'static str = "beet-object-binding";
	/// The header naming the object's partition, absent for the
	/// declaration's own.
	const PARTITION: &'static str = "beet-object-partition";
	/// The header naming the binding of the bucket it is kept in, absent for
	/// none.
	const ROLLUP: &'static str = "beet-object-rollup";

	/// Address `request` to this object in the headers the Worker's client
	/// sends across the one hop no caller reaches, replacing any address it
	/// carried.
	#[cfg_attr(
		not(all(target_arch = "wasm32", feature = "cloudflare")),
		allow(dead_code)
	)]
	pub(crate) fn write(&self, request: &mut Request) {
		let headers = request.request_parts_mut().headers_mut();
		// setting a header adds a value beside any there, and an action's
		// request carries its caller's own
		headers.remove_raw(Self::BINDING);
		headers.remove_raw(Self::PARTITION);
		headers.remove_raw(Self::ROLLUP);
		headers.set_raw(Self::BINDING, self.binding.as_str());
		if let Some(partition) = &self.partition {
			headers.set_raw(Self::PARTITION, partition.to_string());
		}
		if let Some(rollup) = &self.rollup {
			headers.set_raw(Self::ROLLUP, rollup.as_str());
		}
	}

	/// The address `request` carries, removed from its headers so the
	/// answer sees the request as its caller sent it.
	///
	/// ## Errors
	/// Errors when `request` names no binding, so it was not sent by a
	/// [`DurableObjectStore`], or its partition does not parse.
	#[cfg_attr(
		not(all(target_arch = "wasm32", feature = "cloudflare")),
		allow(dead_code)
	)]
	pub(crate) fn take(request: &mut Request) -> Result<Self> {
		let headers = request.request_parts_mut().headers_mut();
		let binding = headers
			.remove_raw(Self::BINDING)
			.and_then(|values| values.into_iter().next())
			.ok_or_else(|| {
				bevyhow!(
					"a request to a Durable Object without `{}`: an object is \
					 reached through its `DurableObjectStore`",
					Self::BINDING
				)
			})?;
		let partition = headers
			.remove_raw(Self::PARTITION)
			.and_then(|values| values.into_iter().next())
			.map(|partition| PartitionId::parse(&partition))
			.transpose()?;
		let rollup = headers
			.remove_raw(Self::ROLLUP)
			.and_then(|values| values.into_iter().next())
			.map(SmolStr::from);
		Self::new(binding, partition).with_rollup(rollup).xok()
	}
}

#[cfg(all(test, feature = "sqlite", not(target_arch = "wasm32")))]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// Natively the declaration is a partition host: its table store lands on
	/// the entity and no blob store does, and each partition is a file under
	/// its directory.
	#[beet_core::test]
	async fn resolves_to_a_partition_host() {
		let dir = TempDir::new_ws().unwrap();
		let mut world = World::new();
		let entity = world
			.spawn(
				DurableObjectStore::new("TABLES").with_dir(dir.path().clone()),
			)
			.id();
		world.flush();
		let store = world.entity(entity).get::<TableStore>().unwrap().clone();
		world.entity(entity).contains::<BlobStore>().xpect_false();
		store.supports(Capability::AtomicApply).xpect_true();
		store
			.partition("lobby")
			.unwrap()
			.table::<table_test::NamedRow>()
			.put(table_test::NamedRow::new("k", 1))
			.await
			.unwrap();
		fs_ext::exists(dir.path().join("root/lobby.db"))
			.unwrap()
			.xpect_true();
	}

	/// Under remote access a declaration with a mount lands the signed client
	/// once its package's runtime key lands, whichever lands first, so a
	/// consumer resolving the package's tables reaches the mount through it.
	#[cfg(feature = "server")]
	#[beet_core::test(timeout_ms = 60_000)]
	async fn lands_its_mount_under_remote_access() {
		let dir = TempDir::new_ws().unwrap();
		let host = PartitionHost::new(dir.path().clone());
		let (url, keyring) =
			table_test::signed_mount(move |request: Request| {
				let host = host.clone();
				async move { host.serve(request).await }
			})
			.await;
		let mut world = (AsyncPlugin, StorePlugin).into_world();
		let root = world.spawn(PackageStore::root(BlobStore::temp())).id();
		// the store lands ahead of the key, which a remote attach lands later
		let tables = world.spawn((ChildOf(root), PackageTableStore)).id();
		DurableObjectStore::new("TABLES")
			.with_mount(Url::parse(&url).unwrap())
			.land(
				ServiceAccess::Remote,
				StageName::DEV,
				false,
				None,
				&mut world.entity_mut(tables),
			);
		let key = world.spawn((ChildOf(root), RuntimeKey::default())).id();
		world.flush();
		world.entity_mut(key).insert(keyring);
		world
			.entity_mut(tables)
			.run_async_then(async |entity| -> Result {
				let rows = PackageTableStore::resolve(&entity)
					.await?
					.partition("lobby")?
					.table::<table_test::NamedRow>();
				rows.put(table_test::NamedRow::new("k", 1)).await?;
				rows.get("k").await?.unwrap().value.xpect_eq(1);
				Ok(())
			})
			.await
			.unwrap();
	}

	/// Under remote access the declaration reaches its Worker's signed mount:
	/// its client exchanges with a local signed server standing in for one,
	/// and a declaration with no mount refuses naming the field.
	#[cfg(feature = "server")]
	#[beet_core::test(timeout_ms = 60_000)]
	async fn reaches_its_mount_signed() {
		let dir = TempDir::new_ws().unwrap();
		let host = PartitionHost::new(dir.path().clone());
		let (url, keyring) =
			table_test::signed_mount(move |request: Request| {
				let host = host.clone();
				async move { host.serve(request).await }
			})
			.await;
		let rows = TableStore::new(
			DurableObjectStore::new("TABLES")
				.with_mount(Url::parse(&url).unwrap())
				.remote_client(&StageName::DEV, keyring)
				.unwrap(),
		)
		.partition("lobby")
		.unwrap()
		.table::<table_test::NamedRow>();
		rows.put(table_test::NamedRow::new("k", 1)).await.unwrap();
		rows.get("k").await.unwrap().unwrap().value.xpect_eq(1);
		// another key is refused, typed
		TableStore::new(
			DurableObjectStore::new("TABLES")
				.with_mount(Url::parse(&url).unwrap())
				.remote_client(
					&StageName::DEV,
					RuntimeKeyring::memory("runtime-key").unwrap(),
				)
				.unwrap(),
		)
		.partition("lobby")
		.unwrap()
		.table::<table_test::NamedRow>()
		.get("k")
		.await
		.unwrap_err()
		.to_string()
		.xpect_contains("runtime key");
		DurableObjectStore::new("TABLES")
			.remote_client(
				&StageName::DEV,
				RuntimeKeyring::memory("runtime-key").unwrap(),
			)
			.unwrap_err()
			.to_string()
			.xpect_contains("declares no `mounts` entry for the stage `dev`");
	}

	/// A runtime reaches the mount its stage names, else the one naming no
	/// stage, and never another stage's.
	#[beet_core::test]
	fn mounts_by_stage() {
		let url = |host: &str| {
			Url::parse(&format!("https://{host}/_tables")).unwrap()
		};
		let store = DurableObjectStore::new("TABLES")
			.with_mount_at(url("example.org"), Some(StageName::PROD))
			.with_mount_at(url("dev.example.org"), Some(StageName::DEV));
		store
			.mount_at(&StageName::PROD)
			.xpect_eq(Some(&url("example.org")));
		store
			.mount_at(&StageName::DEV)
			.xpect_eq(Some(&url("dev.example.org")));
		let staging = StageName::parse("staging").unwrap();
		store.mount_at(&staging).xpect_none();
		store
			.with_mount(url("any.example.org"))
			.mount_at(&staging)
			.xpect_eq(Some(&url("any.example.org")));
	}

	/// A caller's own request naming an object, passed on by an action's
	/// route, reaches the object the Worker chose.
	#[beet_core::test]
	fn overrides_a_callers_address() {
		let address = |binding: &str, partition: Option<&str>| {
			DurableObjectAddress::new(
				binding,
				partition.map(|id| PartitionId::parse(id).unwrap()),
			)
		};
		for chosen in [address("TABLES", Some("ada")), address("TABLES", None)]
		{
			let mut request = Request::post("/count");
			address("OTHER", Some("bob"))
				.with_rollup(Some("PACKAGE".into()))
				.write(&mut request);
			chosen.write(&mut request);
			DurableObjectAddress::take(&mut request)
				.unwrap()
				.xpect_eq(chosen);
			request.headers().is_empty().xpect_true();
		}
	}

	/// The address crosses to the object in two headers the object strips,
	/// and a request carrying none is refused, as is a world's action.
	#[beet_core::test]
	async fn addresses_its_object() {
		let mut request = Request::post("/count");
		let address = DurableObjectAddress::new(
			"TABLES",
			PartitionId::parse("lobby").ok(),
		);
		address.write(&mut request);
		DurableObjectAddress::take(&mut request)
			.unwrap()
			.xpect_eq(address);
		request.headers().is_empty().xpect_true();
		// the declaration's own partition sends no partition header
		DurableObjectAddress::new("TABLES", None).write(&mut request);
		DurableObjectAddress::take(&mut request)
			.unwrap()
			.partition()
			.xpect_none();
		DurableObjectAddress::take(&mut request)
			.unwrap_err()
			.to_string()
			.xpect_contains("through its `DurableObjectStore`");
		DurableObjectWorld::call(&mut World::new(), Request::post("/count"))
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("no `DurableObjectAddress`");
	}
}
