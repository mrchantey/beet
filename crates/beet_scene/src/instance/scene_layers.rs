//! [`SceneLayers`]: every layer above what a package shows, laid over each
//! scene a runtime builds.
use crate::prelude::*;
use alloc::sync::Arc;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// The patches every layer above what a package shows lays over its scenes,
/// read from the [`Records`] each scene is built under
/// and held until a write moves them, so a scene built after the read lays
/// them over itself with no wait.
///
/// Over what a package shows (its release's scenes, or a branch's with its
/// author's patches laid over them, [`BranchPatches`]) lie, in order: an
/// author's patches entering an instance, which resolve with the document
/// that instance shows; the user's home, a record whose collection is a component
/// type's laying over every component of that type; and the package's
/// records, the user's space for the package and the session, each its own patches
/// and those entering the instance.
///
/// Each scene built, an [`Activation`] or a live page's [`TransientScene`],
/// is brought to what its layers show in place ([`LayeredScene`]), as the
/// scene editor brings every instance of a document to an edit: a
/// component a patch sets is applied where it stands, so nothing reloads
/// and no state is lost. A scene built before its layers were read shows
/// its package's scene and is held [`Loading`] until they land, so a settle,
/// and the render after it, waits for them.
///
/// A patch entering an instance is checked against the scene it is
/// rooted in once resolved: [shadowed](PatchStatus::Shadowed) where a patch
/// removed the instance, [orphaned](PatchStatus::Orphaned) where the scene
/// lacks it or it shows no document, and otherwise resolved with the
/// document it shows, so every patch has a status and none is dropped
/// unlisted. An inline record's row is its record's to read
/// ([`LayeredRecord`], [`Record::is_row_at`]), never laid over a scene.
#[derive(Debug, Default, Resource)]
pub struct SceneLayers {
	/// What each set of stores holds, by their layers and identities.
	reads: HashMap<LayersKey, LayerRead>,
	/// Moved by every read landing and every table store attached, so each
	/// built scene is laid again.
	epoch: u64,
	/// Each patch row raised as unreadable, by layer, key and version, so a
	/// read again raises it no more.
	raised: HashSet<(Layer, TableKey, Cid)>,
}

/// The stores a [`Records`] reads above the release, by layer and
/// identity.
type LayersKey = Vec<(Layer, usize)>;

/// What one set of stores holds above a package's own.
#[derive(Debug, Clone, Default)]
struct LayerRead {
	/// The read in flight, closed once it lands.
	reading: Option<async_channel::Receiver<()>>,
	/// Each layer's patches once read, an inline record's rows among them.
	patches: Option<Arc<Vec<LayerPatch>>>,
	/// The user's home's record of each collection asked, `None` where it holds
	/// none.
	home: HashMap<Nsid, Option<Value>>,
	/// The collections asked of the user's home and not yet answered.
	asking: HashSet<Nsid>,
	/// The stores read, which this goes with.
	stores: Vec<TableStoreLiveness>,
}

impl LayerRead {
	/// Whether every store read is still held, so something may ask again.
	fn is_held(&self) -> bool {
		self.stores.iter().all(TableStoreLiveness::is_held)
	}

	/// Whether a read of the patches is in flight.
	fn is_reading(&self) -> bool {
		self.reading
			.as_ref()
			.is_some_and(|reading| !reading.is_closed())
	}
}

/// What [`SceneLayers`] laid over the scene built on this entity, an
/// [`Activation`] or a live [`TransientScene`]: the scene its package
/// shows, the one it shows with every layer over it, and what became of
/// each patch.
#[derive(Debug, Clone, Component, Get)]
pub struct LayeredScene {
	/// The content id of the scene its package shows.
	base: Cid,
	/// The content id of what it shows, `base` where nothing lays over it.
	shown: Cid,
	/// The epoch of [`SceneLayers`] it was laid at.
	#[get(skip)]
	epoch: u64,
	/// Each patch reaching it, laid over it or entering an instance in it,
	/// with what became of it.
	statuses: Vec<LayeredPatch>,
}

/// One patch reaching a built scene, as [`LayeredScene`] lists it.
#[derive(Debug, Clone, PartialEq, Get)]
pub struct LayeredPatch {
	/// The layer holding it.
	#[get(copy)]
	layer: Layer,
	/// Its target as stored.
	target: SceneAddress,
	/// What became of it here.
	status: PatchStatus,
}

/// The scene built at one site, an activation's or a live page's.
struct BuiltAt {
	site: Entity,
	package: PackageKey,
	path: FwdPath,
	base: Cid,
}

/// The patches one built scene's layers lay over it, each beside the
/// target it was stored at, and the statuses of those entering an
/// instance within it, whose own scene lays them.
#[derive(Default)]
struct SiteLayers {
	layers: Vec<(Layer, Vec<(SceneAddress, ScenePatch)>)>,
	/// Patches entering an instance within, by the key of the instance.
	entering: Vec<(Layer, SceneAddress, EntityKey)>,
}

impl SceneLayers {
	/// Lay `patch` over a scene in the layer `subject`'s writes land in, the user's
	/// space or the session ([`Records::put_patch`]), then read that layer
	/// again, so every scene built under the same records shows it.
	///
	/// ## Errors
	/// Errors when nothing keeps `subject`'s records, and as the write
	/// does.
	pub async fn put_patch(
		subject: &AsyncEntity,
		patch: PatchRecord,
	) -> Result {
		let records = Self::records(subject).await?;
		records.put_patch(patch).await?;
		UserSaved::tell(subject, records.patch_place()).await;
		Self::read_written(subject.world(), records).await
	}

	/// Discard the patch at `target` from the layer `subject`'s writes land
	/// in, then read that layer again.
	///
	/// ## Errors
	/// Errors when nothing keeps `subject`'s records, and as the write
	/// does.
	pub async fn remove_patch(
		subject: &AsyncEntity,
		target: &SceneAddress,
	) -> Result {
		let records = Self::records(subject).await?;
		records.remove_patch(target).await?;
		Self::read_written(subject.world(), records).await
	}

	/// Lay what `change` makes of the patch at `target`, the place of
	/// `holder`, in the layer the user of `subject` writes there
	/// ([`Records::change_patch`]), then read that layer again.
	///
	/// ## Errors
	/// Errors when nothing keeps their records, and as the write does.
	pub async fn change_patch(
		subject: &AsyncEntity,
		holder: Entity,
		target: &SceneAddress,
		change: impl Fn(Option<PatchRecord>) -> Option<PatchRecord>,
	) -> Result {
		let records = Self::records_of(subject, holder).await?;
		records.change_patch(target, change).await?;
		UserSaved::tell(subject, records.patch_place()).await;
		Self::read_written(subject.world(), records).await
	}

	/// Write what `change` makes of the user's home record of `collection`, laid
	/// over every component of its type ([`Records::change_home`]), then read
	/// it again.
	///
	/// ## Errors
	/// Errors when nothing keeps `subject`'s records, and as the write
	/// does.
	pub async fn change_home(
		subject: &AsyncEntity,
		collection: &Nsid,
		change: impl Fn(Option<Value>) -> Option<Value>,
	) -> Result {
		let records = Self::records(subject).await?;
		records.change_home(collection, change).await?;
		Self::read_home_again(subject.world(), collection.clone()).await;
		OK
	}

	/// Drop every read of the user's home record of `collection`, so each scene asks again.
	async fn read_home_again(world: &AsyncWorld, collection: Nsid) {
		world
			.with(move |world: &mut World| {
				let mut layers = world.get_resource_or_init::<Self>();
				for read in layers.reads.values_mut() {
					read.home.remove(&collection);
				}
				layers.epoch += 1;
			})
			.await;
	}

