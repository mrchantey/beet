//! What one user changes of a package's own records, shown to another as they
//! change it and never to one who may not read them: one suite over every
//! runtime holding them, a native one here and a Worker's Durable Object in
//! `pds_worker`.
use super::runtime_records_test::*;
use crate::testing::ServedPds;
use crate::testing::ServedRuntime;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_scene::prelude::*;

const TASK: Nsid = nsid!("org.beet.beetmania.task");
const DIARY: Nsid = nsid!("org.beet.beetmania.diary");

/// The page listing the tasks whoever signs in shares, which its runtime
/// serves natively and a Worker's document (`runtime_worker.bsx`) declares the
/// same of.
const DOCUMENT: &str = r#"<Router>
	<Package name="notes" version="0.1.0"/>
	<Collection name="org.beet.beetmania.task" owner="package" key="tid"
		read="signed-in" create="signed-in" set="signed-in" delete="signed-in">
		<StringField name="title"/>
		<StringField name="who"/>
	</Collection>
	<Collection name="org.beet.beetmania.diary" owner="package" key="tid"
		read="author" create="signed-in" set="author" delete="author">
		<StringField name="title"/>
	</Collection>
	{list}
	<InMemoryTableStore {UserTableStore}/>
	<DurableObjectStore binding="TABLES" {(PackageTableStore, RuntimeTableStore)}/>
	<ServeRecords/>
	<ClientIoRoute/>
</Router>"#;

/// [`DOCUMENT`] listing the titles of each of `shown`.
fn document(shown: &[Nsid]) -> String {
	let lists = shown
		.iter()
		.map(|collection| {
			format!(
				"<ul bx:for=\"$collection:{collection}\">\
				 <li>{{$record:title}}</li></ul>"
			)
		})
		.collect::<String>();
	DOCUMENT.replace("{list}", &lists)
}

/// Someone looking at the page: their runtime, and each collection it was told
/// changed.
struct Reader {
	world: World,
	told: Store<Vec<Nsid>>,
}

impl Reader {
	/// The page of the runtime at `url` listing `shown`, signed in to by
	/// `account` where one is given, once its runtime has joined.
	async fn open(
		url: &str,
		service: &str,
		shown: &[Nsid],
		account: Option<&Pds>,
	) -> Self {
		let told = Store::<Vec<Nsid>>::default();
		let mut world = open_page_at(&document(shown), url, service, |world| {
			world.add_observer(move |ev: On<CollectionChange>| {
				told.push(ev.event().collection.clone());
			});
		})
		.await;
		if let Some(account) = account {
			sign_in(&mut world, account).await;
		}
		let mut reader = Self { world, told };
		reader.joins().await;
		reader
	}

	/// Wait for the runtime to have joined as whoever it is signed in to.
	async fn joins(&mut self) {
		self.until("joined", |world| {
			world.resource::<OriginRecords>().is_joined()
		})
		.await;
	}

	/// Sign out, and wait for the runtime to have joined as nobody.
	async fn sign_out(&mut self) {
		let mut user = self.world.global_mut();
		user.remove::<Pds>();
		user.insert(UserAccount::default());
		user.trigger(|entity| UserAccountChanged { entity });
		settle(&mut self.world).await;
		self.joins().await;
	}

	/// Run this reader's runtime until `is_done`.
	async fn until(
		&mut self,
		what: &str,
		is_done: impl Fn(&mut World) -> bool,
	) {
		let started = Instant::now();
		loop {
			settle(&mut self.world).await;
			if is_done(&mut self.world) {
				return;
			}
			if started.elapsed() > Duration::from_secs(20) {
				let followed = self
					.world
					.query_once::<&FollowedCollection>()
					.into_iter()
					.cloned()
					.collect::<Vec<_>>();
				panic!(
					"never {what}, shows {:?} of {followed:?}",
					titles(&mut self.world)
				);
			}
			time_ext::sleep_millis(20).await;
		}
	}

	/// Wait for the tasks shown to be `expected`, nobody here asking.
	async fn shows(&mut self, expected: &[&str]) {
		self.until(&format!("{expected:?}"), |world| titles(world) == expected)
			.await;
	}

	/// Wait to be told of `count` changes in all.
	async fn hears(&mut self, count: usize) {
		let told = self.told;
		self.until("told", |_| told.len() >= count).await;
	}

	/// Write `title` in the first list shown.
	async fn write(&mut self, collection: Nsid, title: &str) {
		let list = self.world.query_once::<(Entity, &RecordRows)>()[0].0;
		self.world.entity_mut(list).trigger(|entity| CreateRecord {
			entity,
			collection,
			value: value!({ "title": title }),
			key: None,
		});
		settle(&mut self.world).await;
	}

	/// The first row shown.
	fn row(&mut self) -> Entity {
		self.world.query_once::<(Entity, &RecordRow)>()[0].0
	}
}

