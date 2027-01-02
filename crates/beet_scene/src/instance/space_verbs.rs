//! The user's space's verbs, [`ResetSpace`], [`SyncSpace`],
//! [`MoveUserRecords`], [`KeepUserRecords`], [`CopyUserRecords`] and
//! [`EraseUserRecords`], each moving what is stored around every record shown,
//! so each is read again, and [`LetBackground`], which moves nothing.
use super::inline_record::LayeredRecord;
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// Answers [`ResetSpace`], [`SyncSpace`], [`MoveUserRecords`],
/// [`KeepUserRecords`], [`CopyUserRecords`], [`EraseUserRecords`] and
/// [`LetBackground`] for the package an entity is
/// under, then reads every record and layer shown again
/// ([`read_again`](Self::read_again)).
pub(crate) struct SpaceVerbs;

/// Which of the user's space's verbs to run.
#[derive(Debug, Clone)]
enum SpaceOp {
	/// [`Records::reset`].
	Reset,
	/// [`Records::sync`], and [`Records::sync_runtime`] where the package's
	/// runtime keeps any of the user's records.
	Sync,
	/// [`RuntimeSync::move_to`].
	#[cfg(feature = "json")]
	Move {
		/// The host of the next.
		host: SmolStr,
		/// [`RuntimeSync::move_from_copy`] where the one keeping them still
		/// does not answer.
		is_from_copy: bool,
		/// [`MoveUserRecords::agreed`].
		agreed: Option<SmolStr>,
	},
	/// [`RuntimeSync::host`], as [`KeepUserRecords`] asks.
	#[cfg(feature = "json")]
	Keep(HostOp),
	/// [`RuntimeSync::set_copied`].
	#[cfg(feature = "json")]
	Copy(bool),
	/// [`RuntimeSync::erase`].
	#[cfg(feature = "json")]
	Erase,
}

impl SpaceVerbs {
	/// Discard everything the user's space holds for the package a [`ResetSpace`]
	/// reaches ([`Records::reset`]).
	pub(crate) fn reset(ev: On<ResetSpace>, mut commands: Commands) {
		Self::run(&mut commands, ev.entity, &ev.reply, SpaceOp::Reset);
	}

	/// Sync the user's space for the package a [`SyncSpace`] reaches with the tables
	/// it designates ([`Records::sync`]).
	pub(crate) fn sync(ev: On<SyncSpace>, mut commands: Commands) {
		Self::run(&mut commands, ev.entity, &ev.reply, SpaceOp::Sync);
	}

	/// Move the records the user keeps with the package's runtime to another
	/// ([`RuntimeSync::move_to`]).
	#[cfg(feature = "json")]
	pub(crate) fn move_records(
		ev: On<MoveUserRecords>,
		mut commands: Commands,
	) {
		let op = SpaceOp::Move {
			host: ev.host.clone(),
			is_from_copy: ev.is_from_copy,
			agreed: ev.agreed.clone(),
		};
		Self::run(&mut commands, ev.entity, &ev.reply, op);
	}

	/// Have the package's runtime keep the user's records on its terms, or
	/// keep none ([`RuntimeSync::host`]).
	#[cfg(feature = "json")]
	pub(crate) fn keep(ev: On<KeepUserRecords>, mut commands: Commands) {
		let ask = match ev.agreed.clone() {
			Some(agreed) => HostOp::begin(agreed),
			None => HostOp::End { moved: None },
		};
		Self::run(&mut commands, ev.entity, &ev.reply, SpaceOp::Keep(ask));
	}

	/// Have the records the user keeps with the package's runtime copied to
	/// their account, or not ([`RuntimeSync::set_copied`]).
	#[cfg(feature = "json")]
	pub(crate) fn copy(ev: On<CopyUserRecords>, mut commands: Commands) {
		let op = SpaceOp::Copy(ev.is_copied);
		Self::run(&mut commands, ev.entity, &ev.reply, op);
	}

	/// Erase the records the user keeps with the package's runtime
	/// ([`RuntimeSync::erase`]).
	#[cfg(feature = "json")]
	pub(crate) fn erase(ev: On<EraseUserRecords>, mut commands: Commands) {
		Self::run(&mut commands, ev.entity, &ev.reply, SpaceOp::Erase);
	}

	/// Let the package's runtime work while the user's devices are off, the
	/// page left for where they agree, or take that back
	/// ([`RuntimeSync::background`]).
	#[cfg(feature = "json")]
	pub(crate) fn let_background(
		ev: On<LetBackground>,
		mut commands: Commands,
	) {
		let Some(reply) = ev.reply.claim() else {
			return;
		};
		let is_let = ev.is_let;
		commands.entity(ev.entity).queue_async_local(
			async move |entity: AsyncEntity| -> Result {
				reply.signal(Self::ask_background(&entity, is_let).await);
				OK
			},
		);
	}