	/// Read every layer again, for a write made around this cache, ie one
	/// arriving from another device.
	pub fn refresh(world: &mut World) {
		let mut layers = world.get_resource_or_init::<Self>();
		layers.reads.clear();
		layers.epoch += 1;
	}

	/// [`refresh`](Self::refresh) what is read of `stores` alone, so nobody
	/// else's pages wait on it.
	pub fn refresh_stores(world: &mut World, stores: &[TableStore]) {
		let mut layers = world.get_resource_or_init::<Self>();
		layers.reads.retain(|key, _| {
			!key.iter().any(|(_, held)| {
				stores.iter().any(|store| store.identity() == *held)
			})
		});
		layers.epoch += 1;
	}

	/// How many times what the layers hold has moved, so what is derived from
	/// them ([`set_of`](Self::set_of)) is derived again.
	pub fn epoch(world: &World) -> u64 {
		world
			.get_resource::<Self>()
			.map_or(0, |layers| layers.epoch)
	}

	/// The fields the user of `subject` set of the `component` on `holder`,
	/// those they set everywhere with this site's laid over them
	/// ([`UserReach`]), null where they set none, and `None` until the layers
	/// holding them have been read, asked for here where none is. The author's
	/// value is no part of it.
	///
	/// A `holder` no scene built, the global entity's own ie, has only what
	/// they set everywhere.
	pub fn set_of(
		world: &mut World,
		subject: Entity,
		holder: Entity,
		component: &DefId,
	) -> Option<Value> {
		let Some(records) = world.with_state::<RecordsQuery, _>(|query| {
			query.of_user(holder, subject)
		}) else {
			return Value::Null.xsome();
		};
		let site =
			UserFields::new(world, holder, component.clone(), UserReach::Site)
				.ok();
		let collection = component.collection();
		if Self::has_home(&records) {
			Self::ask_home(world, &records, vec![collection.clone()]);
		}
		if site.is_some() {
			Self::ask_patches(world, &records);
		}
		let layers = world.get_resource_or_init::<Self>();
		let read = layers.reads.get(&Self::key(&records));
		let mut fields = match Self::has_home(&records) {
			true => read?.home.get(&collection)?.clone().unwrap_or_default(),
			false => Value::Null,
		};
		if let Some(site) = site
			&& let Some(target) = site.target()
		{
			let patches = read?.patches.as_ref()?;
			for layer in [Layer::User, Layer::Session] {
				for held in patches.iter().filter(|held| {
					held.layer() == layer && held.patch().target() == target
				}) {
					if let PatchOp::Set(value) = held.patch().op() {
						fields.merge(value.clone());
					}
				}
			}
		}
		fields.xsome()
	}

	/// Read what [`set_of`](Self::set_of) answers of the `component` on
	/// `holder` where it is not held yet, for whoever waits on it, ie a
	/// surface before its first page.
	///
	/// ## Errors
	/// Errors as the reads do.
	pub async fn read_set(
		subject: &AsyncEntity,
		holder: Entity,
		component: &DefId,
	) -> Result {
		let Some(records) = Records::of_user(holder, subject).await? else {
			return OK;
		};
		let (world, collection) = (subject.world(), component.collection());
		let asked = (records.clone(), collection.clone());
		Self::wait_patches(world, &records).await;
		let has_home = world
			.with(move |world: &mut World| {
				let (records, collection) = asked;
				let read = world
					.get_resource_or_init::<Self>()
					.reads
					.get(&Self::key(&records))
					.cloned()
					.unwrap_or_default();
				!Self::has_home(&records) || read.home.contains_key(&collection)
			})
			.await;
		if !has_home {
			let value = records.home(&collection).await?;
			world
				.with(move |world: &mut World| {
					let mut layers = world.get_resource_or_init::<Self>();
					layers.read_mut(&records).home.insert(collection, value);
					layers.epoch += 1;
				})
				.await;
		}
		OK
	}

	/// System: read every layer and each record shown again each time another
	/// runtime of this origin writes its user's records ([`RecordsChannel`]),
	/// so a tab shows what another tab wrote. Outside a browser it listens for
	/// nothing: a native process hears of another by the files their tables are
	/// in (`tables_written`), and a Worker shares none.
	pub(crate) fn follow_other_runtimes(mut commands: Commands) {
		#[cfg(all(target_arch = "wasm32", feature = "std"))]
		commands.queue_async_local(async move |world: AsyncWorld| -> Result {
			let Some(mut written) = RecordsChannel::listen()? else {
				return OK;
			};
			// parked on another runtime's write, so a settle reads it idle
			while AsyncSpawner::idle(written.next()).await.is_some() {
				world.with(Self::follow).await;
			}
			OK
		});
		#[cfg(not(all(target_arch = "wasm32", feature = "std")))]
		let _ = &mut commands;
	}

	/// Observer: [`follow_other_runtimes`](Self::follow_other_runtimes) for a
	/// native process, whose user's tables another wrote.
	pub(crate) fn tables_written(_: On<TablesWritten>, mut commands: Commands) {
		commands.queue(Self::follow);
	}

	/// Read every layer and each record shown again, for a write made by
	/// another runtime.
	pub(super) fn follow(world: &mut World) {
		Self::refresh(world);
		LayeredRecord::follow(world);
	}

	/// The records `subject` writes, refused where nothing keeps them.
	async fn records(subject: &AsyncEntity) -> Result<Records> {
		Self::records_of(subject, subject.id()).await
	}

	/// The records the user of `subject` writes of `holder`, refused where
	/// nothing keeps them ([`Records::of_user`]).
	async fn records_of(
		subject: &AsyncEntity,
		holder: Entity,
	) -> Result<Records> {
		let id = subject.id();
		Records::of_user(holder, subject).await?.ok_or_else(|| {
			bevyhow!(
				"nothing keeps the records of {id}: designate a \
				 `UserTableStore`, or wrap it in a `SessionTableStore`"
			)
		})
	}

	/// Read the patches `records` holds again for a write made here, which
	/// whatever follows the layers reads again for.
	async fn read_written(world: &AsyncWorld, records: Records) -> Result {
		Self::read_again(world, records).await?;
		world
			.with(|world: &mut World| {
				world.get_resource_or_init::<Self>().set_changed();
			})
			.await;
		OK
	}

	/// Read the patches `records` holds again and lay them. What they hold
	/// was written before this was asked, so what follows the layers
	/// ([`RecordRows`]) has read it or is told of the write itself.
	async fn read_again(world: &AsyncWorld, records: Records) -> Result {
		// an inline record's rows among them, each scene telling its own
		let PatchRead {
			patches,
			unreadable,
			unlisted,
		} = records.read_patches().await;
		world
			.with(move |world: &mut World| {
				Self::raise_unreadable(world, unreadable);
				// the rest laid without it, and the failure said
				for layer in unlisted {
					world.handle_command_error::<Self>(bevyhow!("{layer}"));
				}
				let mut layers = world.get_resource_or_init::<Self>();
				let layers = layers.bypass_change_detection();
				let read = layers.read_mut(&records);
				read.patches = Some(Arc::new(patches));
				read.reading = None;
				layers.epoch += 1;
			})
			.await;
		OK
	}

