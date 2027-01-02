//! [`FollowedCollection`]: a collection of the package's own shown, read again
//! as somebody changes it.
use super::inline_record::LayeredRecord;
#[cfg(feature = "records")]
use super::named_record::NamedRecords;
use super::named_record::PackageCollections;
use super::record_rows::RecordRows;
use crate::prelude::*;
use beet_core::prelude::*;
#[cfg(feature = "records")]
use beet_net::prelude::*;

/// On a [`RecordRows`] or a [`Record`] showing a collection its package keeps,
/// which everybody granted to may change: read again on each
/// [`CollectionChange`] naming it, by the user's own grants, so it shows what
/// anybody changed. A record a list shows is read with its list.
///
/// What is shown changes only where what is stored did: an edit of the user's
/// own not stored yet stays, and a row still listed is the same row.
#[derive(Debug, Clone, PartialEq, Eq, Get, Component)]
#[component(clone_behavior = Ignore)]
pub struct FollowedCollection {
	/// The collection shown.
	collection: Nsid,
	/// Whether it is read through the origin that served the package, a
	/// visitor's, rather than from the package's tables.
	through_origin: bool,
}

/// On a shared page's render root once its lists have been read for a request:
/// the build reads the tree once, when the store may not be ready, so the first
/// request reads it again ([`FollowedCollection::read_first`]) and this mark
/// keeps every later request on the shared tree.
#[cfg(feature = "records")]
#[derive(Debug, Default, Clone, Copy, Component)]
pub struct PageFirstRead;

impl FollowedCollection {
	/// Follow `collection`, which `entity` is about to read through
	/// `resolved`, where its package keeps it.
	pub(super) async fn follow(
		entity: &AsyncEntity,
		resolved: &PackageCollections,
		collection: &Nsid,
	) -> Result {
		let is_kept = resolved
			.collections
			.get(collection)
			.is_some_and(CollectionDecl::is_package_kept);
		if !is_kept {
			return OK;
		}
		let followed = Self {
			collection: collection.clone(),
			through_origin: resolved.records.is_through_origin(),
		};
		entity
			.with(move |mut entity| {
				let is_listed = entity.get::<RecordRow>().is_some_and(|row| {
					matches!(row.entry, RowEntry::Record(_))
				});
				if !is_listed && entity.get::<Self>() != Some(&followed) {
					entity.insert(followed);
				}
			})
			.await
	}

	/// Observer: read each list and record of the collection that changed
	/// again.
	#[cfg(feature = "records")]
	pub(crate) fn changed(ev: On<CollectionChange>, mut commands: Commands) {
		let collection = ev.event().collection.clone();
		commands.queue(move |world: &mut World| {
			Self::read_again(world, |followed| {
				followed.collection == collection
			})
		});
	}

	/// Read every list and record followed again, ie for whatever changed
	/// while nobody could say so.
	pub fn read_all_again(world: &mut World) {
		Self::read_again(world, |_| true);
	}

	/// Read a page's records again as who it is for changes, so what was read
	/// for another is shown to nobody else.
	#[cfg(feature = "records")]
	pub(crate) fn given(ev: On<Insert<PageCaller>>, mut commands: Commands) {
		let root = ev.entity;
		commands.queue(move |world: &mut World| Self::read_below(world, root));
	}

	/// Read a shared page's lists for the first time since it was built, as a
	/// change of hands reads them. A page serving one tree to everyone (a
	/// persistent page) builds and reads that tree once, at
	/// build, when its store may not have been ready; so the first request
	/// reads it again for whoever asks, and a mark ([`PageFirstRead`]) keeps
	/// later requests on the shared tree. Answers whether a read is now under
	/// way, which the request then waits on.
	#[cfg(feature = "records")]
	pub fn read_first(world: &mut World, root: Entity) -> bool {
		if !world.entity(root).contains::<PageFirstRead>() {
			world.entity_mut(root).insert(PageFirstRead);
			Self::read_below(world, root);
		}
		Self::is_reading_below(world, root)
	}

	/// Read every list and record at or below `root` again by who it is for
	/// now ([`PageCaller`]), its surface held until each lands
	/// ([`Loading`]), a list that fails to be read keeping no row.
	#[cfg(feature = "records")]
	fn read_below(world: &mut World, root: Entity) {
		for (entity, id) in Self::shown_below(world, root) {
			match id {
				None => {
					world
						.entity_mut(entity)
						.insert((Loading::Pending, RowsOfAnother));
					RecordRows::list(world, entity);
				}
				Some(id) => NamedRecords::place_again(world, entity, id),
			}
		}
	}