/// Two people share a list, `ada` and `ben` of the runtime at `url`, and
/// somebody signed in to nothing looks at the same page.
pub(super) async fn suite(url: &str, service: &str, [ada, ben]: [&Pds; 2]) {
	let mut ada = Reader::open(url, service, &[TASK], Some(ada)).await;
	let mut ben = Reader::open(url, service, &[TASK], Some(ben)).await;
	let mut stranger = Reader::open(url, service, &[TASK], None).await;
	ben.shows(&[]).await;

	let list = ada.world.query_once::<(Entity, &RecordRows)>()[0].0;
	ada.world.entity_mut(list).trigger(|entity| CreateRecord {
		entity,
		collection: TASK,
		value: value!({ "title": "water the garden", "who": "ben" }),
		key: None,
	});
	ada.shows(&["water the garden"]).await;
	ben.shows(&["water the garden"]).await;

	// the row stays the one it was, whatever is typed in it with it
	let row = ben.row();
	let changed = ada.row();
	ada.world
		.get_mut::<Record>(changed)
		.unwrap()
		.value
		.set_path(&[FieldSegment::key("title")], "water the beans")
		.unwrap();
	// each end runs only while waited on, so the one saving is told first
	ada.hears(2).await;
	ben.shows(&["water the beans"]).await;
	ben.row().xpect_eq(row);

	// told that they changed, and refused them as before
	stranger.hears(2).await;
	stranger.shows(&[]).await;

	ben.world
		.entity_mut(row)
		.trigger(|entity| DeleteRecord { entity });
	ben.hears(3).await;
	ada.shows(&[]).await;
	// what else the package keeps beside them is nobody's to hear of
	stranger.hears(3).await;
	stranger.told.get().xpect_eq(vec![TASK; 3]);
}

/// `ada` keeps a diary on two devices of theirs and `ben` one of their own, in
/// a collection each reads only what they wrote of, while somebody signed in
/// to nothing looks at the same page: each is told of their own and of nobody
/// else's, not so much as that there was a change, and of none once signed
/// out.
pub(super) async fn own_suite(url: &str, service: &str, [ada, ben]: [&Pds; 2]) {
	let mut phone = Reader::open(url, service, &[DIARY], Some(ada)).await;
	let mut laptop = Reader::open(url, service, &[DIARY], Some(ada)).await;
	let mut other = Reader::open(url, service, &[DIARY], Some(ben)).await;
	let mut stranger = Reader::open(url, service, &[DIARY], None).await;
	other.shows(&[]).await;

	phone.write(DIARY, "ada's day").await;
	laptop.shows(&["ada's day"]).await;
	other.write(DIARY, "ben's day").await;
	other.shows(&["ben's day"]).await;
	other.hears(1).await;
	let row = laptop.row();
	laptop
		.world
		.entity_mut(row)
		.trigger(|entity| DeleteRecord { entity });
	settle(&mut laptop.world).await;
	phone.shows(&[]).await;
	other.shows(&["ben's day"]).await;
	phone.sign_out().await;
	laptop.write(DIARY, "ada's night").await;
	laptop.shows(&["ada's night"]).await;
	laptop.hears(3).await;

	// whatever everyone hears comes after all that went before it
	let mut sharing = Reader::open(url, service, &[TASK], Some(ben)).await;
	sharing.write(TASK, "sweep").await;
	for (reader, own) in [
		(&mut phone, 2),
		(&mut laptop, 3),
		(&mut other, 1),
		(&mut stranger, 0),
	] {
		let told = reader.told;
		reader
			.until("told of the task", |_| told.get().contains(&TASK))
			.await;
		told.get()
			.iter()
			.filter(|collection| **collection == DIARY)
			.count()
			.xpect_eq(own);
	}
}

/// A native runtime, the partition hosted in its process.
#[beet_core::test(timeout_ms = 120_000)]
async fn a_native_runtime_tells_its_readers() {
	let served = ServedPds::spawn().await;
	let [ada, ben] = people(&served).await;
	let (dir, store) = (TempDir::new_ws().unwrap(), BlobStore::temp());
	let runtime = ServedRuntime::spawn(
		document(&[TASK]),
		&store,
		&dir,
		served.plc.resolver(),
	)
	.await;
	suite(&runtime.url, &runtime.service, [&ada, &ben]).await;
}

/// A native runtime tells nobody of a record they may not read.
#[beet_core::test(timeout_ms = 120_000)]
async fn a_native_runtime_tells_each_their_own() {
	let served = ServedPds::spawn().await;
	let [ada, ben] = people(&served).await;
	let (dir, store) = (TempDir::new_ws().unwrap(), BlobStore::temp());
	let runtime = ServedRuntime::spawn(
		document(&[DIARY]),
		&store,
		&dir,
		served.plc.resolver(),
	)
	.await;
	own_suite(&runtime.url, &runtime.service, [&ada, &ben]).await;
}