	#[cfg(feature = "json")]
	async fn ask_background(
		entity: &AsyncEntity,
		is_let: bool,
	) -> Result<Option<SmolStr>> {
		let records = PackageCollections::of(entity).await?.records;
		let ask = match is_let {
			true => BackgroundOp::Begin { back: Self::here() },
			false => BackgroundOp::Stop,
		};
		let mut standing = records.runtime_sync()?.background(ask).await?;
		let consent = standing.consent.take();
		if let Some(tables) = Self::tables(entity).await? {
			KeptRecords::tell_background(&tables, &records, standing).await?;
		}
		let Some(consent) = consent else {
			return None.xok();
		};
		// whoever keeps the records says where, so it may only be a site
		if Url::parse(&consent)
			.ok()
			.as_ref()
			.and_then(Url::secured_host)
			.is_none()
		{
			bevybail!("the runtime asks for consent at `{consent}`, no site");
		}
		cfg_if! {
			if #[cfg(target_arch = "wasm32")] {
				document_ext::assign_location(&consent)?;
				None.xok()
			} else {
				Some(consent.into()).xok()
			}
		}
	}

	/// The page the user is on, a path of its site, `None` for a runtime that
	/// is no page. One kept elsewhere sends them back to a page of its own.
	#[cfg(feature = "json")]
	fn here() -> Option<SmolStr> {
		cfg_if! {
			if #[cfg(target_arch = "wasm32")] {
				Some(document_ext::location_path().into())
			} else {
				None
			}
		}
	}

	/// The entity of the tables the user's records of the package `entity` is
	/// under are kept in on this device.
	#[cfg(feature = "json")]
	async fn tables(entity: &AsyncEntity) -> Result<Option<AsyncEntity>> {
		let tables = entity
			.with_state::<UserTablesQuery, _>(|entity, query| query.get(entity))
			.await?;
		tables.map(|tables| entity.world().entity(tables)).xok()
	}

	/// Run `op` over the records of `entity`'s package, then read what it
	/// moved again, answering `reply` with its outcome, so a refusal reaches
	/// whatever asked rather than ending the runtime.
	fn run(
		commands: &mut Commands,
		entity: Entity,
		reply: &EventReply<Result>,
		op: SpaceOp,
	) {
		let Some(reply) = reply.claim() else {
			return;
		};
		commands.queue(move |world: &mut World| {
			let Ok(mut entity) = world.get_entity_mut(entity) else {
				return reply.signal(Err(bevyhow!(
					"{entity} was despawned before its space's {op:?}"
				)));
			};
			entity.run_async_local(async move |entity: AsyncEntity| {
				let outcome: Result = async {
					let records =
						PackageCollections::of(&entity).await?.records;
					let mut refused = Vec::new();
					match op {
						SpaceOp::Reset => records.reset().await?,
						SpaceOp::Sync => {
							let has_runtime = records.has_runtime_records();
							if records.is_space_synced() || !has_runtime {
								let report = records.sync().await?;
								debug!("synced the user's space: {report:?}");
								refused = report.refused;
							}
							if has_runtime {
								let report = records.sync_runtime().await?;
								debug!("synced with the runtime: {report:?}");
								// refused before as much as now
								refused.extend(
									records
										.runtime_sync()?
										.kept()
										.await?
										.refused,
								);
							}
						}
						#[cfg(feature = "json")]
						SpaceOp::Move {
							host,
							is_from_copy,
							agreed,
						} => {
							let service = RecordsClient::service_at(&host)?;
							let sync = records.runtime_sync()?;
							let moved = async {
								sync.ask_host(&service, agreed.as_deref())
									.await?;
								sync.move_to(&service).await
							};
							let moved = match moved.await {
								Err(err)
									if is_from_copy
										&& RuntimeUnreached::of(&err)
											.is_some() =>
								{
									sync.move_from_copy(&service).await
								}
								moved => moved,
							};
							Self::moved(&entity, &records, moved.is_ok())
								.await?;
							moved?;
							if let Some(tables) = Self::tables(&entity).await? {
								// they are there, whatever it says of it
								KeptRecords::ask_host(&tables, &records)
									.await
									.unwrap_or_else(|err| {
										debug!("its terms are unknown: {err}")
									});
							}
						}
						#[cfg(feature = "json")]
						SpaceOp::Keep(ask) => {
							let sync = records.runtime_sync()?;
							// another device may have moved them since
							match (sync.settle().await, &ask) {
								// the one their space names may be waiting
								// for this very ask to take them
								(Err(err), HostOp::Begin { .. }) => {
									debug!("asking a move to be let: {err}");
								}
								(settled, _) => {
									settled?;
								}
							}
							let standing = sync.host(None, ask).await?;
							// what waited for it goes at once
							let synced = records.sync_runtime().await;
							Self::told(&entity, &records, standing, synced)
								.await?;
						}
						#[cfg(feature = "json")]
						SpaceOp::Copy(is_copied) => {
							records
								.runtime_sync()?
								.set_copied(is_copied)
								.await?;
							if let Some(tables) = Self::tables(&entity).await? {
								KeptRecords::tell_kept(&tables, &records)
									.await?;
							}
						}
						#[cfg(feature = "json")]
						SpaceOp::Erase => {
							let unreached =
								records.runtime_sync()?.erase().await?;
							if !unreached.is_empty() {
								bevybail!(
									"they are gone but for what {} still \
									 has, which did not answer: ask again \
									 once it does",
									unreached
										.iter()
										.map(|service| {
											RecordsClient::host_of(service)
												.unwrap_or(service.clone())
										})
										.collect::<Vec<_>>()
										.join(" and ")
								);
							}
						}
					}
					match refused.first() {
						Some((table, key, reason)) => bevybail!(
							"{} records were not synced, `{table}/{key}` \
							 among them: {reason}",
							refused.len()
						),
						None => OK,
					}
				}
				.await;
				// one that failed may have moved some of it
				entity.world().with(Self::read_again).await;
				if let Ok(Some(tables)) = Self::tables(&entity).await
					&& let Err(err) = LostWork::read(&tables).await
				{
					debug!("what the sync let go of is unknown: {err}");
				}
				reply.signal(outcome);
			});
		});
	}

	/// Say on what terms the user's `records` are kept, as `standing` has it,
	/// and how the sync after it went.
	#[cfg(feature = "json")]
	async fn told(
		entity: &AsyncEntity,
		records: &Records,
		standing: Option<HostStanding>,
		synced: Result<RuntimeSyncReport>,
	) -> Result {
		let Some(tables) = Self::tables(entity).await? else {
			return OK;
		};
		KeptRecords::tell_host(&tables, records, standing).await?;
		KeptRecords::tell(&tables, records, synced.map(|_| ())).await
	}

	/// Say where the user's `records` are now, and where a move of them was
	/// made bring the rest together with the next, what the runtime before
	/// changed late asked about.
	#[cfg(feature = "json")]
	async fn moved(
		entity: &AsyncEntity,
		records: &Records,
		is_moved: bool,
	) -> Result {
		let Some(tables) = Self::tables(entity).await? else {
			return OK;
		};
		if !is_moved {
			return KeptRecords::tell_kept(&tables, records).await;
		}
		// the runtime has them, and what is left of this follows as the page
		// next syncs
		let synced = records.sync_runtime().await.map(|_| ());
		if let Err(err) = LateRecords::raise(&tables, records).await {
			debug!("what the runtime before changed late is unknown: {err}");
		}
		KeptRecords::tell(&tables, records, synced).await
	}

	/// Read every layer, list and record shown again from what is stored,
	/// for a change made around them: each list's rows cloned afresh, each
	/// bound record read over its default ([`LayeredRecord::read_again`]).
	pub(crate) fn read_again(world: &mut World) {
		Self::read_again_of(world, world.global().id());
	}

	/// [`read_again`](Self::read_again) what is shown to `user` alone, the
	/// surface of a [`ConnectedUser`], or to everyone for the global entity.
	pub(crate) fn read_again_of(world: &mut World, user: Entity) {
		let is_shown = |world: &World, entity: &Entity| {
			user == world.global().id()
				|| AncestorQuery::world_lineage(world, *entity).contains(&user)
		};
		// an edit made since the last run is no part of what is stored yet
		LayeredRecord::store_edits(world);
		match user == world.global().id() {
			true => SceneLayers::refresh(world),
			false => {
				let stores = world
					.get_entity(user)
					.map(|user| {
						[
							user.get::<SurfaceUserTables>()
								.map(|session| session.tables().clone()),
							user.get::<AccountSpaceTables>()
								.map(|space| space.tables.clone()),
						]
						.into_iter()
						.flatten()
						.collect::<Vec<_>>()
					})
					.unwrap_or_default();
				SceneLayers::refresh_stores(world, &stores);
			}
		}
		let rows = world
			.query_filtered::<Entity, With<RecordRow>>()
			.iter(world)
			.collect::<Vec<_>>()
			.into_iter()
			.filter(|row| is_shown(world, row))
			.collect::<Vec<_>>();
		for row in rows {
			world.entity_mut(row).despawn();
		}
		let lists = world
			.query_filtered::<Entity, With<RecordRows>>()
			.iter(world)
			.collect::<Vec<_>>()
			.into_iter()
			.filter(|list| is_shown(world, list))
			.collect::<Vec<_>>();
		for list in lists {
			RecordRows::list(world, list);
		}
		// one still on its first read, or failed, holds no layers yet and is
		// read again too, what it asks for being from before the change
		let bound = world
			.query::<(Entity, &Record, Has<LayeredRecord>)>()
			.iter(world)
			.filter(|(_, record, is_layered)| {
				*is_layered || matches!(record.id, Some(RecordId::Named { .. }))
			})
			.map(|(entity, ..)| entity)
			.collect::<Vec<_>>()
			.into_iter()
			.filter(|entity| is_shown(world, entity))
			.collect::<Vec<_>>();
		for entity in bound {
			LayeredRecord::read_again(world, entity);
		}
	}
}