	/// Whether any list or record at or below `root` is still being read.
	pub fn is_reading_below(world: &mut World, root: Entity) -> bool {
		Self::shown_below(world, root)
			.into_iter()
			.any(|(entity, _)| world.entity(entity).contains::<Loading>())
	}

	/// Each list at or below `root`, and each record shown there by itself,
	/// with its id.
	fn shown_below(
		world: &mut World,
		root: Entity,
	) -> Vec<(Entity, Option<RecordId>)> {
		world.with_state::<(
			Query<&Children>,
			Query<(Option<&Record>, Has<RecordRows>, Has<RecordRow>)>,
		), _>(|(children, shown)| {
			children
				.iter_descendants_inclusive(root)
				.filter_map(|entity| {
					let (record, is_list, is_row) = shown.get(entity).ok()?;
					let id = record
						.filter(|_| !is_row)
						.and_then(|record| record.id.clone())
						.filter(|id| matches!(id, RecordId::Named { .. }));
					(is_list || id.is_some()).then_some((entity, id))
				})
				.collect()
		})
	}

	fn read_again(world: &mut World, filter: impl Fn(&Self) -> bool) {
		let (lists, records): (Vec<_>, Vec<_>) = world
			.query_once::<(Entity, &Self, Has<RecordRows>)>()
			.into_iter()
			.filter(|(_, followed, _)| filter(followed))
			.map(|(entity, _, is_list)| (entity, is_list))
			.partition(|(_, is_list)| *is_list);
		for (list, _) in lists {
			RecordRows::list(world, list);
		}
		let records = records
			.into_iter()
			.map(|(record, _)| record)
			.collect::<HashSet<_>>();
		if !records.is_empty() {
			LayeredRecord::follow_only(world, &records);
		}
	}
}

#[cfg(all(test, feature = "records", feature = "compile", feature = "bsx"))]
mod test {
	use super::super::inline_record::test::*;
	use crate::prelude::*;
	use beet_core::prelude::*;
	use beet_net::prelude::*;

	const TODO: Nsid = nsid!("org.beet.beetmania.todo");
	const PLANT: &str = "3lf2a7kq3xc2a";

	/// A list everybody changes, and one record of it shown by itself.
	const ENTRY: &str = r#"<main>
	<Collection name="org.beet.beetmania.todo" owner="package" key="tid"
		read="anyone" create="anyone" set="anyone" delete="anyone">
		<StringField name="title"/>
		<StringField name="who"/>
	</Collection>
	<Collection name="org.beet.beetmania.note" key="tid">
		<StringField name="text"/>
	</Collection>
	<InMemoryTableStore {UserTableStore}/>
	<ul bx:for="$collection:org.beet.beetmania.todo"><li>{$record:title}</li></ul>
	<ul bx:for="$collection:org.beet.beetmania.note"><li>{$record:text}</li></ul>
	<p {Record{id:"org.beet.beetmania.todo/3lf2a7kq3xc2a"}}>{$record:title}</p>
</main>"#;

	/// A runtime showing the todos kept in `tables`, as each person's is.
	async fn open(tables: &InMemoryTableStore) -> World {
		try_boot(&[("main.bsx", ENTRY)], (PackageTableStore, tables.clone()))
			.await
			.unwrap()
	}

	/// The title and the who of each todo listed, then of the one shown by
	/// itself.
	fn shown(world: &mut World) -> (Vec<String>, String) {
		let text = |record: &Record| {
			format!(
				"{}, {}",
				record.value["title"].as_str().unwrap_or_default(),
				record.value["who"].as_str().unwrap_or_default()
			)
		};
		let listed = world
			.query_once::<(&RecordRow, &Record)>()
			.into_iter()
			.map(|(_, record)| text(record))
			.collect();
		let alone = world
			.query_filtered_once::<&Record, Without<RecordRow>>()
			.into_iter()
			.find(|record| record.id.is_some())
			.map(text)
			.unwrap();
		(listed, alone)
	}

	/// Where the todo is shown, in its list.
	fn row(world: &mut World) -> Entity {
		world.query_once::<(Entity, &RecordRow)>()[0].0
	}

