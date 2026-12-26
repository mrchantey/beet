//! The user's space's verbs, [`ResetSpace`] and [`SyncSpace`], each moving what is
//! stored around every record shown, so each is read again.
use super::inline_record::LayeredRecord;
use crate::prelude::*;
use beet_core::prelude::*;

/// Answers [`ResetSpace`] and [`SyncSpace`] for the package an entity is
/// under, then reads every record and layer shown again
/// ([`read_again`](Self::read_again)).
pub(crate) struct SpaceVerbs;

/// Which of the user's space's verbs to run.
#[derive(Debug, Clone, Copy)]
enum SpaceOp {
	/// [`Records::reset`].
	Reset,
	/// [`Records::sync`].
	Sync,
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
				let outcome = async {
					let records =
						PackageCollections::of(&entity).await?.records;
					match op {
						SpaceOp::Reset => records.reset().await?,
						SpaceOp::Sync => {
							let report = records.sync().await?;
							debug!("synced the user's space: {report:?}");
						}
					}
					entity.world().with(Self::read_again).await;
					OK
				}
				.await;
				reply.signal(outcome);
			});
		});
	}

	/// Read every layer, list and record shown again from what is stored,
	/// for a change made around them: each list's rows cloned afresh, each
	/// bound record read over its default, no edit of it kept, since what
	/// is stored now holds every edit made before.
	pub(crate) fn read_again(world: &mut World) {
		SceneLayers::refresh(world);
		let rows = world
			.query_filtered::<Entity, With<RecordRow>>()
			.iter(world)
			.collect::<Vec<_>>();
		for row in rows {
			world.entity_mut(row).despawn();
		}
		let lists = world
			.query_filtered::<Entity, With<RecordRows>>()
			.iter(world)
			.collect::<Vec<_>>();
		for list in lists {
			RecordRows::list(world, list);
		}
		// one still on its first read, or failed, holds no layers yet and is
		// read again too, what it asks for being from before the change
		let bound = world
			.query::<(Entity, &Record, Has<LayeredRecord>)>()
			.iter(world)
			.filter_map(|(entity, record, is_layered)| {
				let id = record.id.clone()?;
				(is_layered || matches!(id, RecordId::Named { .. }))
					.then_some((entity, id, is_layered))
			})
			.collect::<Vec<_>>();
		for (entity, id, is_layered) in bound {
			// what one never loaded holds was never sent, and is laid over
			// what is read
			if is_layered {
				LayeredRecord::set_aside(world, entity);
			}
			LayeredRecord::read(world, entity, id);
		}
	}
}

#[cfg(all(test, feature = "compile", feature = "bsx"))]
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
	async fn uploads_to_my_account() {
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
		world.trigger(UserAccountChanged);
		settle(&mut world).await;
		trigger(&mut world, water).await;
		titles(&mut world).xpect_eq(vec!["plant", "water"]);

		world.global_mut().remove::<Pds>();
		world.trigger(UserAccountChanged);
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
		// turns enough for the first read to reach the store and park there
		let turns = async |world: &mut World| {
			for _ in 0..100 {
				world.update_local();
				time_ext::sleep_millis(1).await;
			}
		};
		turns(&mut world).await;
		visitor.calls(TableOp::Get).xpect_greater_than(0);

		let user =
			world.query_filtered_once::<Entity, With<UserTableStore>>()[0];
		world
			.entity_mut(user)
			.insert(TableStore::new(store("the user's").await));
		world.trigger(UserAccountChanged);
		turns(&mut world).await;
		motto(&mut world).unwrap().xpect_eq("the user's");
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
			world.trigger(UserAccountChanged);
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
}