	/// Raise each row read as no patch once, but one at an inline record's
	/// key, its record raising it as its own failure ([`RecordFailure`]).
	fn raise_unreadable(world: &mut World, unreadable: Vec<UnreadablePatch>) {
		// a record's key whether or not it is placed yet, its read of the
		// layers landing either side of this one
		let record_keys = world
			.query_once::<(Entity, &Record)>()
			.into_iter()
			.map(|(entity, record)| (entity, record.id.clone()))
			.collect::<Vec<_>>()
			.into_iter()
			.filter_map(|(entity, id)| {
				id.or_else(|| LayeredRecord::inline_id(world, entity))
			})
			.filter_map(|id| id.target())
			.map(|target| PatchRecord::rkey_of(&target, &None))
			.collect::<HashSet<_>>();
		for row in unreadable {
			let held = record_keys
				.iter()
				.any(|rkey| rkey.as_str() == row.key().as_str());
			let raised = (row.layer(), row.key().clone(), row.cid().clone());
			if held
				|| !world.get_resource_or_init::<Self>().raised.insert(raised)
			{
				continue;
			}
			world.handle_command_error::<Self>(bevyhow!(
				"the patch row `{}` in the {:?} layer is no patch, laid over \
				 no scene: {}",
				row.key(),
				row.layer(),
				row.message()
			));
		}
	}

	/// What is held of `records`' stores, forgetting what was read of any
	/// store that is gone, ie an ended session's.
	fn read_mut(&mut self, records: &Records) -> &mut LayerRead {
		let key = Self::key(records);
		if !self.reads.contains_key(&key) {
			self.reads.retain(|_, read| read.is_held());
		}
		self.reads.entry(key).or_insert_with(|| LayerRead {
			stores: records
				.stores()
				.into_iter()
				.map(|(_, store)| store.liveness())
				.collect(),
			..default()
		})
	}

	/// The key `records`' reads are held under.
	fn key(records: &Records) -> LayersKey {
		records
			.stores()
			.into_iter()
			.map(|(layer, store)| (layer, store.identity()))
			.collect()
	}

	/// Lay every layer over each scene built since, or built before what it
	/// reads moved: the system [`SceneStorePlugin`] runs each [`RecordSync`]
	/// pass, so a settle lays what it waits for.
	pub(crate) fn lay(world: &mut World) {
		world.init_resource::<Self>();
		// a table store attaching may be a layer a scene reads
		let attached = world
			.query_filtered::<(), Added<TableStore>>()
			.iter(world)
			.next()
			.is_some();
		if attached {
			world.resource_mut::<Self>().epoch += 1;
		}
		let epoch = world.resource::<Self>().epoch;
		let built = Self::built(world)
			.into_iter()
			.filter(|built| {
				world.get::<LayeredScene>(built.site).is_none_or(|layered| {
					layered.base != built.base || layered.epoch != epoch
				})
			})
			.collect::<Vec<_>>();
		for built in built {
			// laying a scene above may have removed or rebuilt this one
			if Self::base_of(world, built.site).as_ref() != Some(&built.base) {
				continue;
			}
			if let Err(err) = Self::lay_site(world, &built, epoch) {
				world.handle_command_error::<Self>(err);
			}
		}
	}

	/// Every scene built in `world`, an activation's or a live page's.
	fn built(world: &mut World) -> Vec<BuiltAt> {
		let mut built = world
			.query::<(Entity, &Activation)>()
			.iter(world)
			.map(|(site, activation)| BuiltAt {
				site,
				package: activation.package.clone(),
				path: activation.path.clone(),
				base: activation.cid.clone(),
			})
			.collect::<Vec<_>>();
		built.extend(
			world.query::<(Entity, &TransientScene)>().iter(world).map(
				|(site, scene)| BuiltAt {
					site,
					package: scene.package.clone(),
					path: scene.path.clone(),
					base: scene.cid.clone(),
				},
			),
		);
		built
	}

	/// The content id of the scene its package shows at `site`, `None`
	/// where none is built there.
	fn base_of(world: &World, site: Entity) -> Option<Cid> {
		let entity = world.get_entity(site).ok()?;
		entity
			.get::<Activation>()
			.map(|activation| activation.cid.clone())
			.or_else(|| {
				entity
					.get::<TransientScene>()
					.map(|scene| scene.cid.clone())
			})
	}

	/// Lay the layers of the scene built at `built.site` over it, where
	/// they are read, asking for what is not.
	fn lay_site(world: &mut World, built: &BuiltAt, epoch: u64) -> Result {
		let Some(base) =
			world.get_resource::<PrefabCache>().and_then(|cache| {
				cache.get(&built.package, &built.path, &built.base)
			})
		else {
			return OK;
		};
		// a Durable Object's world answers partition actions and shows no
		// scene to anyone, and its table stores refuse it by design
		let records = match world.contains_resource::<DurableObjectWorld>() {
			true => None,
			false => world
				.with_state::<RecordsQuery, _>(|query| query.of(built.site)),
		};
		let linked = world
			.with_state::<LinkedPackageQuery, _>(|query| query.get(built.site))
			.ok()
			.filter(|linked| linked.key() == built.package);
		// the layers read, or a read asked for and this scene left for it
		let (patches, home) = match &records {
			Some(records) => {
				let read = Self::read_for(world, records, base.body());
				if let Ok(mut site) = world.get_entity_mut(built.site) {
					match read {
						Some(_) => Loading::release::<Self>(&mut site),
						None => Loading::hold::<Self>(&mut site),
					}
				}
				match read {
					Some(read) => read,
					None => return OK,
				}
			}
			None => (Arc::default(), HashMap::default()),
		};
		let chain = SceneTarget::chain(world, built.site);
		if let Some(records) = &records {
			Self::recheck_orphans(world, records, built, &chain, &patches);
		}
		let site_layers = SiteLayers::collect(
			&built.path,
			&chain,
			linked.as_ref().map(|linked| linked.package().patches()),
			&patches,
			&home,
			base.body(),
		);
		site_layers.show(world, built, &base, epoch)
	}

	/// Ask for the scene built, and each it sits in, to be checked for inline
	/// records it no longer has ([`RecordOrphans`]), where a row names one.
	fn recheck_orphans(
		world: &mut World,
		records: &Records,
		built: &BuiltAt,
		chain: &[(FwdPath, EntityKey)],
		patches: &[LayerPatch],
	) {
		let inline = Record::inline_def();
		let named = patches
			.iter()
			.map(|patch| patch.patch().target())
			.filter(|target| target.def() == Some(&inline))
			.filter_map(|target| BranchPatches::document_of(target).ok())
			.collect::<HashSet<_>>();
		let Some(mut orphans) = world
			.get_resource_mut::<RecordOrphans>()
			.filter(|_| !named.is_empty())
		else {
			return;
		};
		for path in core::iter::once(&built.path)
			.chain(chain.iter().map(|(outer, _)| outer))
			.filter(|path| named.contains(*path))
		{
			orphans.recheck(DocPath::from(path.clone()), records);
		}
	}

	/// What `records`' stores hold for a scene of `body`, asking for what
	/// is not read yet: `None` while anything it needs is in flight.
	fn read_for(
		world: &mut World,
		records: &Records,
		body: &SceneBody,
	) -> Option<(Arc<Vec<LayerPatch>>, HashMap<Nsid, Value>)> {
		Self::ask_home(world, records, Self::home_collections(body, records));
		// asking is no change of what is read, so nothing following the layers
		// reads again for it
		Self::ask_patches(world, records);
		let mut layers = world.resource_mut::<Self>();
		let read = layers.bypass_change_detection().read_mut(records);
		let ready = read.patches.clone().filter(|_| read.asking.is_empty());
		let home = read
			.home
			.iter()
			.filter_map(|(collection, value)| {
				value.clone().map(|value| (collection.clone(), value))
			})
			.collect::<HashMap<_, _>>();
		ready.map(|patches| (patches, home))
	}