	fn set(world: &mut World, field: &str, text: &str) {
		let row = row(world);
		world
			.get_mut::<Record>(row)
			.unwrap()
			.value
			.set_path(&[FieldSegment::key(field)], text)
			.unwrap();
	}

	/// The todos changed, as whoever holds them says.
	fn hear(world: &mut World) {
		let tables =
			world.query_filtered_once::<Entity, With<PackageTableStore>>()[0];
		world
			.entity_mut(tables)
			.trigger_target(CollectionChange::new(TODO));
	}

	/// What one person writes another shows once told the collection changed:
	/// a row created, changed and removed, the list's row kept as it is and
	/// the same record shown by itself changed with it.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn shows_what_somebody_else_changed() {
		let tables = InMemoryTableStore::default();
		let (mut ada, mut ben) = (open(&tables).await, open(&tables).await);
		let list = ada
			.query_once::<(Entity, &FollowedCollection, &RecordRows)>()
			.into_iter()
			.map(|(list, ..)| list)
			.collect::<Vec<_>>();
		// the notes are the user's own, which nobody else changes
		list.len().xpect_eq(1);
		ada.entity_mut(list[0]).trigger(|entity| CreateRecord {
			entity,
			collection: TODO,
			value: value!({ "title": "plant" }),
			key: Some(Rkey::parse(PLANT).unwrap()),
		});
		settle(&mut ada).await;
		shown(&mut ben).xpect_eq((vec![], ", ".into()));
		hear(&mut ben);
		settle(&mut ben).await;
		shown(&mut ben).xpect_eq((vec!["plant, ".into()], "plant, ".into()));

		let kept = row(&mut ben);
		set(&mut ada, "who", "ada");
		settle(&mut ada).await;
		hear(&mut ben);
		settle(&mut ben).await;
		shown(&mut ben)
			.xpect_eq((vec!["plant, ada".into()], "plant, ada".into()));
		row(&mut ben).xpect_eq(kept);