#[cfg(all(test, feature = "records", feature = "compile", feature = "bsx"))]
mod test {
	use super::super::inline_record::test::*;
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	/// A count, an inline record, beside a seeded collection of todos.
	const MAIN: &str = r#"<main>
	<Collection name="org.beet.beetmania.todo" key="tid" seed="seeds/todos.json">
		<StringField name="title"/>
	</Collection>
	<p>{$record:count=0}</p>
	<ul bx:for="$collection:org.beet.beetmania.todo"><li>{$record:title}</li></ul>
</main>"#;

	/// The one todo every user starts with.
	const SEED: &str = r#"{"3lf2a7kq3xc2a": {"title": "plant"}}"#;

	/// A runtime on `device`, the user's space synced with `upstream`.
	async fn boot_synced(
		device: &Device,
		upstream: &InMemoryTableStore,
	) -> World {
		try_boot(
			&[("main.bsx", MAIN), ("seeds/todos.json", SEED)],
			(UserTableStore, device.0.clone(), children![(
				SyncTableStore,
				upstream.clone()
			)]),
		)
		.await
		.unwrap()
	}

	/// Each listed todo's title, sorted.
	fn titles(world: &mut World) -> Vec<String> {
		let mut titles = world
			.query_once::<(&RecordRow, &Record)>()
			.into_iter()
			.map(|(_, record)| {
				record.value["title"].as_str().unwrap().to_string()
			})
			.collect::<Vec<_>>();
		titles.sort();
		titles
	}

	/// The inline record holding the count.
	fn counter(world: &mut World) -> Entity {
		world
			.query_once::<(Entity, &Record)>()
			.into_iter()
			.find(|(_, record)| record.is_inline())
			.unwrap()
			.0
	}

	fn count(world: &mut World) -> i64 {
		let entity = counter(world);
		world
			.get::<Record>(entity)
			.unwrap()
			.read_field::<i64>(&FieldPath::parse("count"))
			.unwrap()
	}

	/// Trigger one of the user's space's verbs from the list, then settle.
	async fn trigger<E: for<'a> EntityEvent<Trigger<'a>: Default>>(
		world: &mut World,
		event: impl FnOnce(Entity) -> E,
	) {
		let list = world.query_once::<(Entity, &RecordRows)>()[0].0;
		world.entity_mut(list).trigger(event);
		settle(world).await;
	}

	/// Run one of the user's space's verbs from the list, answering its
	/// outcome.
	async fn run<E: for<'a> EntityEvent<Trigger<'a>: Default>>(
		world: &mut World,
		event: impl FnOnce(Entity) -> (E, OnceValueRx<Result>),
	) -> Result {
		let list = world.query_once::<(Entity, &RecordRows)>()[0].0;
		let (event, outcome) = event(list);
		world.entity_mut(list).trigger(|_| event);
		settle(world).await;
		outcome.wait().await
	}