	/// Ask for the patches `records` holds, where they are neither read nor
	/// asked for.
	fn ask_patches(world: &mut World, records: &Records) {
		let mut layers = world.get_resource_or_init::<Self>();
		// no change of what is read, as in `read_for`
		let read = layers.bypass_change_detection().read_mut(records);
		if read.patches.is_some() || read.is_reading() {
			return;
		}
		let (landed, reading) = async_channel::bounded(1);
		read.reading = Some(reading);
		let records = records.clone();
		world.run_async_local(async move |world: AsyncWorld| -> Result {
			// dropped once the read lands, telling whoever waits
			let _landed = landed;
			Self::read_again(&world, records).await
		});
	}

	/// Wait until the patches `records` holds are read, by the read already in
	/// flight where there is one.
	async fn wait_patches(world: &AsyncWorld, records: &Records) {
		loop {
			let records = records.clone();
			let reading = world
				.with(move |world: &mut World| {
					Self::ask_patches(world, &records);
					let mut layers = world.resource_mut::<Self>();
					let read =
						layers.bypass_change_detection().read_mut(&records);
					match read.patches {
						Some(_) => None,
						None => read.reading.clone(),
					}
				})
				.await;
			let Some(reading) = reading else {
				return;
			};
			// closed as the read lands, then looked at again, what is held
			// having been dropped meanwhile by a refresh
			reading.recv().await.ok();
		}
	}

	/// Whether `records` reads its user's home.
	fn has_home(records: &Records) -> bool {
		records
			.stores()
			.iter()
			.any(|(layer, _)| *layer == Layer::Home)
	}

	/// Ask the home `records` reads for its record of each of `wanted` not
	/// asked for yet.
	fn ask_home(world: &mut World, records: &Records, wanted: Vec<Nsid>) {
		let mut layers = world.get_resource_or_init::<Self>();
		// no change of what is read, as in `read_for`
		let read = layers.bypass_change_detection().read_mut(records);
		let ask = wanted
			.into_iter()
			.filter(|collection| {
				!read.home.contains_key(collection)
					&& !read.asking.contains(collection)
			})
			.collect::<Vec<_>>();
		if ask.is_empty() {
			return;
		}
		read.asking.extend(ask.iter().cloned());
		let records = records.clone();
		world.run_async_local(async move |world: AsyncWorld| -> Result {
			let mut answered = Vec::new();
			let mut failures = Vec::new();
			for collection in ask {
				// one unread lays nothing, and the failure is said
				let value = match records.home(&collection).await {
					Ok(value) => value,
					Err(err) => {
						failures.push(err);
						None
					}
				};
				answered.push((collection, value));
			}
			world
				.with(move |world: &mut World| {
					for err in failures {
						world.handle_command_error::<Self>(err);
					}
					let mut layers = world.resource_mut::<Self>();
					let layers = layers.bypass_change_detection();
					let read = layers.read_mut(&records);
					for (collection, value) in answered {
						read.asking.remove(&collection);
						read.home.insert(collection, value);
					}
					layers.epoch += 1;
				})
				.await;
			OK
		});
	}

	/// The collection of each component type `body` holds, which a record
	/// of the user's home may lay over: none where no home is read.
	fn home_collections(body: &SceneBody, records: &Records) -> Vec<Nsid> {
		if !Self::has_home(records) {
			return Vec::new();
		}
		let inline = Record::inline_def();
		body.entities
			.values()
			.chain(core::iter::once(&body.resources))
			.flat_map(|components| components.keys())
			.filter_map(|key| DefId::parse(key).ok())
			.filter(|def| *def != inline)
			.map(|def| def.collection())
			.collect::<HashSet<_>>()
			.into_iter()
			.collect()
	}
}

impl SiteLayers {
	/// Every patch the layers lay over the scene of `path`, built at the
	/// end of `chain`: an author's entering it from a scene it sits in
	/// (`branch`), the user's home's over each component of a type it holds a
	/// record of, and each read layer's own and entering ones. Within a
	/// layer the document's own come first and an entering one after, the
	/// outermost last, so the patch naming this one instance most exactly
	/// wins.
	fn collect(
		path: &FwdPath,
		chain: &[(FwdPath, EntityKey)],
		branch: Option<&BranchPatches>,
		patches: &[LayerPatch],
		home: &HashMap<Nsid, Value>,
		body: &SceneBody,
	) -> Self {
		let mut site = Self::default();
		// an author's own are already in the scene the package shows
		let mut author = Vec::new();
		if let Some(branch) = branch {
			for (outer, _) in chain {
				for stored in branch.of(outer) {
					author.push(stored.patch().clone());
				}
			}
		}
		site.add(Layer::Release, path, chain, body, author.iter(), false);
		site.layers
			.push((Layer::Home, Self::home(path, home, body)));
		for layer in [Layer::Package, Layer::User, Layer::Session] {
			let held = patches
				.iter()
				.filter(|patch| patch.layer() == layer)
				.map(LayerPatch::patch);
			site.add(layer, path, chain, body, held, true);
		}
		site
	}