		let gone = row(&mut ada);
		ada.entity_mut(gone)
			.trigger(|entity| DeleteRecord { entity });
		settle(&mut ada).await;
		hear(&mut ben);
		settle(&mut ben).await;
		shown(&mut ben).0.xpect_empty();
	}

	/// A page somebody only looks at writes nothing and ends showing what is
	/// stored, whatever somebody else does between its list being read and each
	/// row being read itself: what a row was listed as is no edit of it, nor is
	/// what a binding starts a field at.
	///
	/// REGRESSION: an onlooker's page undid another's edit made in that gap, and
	/// created again what they had removed.
	#[beet_core::test(timeout_ms = 60_000)]
	async fn a_page_looked_at_writes_nothing() {
		#[derive(Debug, Clone, Copy, PartialEq)]
		enum Act {
			Add,
			Edit,
			Remove,
		}
		use Act::*;
		const OTHER: &str = "3lf2a7kq3xc2b";
		// a field nobody declares, which its binding starts
		let entry = ENTRY.replacen(
			"<li>{$record:title}</li>",
			"<li>{$record:title}{$record:place=\"bed\"}</li>",
			1,
		);
		let create = |world: &mut World, key: &str, title: &str| {
			let list = world.query_once::<(Entity, &RecordRows)>()[0].0;
			let (key, value) =
				(Rkey::parse(key).unwrap(), value!({ "title": title }));
			world.entity_mut(list).trigger(|entity| CreateRecord {
				entity,
				collection: TODO,
				value,
				key: Some(key),
			});
		};
		for acts in [
			vec![Add],
			vec![Edit],
			vec![Remove],
			vec![Add, Edit],
			vec![Edit, Add],
			vec![Add, Remove],
			vec![Remove, Add],
			vec![Edit, Remove],
			vec![Add, Edit, Remove],
			vec![Edit, Add, Remove],
			vec![Edit, Remove, Add],
		] {
			// told of it while the row is still being read, or only after
			for is_told_early in [true, false] {
				let tables = InMemoryTableStore::default();
				let mut ada = open(&tables).await;
				let held = FaultyTableStore::new(tables.clone());
				let mut ben = try_boot(
					&[("main.bsx", &entry)],
					(PackageTableStore, TableStore::new(held.clone())),
				)
				.await
				.unwrap();
				let writes = || {
					[TableOp::Put, TableOp::Remove, TableOp::Apply]
						.map(|op| held.calls(op))
				};
				let before = writes();
				// ben's tables answer nothing more once the first row is listed
				let holding = Store::default();
				let (holds, hold) = (holding.clone(), held.clone());
				let mut is_held = false;
				ben.add_observer(move |_: On<Insert<RecordRow>>| {
					if !core::mem::replace(&mut is_held, true) {
						holds.set(Some(hold.hold()));
					}
				});
				create(&mut ada, PLANT, "plant");
				settle(&mut ada).await;
				hear(&mut ben);
				while ben.query_once::<&RecordRow>().is_empty() {
					step(&mut ben).await;
				}
				let listed = row(&mut ben);
				ben.get::<LayeredRecord>(listed).is_none().xpect_true();

				for act in &acts {
					let plant = ada
						.query_once::<(Entity, &RecordRow)>()
						.into_iter()
						.find(|(_, row)| row.name == PLANT)
						.map(|(row, _)| row);
					match act {
						Add => create(&mut ada, OTHER, "weed"),
						Edit => ada
							.get_mut::<Record>(plant.unwrap())
							.unwrap()
							.value
							.set_path(&[FieldSegment::key("title")], "harvest")
							.unwrap(),
						Remove => {
							ada.entity_mut(plant.unwrap())
								.trigger(|entity| DeleteRecord { entity });
						}
					}
					settle(&mut ada).await;
				}
				if is_told_early {
					hear(&mut ben);
					step(&mut ben).await;
				}
				holding.set(None);
				settle(&mut ben).await;
				if !is_told_early {
					hear(&mut ben);
					settle(&mut ben).await;
				}
				(acts.clone(), is_told_early, shown(&mut ben).0, writes())
					.xpect_eq((
						acts.clone(),
						is_told_early,
						shown(&mut open(&tables).await).0,
						before,
					));
			}
		}
	}

	/// Tables that stop answering leave a page what it showed, until it is
	/// somebody else's: what was read for another goes, read again or not.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn a_failed_read_keeps_nothing_of_another() {
		let tables = FaultyTableStore::new(InMemoryTableStore::default());
		let mut world = try_boot(
			&[("main.bsx", ENTRY)],
			(PackageTableStore, TableStore::new(tables.clone())),
		)
		.await
		.unwrap();
		let (list, _, page) =
			world.query_once::<(Entity, &RecordRows, &ChildOf)>()[0];
		let page = page.parent();
		world.entity_mut(list).trigger(|entity| CreateRecord {
			entity,
			collection: TODO,
			value: value!({ "title": "plant" }),
			key: Some(Rkey::parse(PLANT).unwrap()),
		});
		settle(&mut world).await;
		hear(&mut world);
		settle(&mut world).await;
		let plant = (vec!["plant, ".to_string()], "plant, ".to_string());
		shown(&mut world).xpect_eq(plant);

		for op in [TableOp::Get, TableOp::Scan] {
			tables.set_fault(op, Some(TableFault::Unavailable));
		}
		hear(&mut world);
		settle(&mut world).await;
		shown(&mut world).0.len().xpect_eq(1);

		world.entity_mut(page).insert(PageCaller::ANYONE);
		settle(&mut world).await;
		shown(&mut world).xpect_eq((vec![], ", ".into()));
		RaisedErrors::take().is_empty().xpect_false();
	}

	/// An edit made as another's change is read stays, and is stored over it.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn an_edit_made_meanwhile_stays() {
		let tables = InMemoryTableStore::default();
		let mut ada = open(&tables).await;
		let list = ada.query_once::<(Entity, &FollowedCollection)>()[0].0;
		ada.entity_mut(list).trigger(|entity| CreateRecord {
			entity,
			collection: TODO,
			value: value!({ "title": "plant" }),
			key: Some(Rkey::parse(PLANT).unwrap()),
		});
		settle(&mut ada).await;
		let mut ben = open(&tables).await;
		set(&mut ada, "who", "ada");
		settle(&mut ada).await;
		hear(&mut ben);
		set(&mut ben, "title", "plant the beans");
		settle(&mut ben).await;
		shown(&mut ben).0[0]
			.as_str()
			.xpect_starts_with("plant the beans");
		hear(&mut ada);
		settle(&mut ada).await;
		shown(&mut ada).0[0]
			.as_str()
			.xpect_starts_with("plant the beans");
	}
}