	/// What one device wrote reaches another by a sync, every record shown
	/// read again, and a reset of the second shows the seed and the
	/// default again.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn syncs_and_resets_what_is_shown() {
		let upstream = InMemoryTableStore::new();
		let mut first = boot_synced(&Device::default(), &upstream).await;
		let entity = counter(&mut first);
		first
			.get_mut::<Record>(entity)
			.unwrap()
			.value
			.set_path(&[FieldSegment::key("count")], 2)
			.unwrap();
		settle(&mut first).await;
		trigger(&mut first, |entity| CreateRecord {
			entity,
			collection: Nsid::parse("org.beet.beetmania.todo").unwrap(),
			value: value!({ "title": "water" }),
			key: None,
		})
		.await;
		run(&mut first, SyncSpace::new).await.unwrap();

		let mut second = boot_synced(&Device::default(), &upstream).await;
		titles(&mut second).xpect_eq(vec!["plant"]);
		count(&mut second).xpect_eq(0);
		run(&mut second, SyncSpace::new).await.unwrap();
		titles(&mut second).xpect_eq(vec!["plant", "water"]);
		count(&mut second).xpect_eq(2);

		run(&mut second, ResetSpace::new).await.unwrap();
		titles(&mut second).xpect_eq(vec!["plant"]);
		count(&mut second).xpect_eq(0);
	}

	/// Both devices retitle one todo, and the title that lost is kept in the
	/// space of the device that merged them, on no page and never upstream,
	/// until the space is reset.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn keeps_the_words_a_sync_replaced_until_reset() {
		let upstream = InMemoryTableStore::new();
		let tables = Device::default();
		let mut laptop = boot_synced(&tables, &upstream).await;
		let mut phone = boot_synced(&Device::default(), &upstream).await;
		let retitle = async |world: &mut World, title: &str| {
			let row = world.query_once::<(Entity, &RecordRow)>()[0].0;
			world
				.get_mut::<Record>(row)
				.unwrap()
				.value
				.set_path(&[FieldSegment::key("title")], title)
				.unwrap();
			settle(world).await;
		};
		let lost = async |changes: &LostChanges| {
			let mut lost = Vec::new();
			for change in changes.list().await.unwrap() {
				lost.extend(change.lost_fields().unwrap());
			}
			lost
		};
		retitle(&mut laptop, "plant at nine").await;
		retitle(&mut phone, "plant at five").await;
		run(&mut phone, SyncSpace::new).await.unwrap();
		run(&mut laptop, SyncSpace::new).await.unwrap();
		titles(&mut laptop).xpect_eq(vec!["plant at nine"]);

		let list = laptop.query_once::<(Entity, &RecordRows)>()[0].0;
		let (send, found) = OnceValue::<LostChanges>::oneshot();
		laptop.entity_mut(list).run_async_local(
			async move |entity: AsyncEntity| -> Result {
				let records = PackageCollections::of(&entity).await?.records;
				send.signal(records.lost_changes()?);
				OK
			},
		);
		settle(&mut laptop).await;
		let kept = found.wait().await;
		lost(&kept)
			.await
			.xpect_eq(vec![("title".into(), Value::str("plant at five"))]);
		lost(&LostChanges::new(TableStore::new(upstream.clone())))
			.await
			.xpect_empty();
		run(&mut laptop, ResetSpace::new).await.unwrap();
		lost(&kept).await.xpect_empty();
	}

	/// One device removes a todo the other changed, both
	/// out of reach of each other. Whichever syncs first it is back on both
	/// with the change, and each sync says all went well.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn a_removal_met_by_a_change_is_undone() {
		for is_removal_first in [true, false] {
			let upstream = InMemoryTableStore::new();
			let mut laptop = boot_synced(&Device::default(), &upstream).await;
			let mut phone = boot_synced(&Device::default(), &upstream).await;
			trigger(&mut laptop, |entity| CreateRecord {
				entity,
				collection: Nsid::parse("org.beet.beetmania.todo").unwrap(),
				value: value!({ "title": "water" }),
				key: None,
			})
			.await;
			let sync = async |world: &mut World| {
				run(world, SyncSpace::new).await.unwrap()
			};
			sync(&mut laptop).await;
			sync(&mut phone).await;
			titles(&mut phone).xpect_eq(vec!["plant", "water"]);
			let water = |world: &mut World| {
				world
					.query_once::<(Entity, &RecordRow, &Record)>()
					.into_iter()
					.find(|(.., record)| {
						record.value["title"].as_str().unwrap() == "water"
					})
					.unwrap()
					.0
			};

			let row = water(&mut phone);
			phone
				.entity_mut(row)
				.trigger(|entity| DeleteRecord { entity });
			settle(&mut phone).await;
			titles(&mut phone).xpect_eq(vec!["plant"]);
			let row = water(&mut laptop);
			laptop
				.get_mut::<Record>(row)
				.unwrap()
				.value
				.set_path(&[FieldSegment::key("title")], "water twice")
				.unwrap();
			settle(&mut laptop).await;

			match is_removal_first {
				true => {
					sync(&mut phone).await;
					sync(&mut laptop).await;
					sync(&mut phone).await;
				}
				false => {
					sync(&mut laptop).await;
					sync(&mut phone).await;
					sync(&mut laptop).await;
				}
			}
			for world in [&mut laptop, &mut phone] {
				titles(world).xpect_eq(vec!["plant", "water twice"]);
			}
		}
	}

	/// While a sync has what is shown read again, a page stores nothing of
	/// it, its defaults least of all, and keeps an edit made as it began.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn a_read_again_stores_no_default() {
		let main = r#"<main>
	<Collection name="org.beet.beetmania.look" key="literal:self">
		<StringField name="title"/>
		<BoolField name="done"/>
	</Collection>
	<p {Record{id:"org.beet.beetmania.look"}}>{$record:title}</p>