	/// Add `layer`'s patches reaching the scene of `path`, its own where
	/// `own` asks, each entering it through `chain` with its steps
	/// stripped, and note each entering an instance within it.
	fn add<'a>(
		&mut self,
		layer: Layer,
		path: &FwdPath,
		chain: &[(FwdPath, EntityKey)],
		body: &SceneBody,
		patches: impl Iterator<Item = &'a PatchRecord>,
		own: bool,
	) {
		let document = DocPath::from(path.clone());
		let inline = Record::inline_def();
		// by how many steps each reaches it, its own at none
		let mut reaching = Vec::<(usize, SceneAddress, ScenePatch)>::new();
		for record in patches {
			let target = record.target();
			let Ok(scene) = BranchPatches::document_of(target) else {
				continue;
			};
			let place = target.place();
			// how many instances it enters before this scene: none where it
			// is rooted here, or each of the last `depth` of `chain`
			let depth = (0..=chain.len()).find(|depth| match *depth {
				0 => scene == *path,
				depth => {
					let steps = &chain[chain.len() - depth..];
					scene == steps[0].0
						&& place.len() > depth
						&& place
							.iter()
							.zip(steps)
							.all(|(step, (_, key))| step == key)
				}
			});
			let Some(depth) = depth else {
				continue;
			};
			if let [first, _, ..] = &place[depth..] {
				// entering an instance within, whose own scene lays it
				self.entering.push((layer, target.clone(), first.clone()));
				continue;
			}
			if depth == 0 && !own {
				continue;
			}
			// an inline record's row, its record's to read
			if target.def() == Some(&inline)
				&& place[depth..]
					.first()
					.is_some_and(|key| Record::is_row_at(body, key))
			{
				continue;
			}
			let patch = match depth {
				0 => ScenePatch::try_from(record.clone()),
				depth => ScenePatch::entering(record, depth, document.clone()),
			};
			if let Ok(patch) = patch {
				reaching.push((depth, target.clone(), patch));
			}
		}
		reaching.sort_by_key(|(depth, _, _)| *depth);
		self.layers.push((
			layer,
			reaching
				.into_iter()
				.map(|(_, target, patch)| (target, patch))
				.collect(),
		));
	}

	/// The user's home's set over each component of `body` whose type's collection
	/// it holds a record of, its resources among them.
	fn home(
		path: &FwdPath,
		home: &HashMap<Nsid, Value>,
		body: &SceneBody,
	) -> Vec<(SceneAddress, ScenePatch)> {
		if home.is_empty() {
			return Vec::new();
		}
		let document = DocPath::from(path.clone());
		let over = |place: Option<&EntityKey>, key: &SmolStr| {
			let def = DefId::parse(key).ok()?;
			let value = home.get(&def.collection())?;
			let target = SceneAddress::of_component(def)
				.with_place(place.cloned())
				.with_scene(document.clone());
			ScenePatch::new(target.clone(), PatchOp::Set(value.clone()))
				.ok()
				.map(|patch| (target, patch))
		};
		body.resources
			.keys()
			.filter_map(|key| over(None, key))
			.chain(body.entities.iter().flat_map(|(entity, components)| {
				components
					.keys()
					.filter_map(|key| over(Some(entity), key))
					.collect::<Vec<_>>()
			}))
			.collect()
	}

	/// Bring the scene built at `built.site` to what these layers show over
	/// `base`, the prefab its package shows, and record what became of
	/// each patch.
	fn show(
		self,
		world: &mut World,
		built: &BuiltAt,
		base: &Arc<InstancePrefab>,
		epoch: u64,
	) -> Result {
		let layers = self
			.layers
			.iter()
			.map(|(_, patches)| {
				patches.iter().map(|(_, patch)| patch.clone()).collect()
			})
			.collect::<Vec<Vec<ScenePatch>>>();
		let shown = ResolveCache::shown(&built.base, &layers);
		// a scene no patch reaches shows its package's unresolved
		let resolved = (shown != built.base).then(|| {
			ResolveCache::resolve_in(world, &built.base, base.body(), &layers)
		});
		let mut statuses = Vec::new();
		if let Some(resolved) = &resolved {
			for ((layer, patches), layer_statuses) in
				self.layers.iter().zip(resolved.statuses())
			{
				for ((target, _), status) in patches.iter().zip(layer_statuses)
				{
					statuses.push(LayeredPatch {
						layer: *layer,
						target: target.clone(),
						status: status.clone(),
					});
				}
			}
		}
		let shown_body = resolved
			.as_ref()
			.map_or(base.body(), |resolved| resolved.body());
		for (layer, target, key) in self.entering {
			if let Err(status) =
				ResolvedScene::instance_in(shown_body, base.body(), &key)
			{
				statuses.push(LayeredPatch {
					layer,
					target,
					status,
				});
			}
		}
		let showing = world
			.get::<LayeredScene>(built.site)
			.filter(|layered| layered.base == built.base)
			.map(|layered| layered.shown.clone())
			.unwrap_or_else(|| built.base.clone());
		if showing != shown {
			let from = world
				.resource::<PrefabCache>()
				.get(&built.package, &built.path, &showing)
				.unwrap_or_else(|| base.clone());
			let held = world.resource::<PrefabCache>().get(
				&built.package,
				&built.path,
				&shown,
			);
			let to = match (held, &resolved) {
				(Some(held), _) => held,
				(None, None) => base.clone(),
				(None, Some(resolved)) => {
					let mut prefab = InstancePrefab::new(
						world,
						built.package.clone(),
						built.path.clone(),
						shown.clone(),
						Arc::new(resolved.body().clone()),
					)?;
					if let Some(positions) = base.positions() {
						prefab = prefab.with_positions(positions.clone());
					}
					world.resource_mut::<PrefabCache>().insert(prefab)
				}
			};
			ScenePlan::show(world, built.site, from.body(), &to)?;
			// what its package shows stays its activation's, so a change
			// to it reloads as any other
			if let Some(mut activation) =
				world.get_mut::<Activation>(built.site)
			{
				activation.cid = built.base.clone();
			}
		}
		// a reload may have stood a fresh root up in its place
		if let Ok(mut site) = world.get_entity_mut(built.site) {
			site.insert(LayeredScene {
				base: built.base.clone(),
				shown,
				epoch,
				statuses,
			});
		}
		OK
	}
}