</main>"#;
		let id = RecordId::named(
			Nsid::parse("org.beet.beetmania.look").unwrap(),
			Rkey::SELF,
		);
		let device = FaultyTableStore::new(InMemoryTableStore::new());
		let records = Records::user(TableStore::new(device.clone()))
			.with_collection(
				Nsid::parse("org.beet.beetmania.look").unwrap(),
				Owner::User,
			);
		let stored = value!({ "title": "beans", "done": true });
		records.put(&id, stored).await.unwrap();
		let mut world = try_boot(
			&[("main.bsx", main)],
			(UserTableStore, TableStore::new(device.clone())),
		)
		.await
		.unwrap();
		let entity =
			world.query_filtered_once::<Entity, With<LayeredRecord>>()[0];
		let expected = value!({ "title": "plant", "done": true });
		world
			.get_mut::<Record>(entity)
			.unwrap()
			.value
			.set_path(&[FieldSegment::key("title")], "plant")
			.unwrap();
		let held = device.hold();
		SpaceVerbs::read_again(&mut world);
		for _ in 0..4 {
			world.update_local();
		}
		drop(held);
		settle(&mut world).await;
		world
			.get::<Record>(entity)
			.unwrap()
			.value
			.clone()
			.xpect_eq(expected.clone());
		records.stored(&id).await.unwrap().xpect_eq(Some(expected));
	}

	/// A page showing one look, counting its likes.
	const LOOK: &str = r#"<main>
	<Collection name="org.beet.beetmania.look" key="literal:self">
		<StringField name="title"/>
		<CounterField name="likes"/>
	</Collection>
	<p {Record{id:"org.beet.beetmania.look"}}>{$record:title}</p>