#[cfg(test)]
pub(super) mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	#[derive(Debug, Default, Clone, PartialEq, Component, Reflect)]
	#[reflect(Component, Default)]
	pub(crate) struct Hue {
		pub hue: u32,
		pub depth: u32,
	}

	/// Runtime state beside a component, so an untouched one proves a
	/// layer applies in place.
	#[derive(Debug, Default, Clone, PartialEq, Component)]
	struct Ticks(u32);

	pub(crate) const MAIN: &str = "<main><a {Hue{hue:1,depth:2}}/></main>";
	/// The key of the entity [`MAIN`] holds a [`Hue`] on.
	pub(crate) const A: &str = "0/a.0";

	pub(crate) fn tables() -> TableStore {
		TableStore::new(InMemoryTableStore::new())
	}

	/// A world reflecting [`Hue`], with nothing loaded.
	fn hue_world() -> World {
		let mut app = App::new();
		app.add_plugins((AsyncPlugin, RecordPlugin, SceneStorePlugin))
			.register_type::<Hue>();
		core::mem::take(app.world_mut())
	}

	/// How many edits each process saves.
	#[cfg(all(unix, feature = "compile"))]
	const EDITS: u32 = 40;
	/// The component both processes edit.
	#[cfg(all(unix, feature = "compile"))]
	const EDITED: &str = "main.bsx#0/a.0/org.beet.scene#hue";

	/// The package in `dir` as a launch serving nothing opens it.
	#[cfg(all(unix, feature = "compile"))]
	async fn open_editor(dir: &AbsPath) -> (DocParsers, LinkedPackage) {
		let store = BlobStore::new(FsStore::new(dir.clone()));
		let mut world = hue_world();
		let parsers = DocParsers::of(&world).clone();
		let (pds, lock) = PackageLoader::shared_pds(&store).await.unwrap();
		let linked = SourceCompile::new(
			PackageCompiler::of_world(&mut world, pds),
			store,
			fwd_path!("main.bsx"),
			BlobCache::new(BlobStore::temp()),
		)
		.with_lock(lock)
		.link()
		.await
		.unwrap();
		(parsers, linked)
	}

	/// Save [`EDITS`] edits to `field` of [`EDITED`], each of which must still
	/// be there as it returns: no other process edits that field.
	#[cfg(all(unix, feature = "compile"))]
	async fn save_edits(
		parsers: &DocParsers,
		linked: &LinkedPackage,
		field: &str,
	) {
		for edit in 1..=EDITS {
			let mut set = Map::default();
			set.insert(field, edit);
			linked
				.put_patch(
					parsers,
					hue_patch(EDITED, PatchOp::Set(Value::Map(set))),
				)
				.await
				.unwrap();
			saved(linked, field).await.xpect_eq(Some(edit));
		}
	}

	/// What the patch kept at [`EDITED`] sets `field` to.
	#[cfg(all(unix, feature = "compile"))]
	async fn saved(linked: &LinkedPackage, field: &str) -> Option<u32> {
		BranchPatches::read(linked.loader().pds(), &BranchName::MAIN)
			.await
			.unwrap()
			.of(&fwd_path!("main.bsx"))
			.iter()
			.find_map(|stored| match stored.patch().op() {
				PatchOp::Set(set) => {
					set.get(field)?.as_u64().ok().map(|value| value as u32)
				}
				_ => None,
			})
	}

	/// Two processes running one package, neither serving it, each save edits
	/// to the same component, and every edit of both is kept.
	///
	/// REGRESSION: each read the patch, merged its own field over it and held
	/// the package for the write alone, so the later write put back what the
	/// earlier had replaced.
	#[cfg(all(unix, feature = "compile"))]
	#[beet_core::test(timeout_ms = 120_000)]
	async fn processes_keep_each_others_edits() {
		let dir = TempDir::new().unwrap();
		fs_ext::write(dir.join("main.bsx"), MAIN).unwrap();
		let (parsers, linked) = open_editor(dir.path()).await;
		// a patch is there to merge over before either races the other
		linked
			.put_patch(
				&parsers,
				hue_patch(
					EDITED,
					PatchOp::Set(value!({ "hue": 0, "depth": 0 })),
				),
			)
			.await
			.unwrap();
		let mut other = process_ext::this_test(["second_editor", "--ignored"])
			.unwrap()
			.env(SECOND_EDITOR, dir.path().as_str())
			.stdout(std::process::Stdio::piped())
			.stderr(std::process::Stdio::piped())
			.spawn()
			.unwrap();
		// neither starts before the other can race it
		while !fs_ext::exists(dir.join(SECOND_READY)).unwrap() {
			other.try_wait().unwrap().xpect_none();
			time_ext::sleep(Duration::from_millis(5)).await;
		}
		save_edits(&parsers, &linked, "hue").await;
		let other = other.wait_with_output().unwrap();
		if !other.status.success() {
			panic!("{}", String::from_utf8_lossy(&other.stdout));
		}
		saved(&linked, "hue").await.xpect_eq(Some(EDITS));
		saved(&linked, "depth").await.xpect_eq(Some(EDITS));
	}

	/// Where [`second_editor`] is told its package's directory.
	#[cfg(all(unix, feature = "compile"))]
	const SECOND_EDITOR: &str = "BEET_TEST_SECOND_EDITOR";

	/// The file [`second_editor`] writes in it once it has the package open.
	#[cfg(all(unix, feature = "compile"))]
	const SECOND_READY: &str = "second-ready";

	/// The other process of the test above, run by it alone.
	#[cfg(all(unix, feature = "compile"))]
	#[beet_core::test(timeout_ms = 120_000)]
	#[ignore = "the second process of `processes_keep_each_others_edits`"]
	async fn second_editor() {
		let Ok(dir) = env_ext::var(SECOND_EDITOR) else {
			return;
		};
		let (parsers, linked) =
			open_editor(&AbsPath::new(dir.as_str()).unwrap()).await;
		fs_ext::write(
			AbsPath::new(dir.as_str()).unwrap().join(SECOND_READY),
			"",
		)
		.unwrap();
		save_edits(&parsers, &linked, "depth").await;
	}

	/// A launch beside a real process compiling the package again and again
	/// reads a whole form each time, every scene it names there to load.
	#[cfg(all(unix, feature = "compile"))]
	#[beet_core::test(timeout_ms = 120_000)]
	async fn a_launch_reads_a_whole_form_beside_a_compile() {
		let dir = TempDir::new().unwrap();
		fs_ext::write(dir.join("main.bsx"), MAIN).unwrap();
		let (_, first) = open_editor(dir.path()).await;
		let (name, variant) = (
			first.package().package().name.clone(),
			first.package().variant().clone(),
		);
		drop(first);
		let mut other = process_ext::this_test(["compiler", "--ignored"])
			.unwrap()
			.env(SECOND_EDITOR, dir.path().as_str())
			.stdout(std::process::Stdio::piped())
			.stderr(std::process::Stdio::piped())
			.spawn()
			.unwrap();
		let mut forms = HashSet::<Cid>::default();
		while other.try_wait().unwrap().is_none() {
			let store = BlobStore::new(FsStore::new(dir.path().clone()));
			let (pds, _lock) = PackageLoader::shared_pds(&store).await.unwrap();
			let loader =
				PackageLoader::new(pds.package_space(name.as_str()).unwrap());
			let linked =
				LinkedPackage::open(loader, &name, &variant).await.unwrap();
			for (path, scene) in linked.package().files().scenes() {
				linked
					.loader()
					.blob(&scene.record.body, path)
					.await
					.unwrap();
			}
			forms.insert(linked.package().record().cid.clone());
			if forms.len() > 1 {
				fs_ext::write(dir.join(RACED), "").unwrap();
			}
		}
		let other = other.wait_with_output().unwrap();
		if !other.status.success() {
			panic!("{}", String::from_utf8_lossy(&other.stdout));
		}
	}

	/// The file a launch writes once it has read more than one form of what
	/// [`compiler`] compiles.
	#[cfg(all(unix, feature = "compile"))]
	const RACED: &str = "raced";

	/// The other process of the test above, run by it alone.
	#[cfg(all(unix, feature = "compile"))]
	#[beet_core::test(timeout_ms = 120_000)]
	#[ignore = "the second process of `a_launch_reads_a_whole_form_beside_a_compile`"]
	async fn compiler() {
		let Ok(dir) = env_ext::var(SECOND_EDITOR) else {
			return;
		};
		let dir = AbsPath::new(dir.as_str()).unwrap();
		// until a launch has read more than one form, however slow it is
		let raced = || fs_ext::exists(dir.join(RACED)).unwrap();
		for hue in (2..).take_while(|hue| *hue < EDITS || !raced()) {
			fs_ext::write(
				dir.join("main.bsx"),
				MAIN.replace("hue:1", &format!("hue:{hue}")),
			)
			.unwrap();
			open_editor(&dir).await;
		}
	}

	/// A source store of `documents`.
	async fn source(documents: &[(&str, &str)]) -> BlobStore {
		let store = BlobStore::temp();
		for (path, text) in documents {
			store
				.insert(&FwdPath::new(*path).unwrap(), text.to_string())
				.await
				.unwrap();
		}
		store
	}

	/// A world of `documents`, `main.bsx` built onto a root.
	pub(crate) async fn load(documents: &[(&str, &str)]) -> (World, Entity) {
		load_with(documents, |_, _| {}).await
	}

	/// [`load`], `setup` run over the world and the root before the build.
	async fn load_with(
		documents: &[(&str, &str)],
		setup: impl FnOnce(&mut World, Entity),
	) -> (World, Entity) {
		let mut world = hue_world();
		let root = world.spawn_empty().id();
		setup(&mut world, root);
		build_onto(&mut world, documents, root).await;
		(world, root)
	}

	/// The package of `documents` compiled and its `main.bsx` built onto
	/// `root`, settled.
	pub(crate) async fn build_onto(
		world: &mut World,
		documents: &[(&str, &str)],
		root: Entity,
	) {
		let store = source(documents).await;
		world
			.run_async_local_then(async move |world| {
				LinkedPackage::compile(
					&world,
					&store,
					&fwd_path!("main.bsx"),
					BlobCache::new(BlobStore::temp()),
				)
				.await?
				.build_entry(&world, root)
				.await
			})
			.await
			.unwrap();
		AsyncRunner::settle_async_tasks(world).await;
	}

	/// The entity built for `key` in the scene of `path`.
	pub(crate) fn entity(world: &mut World, path: &str, key: &str) -> Entity {
		world
			.query_once::<&Activation>()
			.into_iter()
			.find(|activation| activation.path.as_str() == path)
			.unwrap()
			.keys
			.world(EntityKey::parse(key).unwrap())
			.unwrap()
	}

	/// The [`Hue`] built for `key` in `main.bsx`.
	pub(crate) fn hue(world: &mut World, key: &str) -> Hue {
		let entity = entity(world, "main.bsx", key);
		world.get::<Hue>(entity).unwrap().clone()
	}

	/// The hue of each card built, in order.
	fn card_hues(world: &mut World) -> Vec<u32> {
		let mut hues = world
			.query_once::<&Activation>()
			.iter()
			.filter(|activation| activation.path.as_str() == "Card.bsx")
			.filter_map(|activation| activation.keys.world(EntityKey::ROOT))
			.collect::<Vec<_>>()
			.into_iter()
			.map(|root| world.get::<Hue>(root).unwrap().hue)
			.collect::<Vec<_>>();
		hues.sort();
		hues
	}

	fn hue_patch(target: &str, op: PatchOp) -> PatchRecord {
		PatchRecord::new(
			SceneAddress::parse(target, AddressRoot::Scene).unwrap(),
			op,
		)
	}

	/// Run `func` with the async entity of `subject`, then settle.
	pub(crate) async fn with_entity<Fut: 'static + Future<Output = Result>>(
		world: &mut World,
		subject: Entity,
		func: impl 'static + Send + FnOnce(AsyncEntity) -> Fut,
	) {
		world
			.run_async_local_then(async move |world| {
				func(world.entity(subject)).await
			})
			.await
			.unwrap();
		AsyncRunner::settle_async_tasks(world).await;
	}

	/// A Durable Object's world builds its scenes reading no layer, its
	/// table stores refusing every read by design.
	///
	/// REGRESSION: the object's world read the package's patches through
	/// its own refusing store as its entry built, failing every partition
	/// action.
	#[beet_core::test]
	async fn an_object_world_reads_no_layer() {
		let refusing = FaultyTableStore::new(InMemoryTableStore::new())
			.with_fault(TableOp::Get, TableFault::Unavailable)
			.with_fault(TableOp::Scan, TableFault::Unavailable);
		let (mut world, _root) = load_with(&[("main.bsx", MAIN)], {
			let refusing = refusing.clone();
			move |world, root| {
				world.insert_resource(DurableObjectWorld);
				world
					.entity_mut(root)
					.insert((TableStore::new(refusing), SessionTableStore));
			}
		})
		.await;
		hue(&mut world, A).xpect_eq(Hue { hue: 1, depth: 2 });
		(refusing.calls(TableOp::Get) + refusing.calls(TableOp::Scan))
			.xpect_eq(0);
	}

	/// A session's patch shows in place, beside the runtime state of what
	/// it sets, and discarding it shows the package's scene again.
	#[beet_core::test]
	async fn lays_a_session_patch_in_place() {
		let (mut world, root) = load(&[("main.bsx", MAIN)]).await;
		world.entity_mut(root).insert((tables(), SessionTableStore));
		let a = entity(&mut world, "main.bsx", A);
		world.entity_mut(a).insert(Ticks(5));
		let target = "main.bsx#0/a.0/org.beet.scene#hue";
		with_entity(&mut world, root, async move |root| {
			SceneLayers::put_patch(
				&root,
				hue_patch(target, PatchOp::Set(value!({ "hue": 300 }))),
			)
			.await
		})
		.await;
		hue(&mut world, A).xpect_eq(Hue { hue: 300, depth: 2 });
		world.get::<Ticks>(a).unwrap().clone().xpect_eq(Ticks(5));
		let layered = world.get::<LayeredScene>(root).unwrap();
		(layered.shown() != layered.base()).xpect_true();
		layered
			.statuses()
			.iter()
			.map(|patch| (patch.layer(), patch.status().clone()))
			.collect::<Vec<_>>()
			.xpect_eq(vec![(Layer::Session, PatchStatus::Applied)]);

		with_entity(&mut world, root, async move |root| {
			let target = SceneAddress::parse(target, AddressRoot::Scene)?;
			SceneLayers::remove_patch(&root, &target).await
		})
		.await;
		hue(&mut world, A).xpect_eq(Hue { hue: 1, depth: 2 });
		world.get::<Ticks>(a).unwrap().clone().xpect_eq(Ticks(5));
		let layered = world.get::<LayeredScene>(root).unwrap();
		layered.shown().clone().xpect_eq(layered.base().clone());
	}

	/// A page with a patch laid over it keeps both the scene it was built from
	/// and the one it shows, though its package has moved on from them, and
	/// loses them with the page.
	#[beet_core::test]
	async fn a_patched_page_keeps_its_scenes() {
		let (mut world, root) = load(&[("main.bsx", MAIN)]).await;
		world.entity_mut(root).insert((tables(), SessionTableStore));
		with_entity(&mut world, root, async move |root| {
			let target = "main.bsx#0/a.0/org.beet.scene#hue";
			let set = PatchOp::Set(value!({ "hue": 300 }));
			SceneLayers::put_patch(&root, hue_patch(target, set)).await
		})
		.await;
		let layered = world.get::<LayeredScene>(root).unwrap().clone();
		let package = world.get::<LinkedPackage>(root).unwrap().key();
		let path = fwd_path!("main.bsx");
		// a version nothing shows, beside the two the page does
		let unshown = Cid::raw(b"unshown");
		let prefab = world
			.resource::<PrefabCache>()
			.get(&package, &path, layered.base())
			.unwrap()
			.shown_as(unshown.clone());
		world.resource_mut::<PrefabCache>().insert(prefab);
		// the page alone names its scenes
		world.entity_mut(root).remove::<LinkedPackage>();
		let versions =
			[layered.base().clone(), layered.shown().clone(), unshown];
		let replaced = HashSet::from_iter([(package.clone(), path.clone())]);
		let held = |world: &mut World| {
			PrefabCache::drop_replaced(world, &replaced);
			let cache = world.resource::<PrefabCache>();
			versions
				.each_ref()
				.map(|cid| cache.get(&package, &path, cid).is_some())
		};
		held(&mut world).xpect_eq([true, true, false]);
		world.entity_mut(root).despawn();
		held(&mut world).xpect_eq([false, false, false]);
	}

	/// What was read of a store goes with it, so a server's sessions leave
	/// nothing behind.
	#[beet_core::test]
	fn forgets_a_store_that_is_gone() {
		let mut layers = SceneLayers::default();
		let kept = Records::user(tables());
		let (_landed, reading) = async_channel::bounded(1);
		layers.read_mut(&kept).reading = Some(reading.clone());
		for _ in 0..3 {
			layers.read_mut(&Records::user(tables())).reading =
				Some(reading.clone());
		}
		// the last session's is there until another is read
		layers.reads.len().xpect_eq(2);
		layers.read_mut(&kept).is_reading().xpect_true();
	}

	/// An inline record's row, which a binding's record keeps among the
	/// layer's patches, is its record's to read and never laid over the
	/// scene it is homed in.
	#[beet_core::test]
	async fn an_inline_records_row_is_never_laid() {
		let (mut world, root) = load(&[
			("Counter.bsx", "<section><p>{$record:count=0}</p></section>"),
			(
				"main.bsx",
				r#"<main><Instance document="./Counter"/></main>"#,
			),
		])
		.await;
		world.entity_mut(root).insert((tables(), SessionTableStore));
		AsyncRunner::settle_async_tasks(&mut world).await;
		for mut record in world
			.query_filtered::<&mut Record, With<LayeredRecord>>()
			.iter_mut(&mut world)
		{
			record
				.value
				.set_path(&[FieldSegment::key("count")], 1)
				.unwrap();
		}
		AsyncRunner::settle_async_tasks(&mut world).await;
		SceneLayers::refresh(&mut world);
		AsyncRunner::settle_async_tasks(&mut world).await;
		world
			.query_once::<&Value>()
			.iter()
			.any(|value| **value == value!({ "count": 1 }))
			.xpect_false();
		world
			.query_once::<&LayeredScene>()
			.iter()
			.all(|layered| layered.statuses().is_empty())
			.xpect_true();
	}

	/// A record of the user's home lays over every component of its type, in a
	/// package that never named it.
	#[beet_core::test]
	async fn home_lays_over_every_component_of_its_type() {
		let home = tables();
		let collection = Nsid::parse("org.beet.scene.hue").unwrap();
		Records::user(home.clone())
			.with_collection(collection.clone(), Owner::User)
			.put(
				&RecordId::named(collection, Rkey::SELF),
				value!({ "depth": 9 }),
			)
			.await
			.unwrap();
		let (mut world, root) = load(&[(
			"main.bsx",
			"<main><a {Hue{hue:1,depth:2}}/><b {Hue{hue:3,depth:4}}/></main>",
		)])
		.await;
		world.global_mut().insert((home, HomeTableStore));
		AsyncRunner::settle_async_tasks(&mut world).await;
		hue(&mut world, A).xpect_eq(Hue { hue: 1, depth: 9 });
		hue(&mut world, "0/b.0").xpect_eq(Hue { hue: 3, depth: 9 });
		world
			.get::<LayeredScene>(root)
			.unwrap()
			.statuses()
			.iter()
			.all(|patch| {
				patch.layer() == Layer::Home
					&& patch.status() == &PatchStatus::Applied
			})
			.xpect_true();
	}

	/// A settle waits for a scene's layers, and what follows it reads them
	/// laid.
	///
	/// REGRESSION: a page's settle ended with its layers still being read,
	/// so it rendered what its package shows. One still reading them told
	/// every list to read again each frame.
	#[beet_core::test]
	async fn a_settle_waits_for_the_layers() {
		let device = InMemoryTableStore::new();
		Records::user(TableStore::new(device.clone()))
			.put_patch(hue_patch(
				"main.bsx#0/a.0/org.beet.scene#hue",
				PatchOp::Set(value!({ "hue": 300 })),
			))
			.await
			.unwrap();
		let slow = FaultyTableStore::new(device);
		let held = slow.hold();
		let mut world = hue_world();
		let store = source(&[("main.bsx", MAIN)]).await;
		// the runtime's own package, which its user's tables are found in
		let root = world
			.spawn((
				PackageStore::root(store.clone()),
				TableStore::new(slow),
				UserTableStore,
			))
			.id();
		world
			.run_async_local_then(async move |world| {
				LinkedPackage::compile(
					&world,
					&store,
					&fwd_path!("main.bsx"),
					BlobCache::new(BlobStore::temp()),
				)
				.await?
				.build_entry(&world, root)
				.await
			})
			.await
			.unwrap();
		world.update_local();
		world.entity(root).contains::<Loading>().xpect_true();
		// waiting for them moves nothing a list follows
		let moved = world.resource_ref::<SceneLayers>().last_changed();
		world.update_local();
		world
			.resource_ref::<SceneLayers>()
			.last_changed()
			.xpect_eq(moved);
		drop(held);
		world
			.run_async_local_then(async move |world| {
				TemplatePending::settle_root(&world.entity(root)).await;
				world.with(|world: &mut World| hue(world, A)).await
			})
			.await
			.xpect_eq(Hue { hue: 300, depth: 2 });
		world.entity(root).contains::<Loading>().xpect_false();
		// nor does their landing, a list having read what they hold already
		world
			.resource_ref::<SceneLayers>()
			.last_changed()
			.xpect_eq(moved);
	}

	/// A home that does not answer is said, and the scene settles without
	/// it.
	///
	/// REGRESSION: a failed read of the home was held in flight for good.
	#[beet_core::test]
	async fn a_home_that_does_not_answer_lays_nothing() {
		let home = FaultyTableStore::new(InMemoryTableStore::new())
			.with_fault(TableOp::Get, TableFault::Unavailable);
		let mut world = hue_world();
		RaisedErrors::record(&mut world);
		world
			.global_mut()
			.insert((TableStore::new(home), HomeTableStore));
		let root = world.spawn_empty().id();
		build_onto(&mut world, &[("main.bsx", MAIN)], root).await;
		TemplatePending::settle_owned(&mut world).await;
		hue(&mut world, A).xpect_eq(Hue { hue: 1, depth: 2 });
		world.entity(root).contains::<Loading>().xpect_false();
		RaisedErrors::take().is_empty().xpect_false();
	}

	/// A patch entering an instance lays over the document it shows, for
	/// that instance alone.
	#[beet_core::test]
	async fn an_entering_patch_lays_over_its_instance() {
		let (mut world, root) = load(&[
			("Card.bsx", "<section {Hue{hue:1,depth:2}}/>"),
			(
				"main.bsx",
				r#"<main><Instance document="./Card"/><Instance document="./Card"/></main>"#,
			),
		])
		.await;
		world.entity_mut(root).insert((tables(), SessionTableStore));
		let target = "main.bsx#0/Instance.0>0/org.beet.scene#hue";
		with_entity(&mut world, root, async move |root| {
			SceneLayers::put_patch(
				&root,
				hue_patch(target, PatchOp::Set(value!({ "hue": 7 }))),
			)
			.await
		})
		.await;
		card_hues(&mut world).xpect_eq(vec![1, 7]);
	}

	/// An author's patch entering an instance, kept whole by the release,
	/// lays over that instance alone in a runtime reading the release.
	#[beet_core::test]
	async fn a_releases_entering_patch_lays_over_its_instance() {
		let mut world = hue_world();
		let store = source(&[
			("Card.bsx", "<section {Hue{hue:1,depth:2}}/>"),
			(
				"main.bsx",
				r#"<main><Instance document="./Card"/><Instance document="./Card"/></main>"#,
			),
		])
		.await;
		let root = world.spawn_empty().id();
		world
			.run_async_local_then(async move |world| -> Result {
				let parsers = world
					.with(|world: &mut World| DocParsers::of(world).clone())
					.await;
				let branch = LinkedPackage::compile(
					&world,
					&store,
					&fwd_path!("main.bsx"),
					BlobCache::new(BlobStore::temp()),
				)
				.await?;
				branch
					.put_patch(
						&parsers,
						hue_patch(
							"main.bsx#0/Instance.0>0/org.beet.scene#hue",
							PatchOp::Set(value!({ "hue": 7 })),
						),
					)
					.await?;
				let name = branch.package().package().name.clone();
				let space = branch.loader().pds().clone();
				let record = space
					.get_record(
						&PackageRecord::COLLECTION,
						&PackageVariant::Branch(BranchName::MAIN).rkey(&name),
					)
					.await?
					.ok_or_else(|| bevyhow!("no package record"))?
					.strong_ref();
				let released = PackageReleaser::new(
					default(),
					PackageLoader::local_pds(&store),
				)
				.release(&record)
				.await?;
				LinkedPackage::open(
					PackageLoader::new(space),
					&name,
					&PackageVariant::Version(released.package.version),
				)
				.await?
				.build_entry(&world, root)
				.await
			})
			.await
			.unwrap();
		AsyncRunner::settle_async_tasks(&mut world).await;
		card_hues(&mut world).xpect_eq(vec![1, 7]);
	}

	/// A patch entering an instance the session removed is shadowed, and
	/// listed where the instance stood.
	#[beet_core::test]
	async fn an_entering_patch_into_a_removed_instance_is_shadowed() {
		let (mut world, root) = load(&[
			("Card.bsx", "<section {Hue{hue:1,depth:2}}/>"),
			("main.bsx", r#"<main><Instance document="./Card"/></main>"#),
		])
		.await;
		world.entity_mut(root).insert((tables(), SessionTableStore));
		let entering = "main.bsx#0/Instance.0>0/org.beet.scene#hue";
		let removing = "main.bsx#0/Instance.0";
		with_entity(&mut world, root, async move |root| {
			SceneLayers::put_patch(
				&root,
				hue_patch(entering, PatchOp::Set(value!({ "hue": 7 }))),
			)
			.await?;
			SceneLayers::put_patch(&root, hue_patch(removing, PatchOp::Remove))
				.await
		})
		.await;
		card_hues(&mut world).xpect_empty();
		world
			.get::<LayeredScene>(root)
			.unwrap()
			.statuses()
			.iter()
			.any(|patch| patch.status() == &PatchStatus::Shadowed)
			.xpect_true();
	}
}