</main>"#;

	/// The look on `device`, stored as `value`, shown by a page.
	async fn boot_look(
		device: &FaultyTableStore,
		value: Value,
	) -> (Records, RecordId, World, Entity) {
		let look = Nsid::parse("org.beet.beetmania.look").unwrap();
		let id = RecordId::named(look.clone(), Rkey::SELF);
		let records = Records::user(TableStore::new(device.clone()))
			.with_collection(look, Owner::User);
		records.put(&id, value).await.unwrap();
		let mut world = try_boot(
			&[("main.bsx", LOOK)],
			(UserTableStore, TableStore::new(device.clone())),
		)
		.await
		.unwrap();
		let entity =
			world.query_filtered_once::<Entity, With<LayeredRecord>>()[0];
		(records, id, world, entity)
	}

	/// One more like and a title, as a user makes them.
	fn like(world: &mut World, entity: Entity, title: &str) {
		let value = &mut world.get_mut::<Record>(entity).unwrap().value;
		let likes = value["likes"].as_i64().unwrap();
		value
			.set_path(&[FieldSegment::key("likes")], likes + 1)
			.unwrap();
		value
			.set_path(&[FieldSegment::key("title")], title)
			.unwrap();
	}

	/// An edit made while its record is read again is stored, a like of it
	/// one more than what is there.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn an_edit_made_as_its_record_is_read_is_stored() {
		let device = FaultyTableStore::new(InMemoryTableStore::new());
		let (records, id, mut world, entity) =
			boot_look(&device, value!({ "title": "beans", "likes": 5 })).await;
		let held = device.hold();
		SpaceVerbs::read_again(&mut world);
		world.update_local();
		like(&mut world, entity, "plant");
		world.update_local();
		drop(held);
		settle(&mut world).await;
		let expected = value!({ "title": "plant", "likes": 6 });
		world
			.get::<Record>(entity)
			.unwrap()
			.value
			.clone()
			.xpect_eq(expected.clone());
		records.stored(&id).await.unwrap().xpect_eq(Some(expected));
	}

	/// A record read again while it is being read is laid over its default
	/// once, with the edit made as the first read ran, whichever read lands
	/// first.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn a_record_read_twice_at_once_counts_once() {
		let device = FaultyTableStore::new(InMemoryTableStore::new());
		let (records, id, mut world, entity) =
			boot_look(&device, value!({ "title": "beans", "likes": 5 })).await;
		for (is_edited, likes) in [(false, 5), (true, 6)] {
			let held = device.hold();
			SpaceVerbs::read_again(&mut world);
			world.update_local();
			if is_edited {
				like(&mut world, entity, "beans");
				world.update_local();
			}
			SpaceVerbs::read_again(&mut world);
			world.update_local();
			drop(held);
			settle(&mut world).await;
			let expected = value!({ "title": "beans", "likes": likes });
			world
				.get::<Record>(entity)
				.unwrap()
				.value
				.clone()
				.xpect_eq(expected.clone());
			records.stored(&id).await.unwrap().xpect_eq(Some(expected));
		}
	}

	/// A write that failed before a sync says nothing of what is written
	/// after it, so a like another device made in between counts once.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn a_write_that_failed_counts_no_others_likes() {
		let device = FaultyTableStore::new(InMemoryTableStore::new());
		let (records, id, mut world, entity) =
			boot_look(&device, value!({ "title": "beans", "likes": 0 })).await;
		device.set_fault(TableOp::Apply, Some(TableFault::Unavailable));
		like(&mut world, entity, "beans");
		settle(&mut world).await;
		RaisedErrors::take().len().xpect_eq(1);
		device.set_fault(TableOp::Apply, None);
		// another device's, as a sync lays them here
		records
			.put(&id, value!({ "title": "beans", "likes": 3 }))
			.await
			.unwrap();
		SpaceVerbs::read_again(&mut world);
		settle(&mut world).await;
		like(&mut world, entity, "beans");
		settle(&mut world).await;
		records
			.stored(&id)
			.await
			.unwrap()
			.xpect_eq(Some(value!({ "title": "beans", "likes": 4 })));
	}

	/// A sync refused, the package's space syncing with nothing, answers its
	/// refusal to whatever asked, and the runtime runs on showing what it
	/// showed.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn a_refused_sync_answers_its_refusal() {
		let mut world = try_boot(
			&[("main.bsx", MAIN), ("seeds/todos.json", SEED)],
			(UserTableStore, Device::default().0),
		)
		.await
		.unwrap();
		run(&mut world, SyncSpace::new)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("`SyncTableStore`");
		titles(&mut world).xpect_eq(vec!["plant"]);
		count(&mut world).xpect_eq(0);
	}

	/// What one device uploads to the user's own account another signed in
	/// to it syncs, the account's space of the package created on the way.
	#[cfg(feature = "json")]
	#[beet_core::test(timeout_ms = 30_000)]
	async fn uploads_to_the_users_account() {
		let account = Pds::new(EmulatorPds::temp());
		let boot = async |device: &Device| {
			try_boot(
				&[
					(
						"main.bsx",
						&format!(
							"<PackageSpaceStore {{SyncTableStore}}/>{MAIN}"
						),
					),
					("seeds/todos.json", SEED),
				],
				(UserTableStore, device.0.clone(), account.clone()),
			)
			.await
			.unwrap()
		};
		let mut phone = boot(&Device::default()).await;
		trigger(&mut phone, |entity| CreateRecord {
			entity,
			collection: Nsid::parse("org.beet.beetmania.todo").unwrap(),
			value: value!({ "title": "water" }),
			key: None,
		})
		.await;
		run(&mut phone, SyncSpace::new).await.unwrap();

		let mut laptop = boot(&Device::default()).await;
		titles(&mut laptop).xpect_eq(vec!["plant"]);
		run(&mut laptop, SyncSpace::new).await.unwrap();
		titles(&mut laptop).xpect_eq(vec!["plant", "water"]);
	}

	/// Signing in moves what declares no account to the user's own, shown at
	/// once, and signing out shows this device's again.
	#[cfg(feature = "json")]
	#[beet_core::test(timeout_ms = 30_000)]
	async fn follows_the_signed_in_user() {
		let mut world = try_boot(
			&[
				(
					"main.bsx",
					&format!("<PackageSpaceStore {{UserTableStore}}/>{MAIN}"),
				),
				("seeds/todos.json", SEED),
			],
			(),
		)
		.await
		.unwrap();
		let water = |entity| CreateRecord {
			entity,
			collection: Nsid::parse("org.beet.beetmania.todo").unwrap(),
			value: value!({ "title": "water" }),
			key: None,
		};
		world.global_mut().insert(Pds::new(EmulatorPds::temp()));
		world
			.global_mut()
			.trigger(|entity| UserAccountChanged { entity });
		settle(&mut world).await;
		trigger(&mut world, water).await;
		titles(&mut world).xpect_eq(vec!["plant", "water"]);

		world.global_mut().remove::<Pds>();
		world
			.global_mut()
			.trigger(|entity| UserAccountChanged { entity });
		settle(&mut world).await;
		titles(&mut world).xpect_eq(vec!["plant"]);
	}

	/// A record still on its first read as its user signs in shows what is
	/// theirs, the read begun before never landing over it, which would store
	/// what is theirs in the space it was read from.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn a_read_in_flight_is_overtaken() {
		const SETTINGS: &str = "org.beet.beetmania.settings";
		let store = async |motto: &str| {
			let store = InMemoryTableStore::new();
			TableStore::new(store.clone())
				.put(
					SETTINGS,
					StoredRow::new(
						"self",
						Row::from_value(value!({
							"$type": SETTINGS,
							"motto": motto
						}))
						.unwrap(),
					)
					.unwrap(),
					Precondition::Any,
				)
				.await
				.unwrap();
			store
		};
		let motto = |world: &mut World| {
			world
				.query_once::<&Record>()
				.into_iter()
				.find(|record| !record.is_inline())
				.and_then(|record| {
					record.value["motto"].as_str().ok().map(str::to_string)
				})
		};
		let entry = r#"<main>
	<Collection name="org.beet.beetmania.settings">
		<StringField name="motto" default="none"/>
	</Collection>
	<p {Record{id:"org.beet.beetmania.settings"}}>{$record:motto}</p>
</main>"#;
		let visitor = FaultyTableStore::new(store("a visitor's").await);
		let held = visitor.hold();
		let mut world = unsettled(
			&[("main.bsx", entry)],
			(UserTableStore, TableStore::new(visitor.clone())),
		)
		.await
		.unwrap();
		// turns until `is_met`, a read being held meanwhile, so nothing settles
		let turns =
			async |world: &mut World, is_met: &dyn Fn(&mut World) -> bool| {
				poll_ext::poll_result_with(
					|| {
						world.update_local();
						is_met(world).then_some(()).ok_or_else(|| {
							bevyhow!("the held read is not reached")
						})
					},
					Duration::from_secs(60),
					Duration::from_millis(1),
				)
				.await
				.unwrap();
			};
		// the first read reaches the store and parks there
		turns(&mut world, &|_| visitor.calls(TableOp::Get) > 0).await;

		let user =
			world.query_filtered_once::<Entity, With<UserTableStore>>()[0];
		world
			.entity_mut(user)
			.insert(TableStore::new(store("the user's").await));
		world
			.global_mut()
			.trigger(|entity| UserAccountChanged { entity });
		turns(&mut world, &|world| {
			motto(world).as_deref() == Some("the user's")
		})
		.await;
		drop(held);
		settle(&mut world).await;
		motto(&mut world).unwrap().xpect_eq("the user's");
		TableStore::new(visitor)
			.get(SETTINGS, "self")
			.await
			.unwrap()
			.unwrap()
			.into_row()
			.field("motto")
			.unwrap()
			.as_str()
			.unwrap()
			.xpect_eq("a visitor's");
	}

	/// What somebody connected saved before signing in is shown wherever they
	/// are signed in once it arrives, ie on the page of whoever hung up and
	/// connected again while it was on its way.
	#[beet_core::test(timeout_ms = 60_000)]
	async fn what_was_saved_arrives_on_a_page_opened_since() {
		const SETTINGS: &str = "org.beet.beetmania.settings";
		let entry = r#"<main>
	<Collection name="org.beet.beetmania.settings">
		<StringField name="motto" default="none"/>
	</Collection>
	<p {Record{id:"org.beet.beetmania.settings"}}>{$record:motto}</p>
</main>"#;
		let mut world = unsettled(&[("main.bsx", entry)], ()).await.unwrap();
		settle(&mut world).await;
		let upstream = UpstreamRecord::new(
			PackageAddress::parse("@did:plc:beet/garden").unwrap(),
		);
		let package = upstream.space_key().unwrap();
		// a surface signed in, their account's space reached by `space`
		let sign_in =
			|world: &mut World, surface: Entity, space: TableStore| {
				let account = UserAccount {
					did: Did::parse("did:plc:xfhml5eyathkdgloyiresv4d")
						.unwrap()
						.xsome(),
					..default()
				};
				world
					.entity_mut(surface)
					.insert((account, AccountSpaceTables {
						package: package.clone(),
						tables: space,
					}))
					.trigger(|entity| UserAccountChanged { entity });
			};
		let motto = |world: &mut World| {
			world
				.query_once::<(&Record, &LayeredRecord)>()
				.into_iter()
				.find(|(record, layered)| {
					!record.is_inline() && layered.is_loaded()
				})
				.and_then(|(record, _)| {
					record.value["motto"].as_str().ok().map(str::to_string)
				})
		};
		let turns =
			async |world: &mut World, is_met: &dyn Fn(&mut World) -> bool| {
				poll_ext::poll_result_with(
					|| {
						world.update_local();
						is_met(world)
							.then_some(())
							.ok_or_else(|| bevyhow!("not met yet"))
					},
					Duration::from_secs(20),
					Duration::from_millis(1),
				)
				.await
				.unwrap();
			};

		// saved signed out, then held on its way as they hang up
		let first = world.spawn(ConnectedUser).id();
		world
			.get::<SurfaceUserTables>(first)
			.unwrap()
			.tables()
			.put(
				SETTINGS,
				StoredRow::new(
					"self",
					Row::from_value(
						value!({ "$type": SETTINGS, "motto": "water" }),
					)
					.unwrap(),
				)
				.unwrap(),
				Precondition::Any,
			)
			.await
			.unwrap();
		let space = TableStore::new(InMemoryTableStore::new());
		let slow = FaultyTableStore::over(space.clone());
		let held = slow.hold();
		sign_in(&mut world, first, TableStore::new(slow.clone()));
		turns(&mut world, &|_| slow.calls(TableOp::Get) > 0).await;
		world.despawn(first);

		// back, on a page that read their account before it arrived
		let second = world.spawn(ConnectedUser).id();
		let root = world.query_filtered_once::<Entity, With<PackageStore>>()[0];
		world
			.entity_mut(root)
			.insert((upstream, UserSurfaceRef(second)));
		sign_in(&mut world, second, space);
		turns(&mut world, &|world| motto(world).as_deref() == Some("none"))
			.await;
		drop(held);
		settle(&mut world).await;
		motto(&mut world).unwrap().xpect_eq("water");
	}

	/// Two people of one device keep their records apart, what a visitor made
	/// going with whoever signs in next, shown at once and once the page is
	/// opened again.
	#[cfg(feature = "json")]
	#[beet_core::test(timeout_ms = 30_000)]
	async fn keeps_accounts_apart_on_one_device() {
		let device = Device::default();
		let boot = async |account: UserAccount| {
			let mut world = unsettled_with(
				&[("main.bsx", MAIN), ("seeds/todos.json", SEED)],
				(UserTableStore, device.0.clone()),
				move |world| {
					world.global_mut().insert(account);
				},
			)
			.await
			.unwrap();
			settle(&mut world).await;
			world
		};
		let signed_in = |did: &str| UserAccount {
			did: Did::parse(did).unwrap().xsome(),
			..default()
		};
		let lover = signed_in("did:plc:xfhml5eyathkdgloyiresv4d");
		let beetmania = signed_in("did:plc:7bxw2ljdoqcny4rio7oiqsru");
		let become_user = async |world: &mut World, account: &UserAccount| {
			world.global_mut().insert(account.clone());
			world
				.global_mut()
				.trigger(|entity| UserAccountChanged { entity });
			settle(world).await;
			titles(world)
		};
		let create = async |world: &mut World, title: &str| {
			let title = title.to_string();
			trigger(world, move |entity| CreateRecord {
				entity,
				collection: Nsid::parse("org.beet.beetmania.todo").unwrap(),
				value: value!({ "title": title }),
				key: None,
			})
			.await;
		};

		let mut world = boot(UserAccount::default()).await;
		create(&mut world, "water").await;
		become_user(&mut world, &lover)
			.await
			.xpect_eq(vec!["plant", "water"]);
		create(&mut world, "weed").await;
		become_user(&mut world, &UserAccount::default())
			.await
			.xpect_eq(vec!["plant"]);
		become_user(&mut world, &beetmania)
			.await
			.xpect_eq(vec!["plant"]);
		become_user(&mut world, &lover)
			.await
			.xpect_eq(vec!["plant", "water", "weed"]);

		titles(&mut boot(lover).await).xpect_eq(vec!["plant", "water", "weed"]);
		titles(&mut boot(beetmania).await).xpect_eq(vec!["plant"]);
	}

	/// What each save said of where it went, in order.
	fn saved_places(world: &mut World) -> Store<Vec<SavePlace>> {
		let places = Store::<Vec<SavePlace>>::default();
		world.add_observer({
			let places = places.clone();
			move |ev: On<UserSaved>| {
				places.push(ev.place);
			}
		});
		places
	}

	/// The package `name`, designating no user tables, opened by a runtime
	/// whose device keeps them in `folders`.
	#[cfg(feature = "json")]
	async fn boot_on_device(name: &str, folders: &BlobStore) -> World {
		let entry =
			format!(r#"<Package name="{name}" version="0.1.0"/>{MAIN}"#);
		let spaces = DeviceSpaces::new(folders.clone());
		let mut world = unsettled_with(
			&[("main.bsx", &entry), ("seeds/todos.json", SEED)],
			(),
			move |world| {
				world.global_mut().insert(spaces);
			},
		)
		.await
		.unwrap();
		settle(&mut world).await;
		world
	}

	#[cfg(feature = "json")]
	async fn create(world: &mut World, title: &str) {
		let title = title.to_string();
		trigger(world, move |entity| CreateRecord {
			entity,
			collection: Nsid::parse("org.beet.beetmania.todo").unwrap(),
			value: value!({ "title": title }),
			key: None,
		})
		.await;
	}

	#[cfg(feature = "json")]
	fn plant_one(world: &mut World) {
		let entity = counter(world);
		world
			.get_mut::<Record>(entity)
			.unwrap()
			.value
			.set_path(&[FieldSegment::key("count")], 1)
			.unwrap();
	}

	/// A device keeps what its user saves of a package designating no tables
	/// for it, there the next time it is opened, no other package reading it,
	/// and each save says where it went.
	#[cfg(feature = "json")]
	#[beet_core::test(timeout_ms = 30_000)]
	async fn a_device_keeps_each_packages_saves() {
		let folders = BlobStore::temp();
		let mut world = boot_on_device("garden", &folders).await;
		folders.list().await.unwrap().xpect_empty();
		let places = saved_places(&mut world);
		create(&mut world, "water").await;
		plant_one(&mut world);
		settle(&mut world).await;
		places
			.get()
			.xpect_eq(vec![SavePlace::Device, SavePlace::Device]);

		let mut world = boot_on_device("garden", &folders).await;
		titles(&mut world).xpect_eq(vec!["plant", "water"]);
		count(&mut world).xpect_eq(1);
		let mut world = boot_on_device("shop", &folders).await;
		titles(&mut world).xpect_eq(vec!["plant"]);
		count(&mut world).xpect_eq(0);
	}

	/// A device let go of shows what it kept no longer and is written no
	/// more, what it holds left there.
	#[cfg(feature = "json")]
	#[beet_core::test(timeout_ms = 30_000)]
	async fn a_device_let_go_keeps_nothing_more() {
		let folders = BlobStore::temp();
		let mut world = boot_on_device("garden", &folders).await;
		plant_one(&mut world);
		settle(&mut world).await;
		world.global_mut().remove::<DeviceSpaces>();
		settle(&mut world).await;
		count(&mut world).xpect_eq(0);
		world.query_once::<&DeviceTablesOf>().len().xpect_eq(0);
		count(&mut boot_on_device("garden", &folders).await).xpect_eq(1);
	}

	/// A package designating its user's tables keeps them itself, the device
	/// written nothing and nothing said of where they went.
	#[cfg(feature = "json")]
	#[beet_core::test]
	async fn a_designation_wins_over_the_device() {
		let folders = BlobStore::temp();
		let device = Device::default();
		let mut world = unsettled_with(
			&[("main.bsx", MAIN), ("seeds/todos.json", SEED)],
			(UserTableStore, device.0.clone()),
			{
				let spaces = DeviceSpaces::new(folders.clone());
				move |world| {
					world.global_mut().insert(spaces);
				}
			},
		)
		.await
		.unwrap();
		settle(&mut world).await;
		let places = saved_places(&mut world);
		create(&mut world, "water").await;
		titles(&mut world).xpect_eq(vec!["plant", "water"]);
		places.get().xpect_empty();
		folders.list().await.unwrap().xpect_empty();
	}

	/// Signing in moves nothing a device kept for nobody: it is offered,
	/// left where it is until they agree, and theirs once they do.
	#[cfg(feature = "json")]
	#[beet_core::test(timeout_ms = 30_000)]
	async fn a_devices_saves_are_offered_as_its_user_signs_in() {
		let folders = BlobStore::temp();
		let mut world = boot_on_device("garden", &folders).await;
		create(&mut world, "water").await;
		let become_user = async |world: &mut World, did: Option<&str>| {
			let mut global = world.global_mut();
			match did {
				Some(_) => global.insert(Pds::new(EmulatorPds::temp())),
				None => global.remove::<Pds>(),
			};
			global.insert(UserAccount {
				did: did.map(|did| Did::parse(did).unwrap()),
				..default()
			});
			world
				.global_mut()
				.trigger(|entity| UserAccountChanged { entity });
			settle(world).await;
			titles(world)
		};
		let offers = |world: &mut World| {
			world.query_filtered_once::<Entity, With<DeviceOffer>>()
		};
		let lover = Some("did:plc:xfhml5eyathkdgloyiresv4d");

		become_user(&mut world, lover).await.xpect_eq(vec!["plant"]);
		offers(&mut world).len().xpect_eq(1);
		become_user(&mut world, None)
			.await
			.xpect_eq(vec!["plant", "water"]);
		offers(&mut world).xpect_empty();

		become_user(&mut world, lover).await;
		let offered = offers(&mut world)[0];
		world
			.get::<DeviceOffer>(offered)
			.unwrap()
			.summary()
			.xpect_contains("what was saved here");
		DeviceOffer::agree(&mut world.commands().entity(offered));
		world.flush();
		settle(&mut world).await;
		titles(&mut world).xpect_eq(vec!["plant", "water"]);
		become_user(&mut world, None).await.xpect_eq(vec!["plant"]);
	}
}
