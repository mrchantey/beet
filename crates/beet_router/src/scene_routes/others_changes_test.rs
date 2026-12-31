//! What one user changes of a package's own records, shown to another as they
//! change it and never to one who may not read them: one suite over every
//! runtime holding them, a native one here and a Worker's Durable Object in
//! `pds_worker`.
use super::runtime_records_test::*;
use crate::testing::ServedPds;
use crate::testing::ServedRuntime;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_net::sockets::*;
use beet_scene::prelude::*;

const TASK: Nsid = nsid!("org.beet.beetmania.task");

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
	<ul bx:for="$collection:org.beet.beetmania.task"><li>{$record:title}</li></ul>
	<InMemoryTableStore {UserTableStore}/>
	<DurableObjectStore binding="TABLES" {(PackageTableStore, RuntimeTableStore)}/>
	<ServeRecords/>
	<ClientIoRoute/>
</Router>"#;

/// Someone looking at the page: their runtime, and each collection it was told
/// changed.
struct Reader {
	world: World,
	told: Store<Vec<Nsid>>,
}

impl Reader {
	/// The page of the runtime at `url`, signed in to by `account` where one
	/// is given, once its runtime has joined.
	async fn open(url: &str, service: &str, account: Option<&Pds>) -> Self {
		let told = Store::<Vec<Nsid>>::default();
		let joined = Store::<Vec<()>>::default();
		let mut world = open_page_at(DOCUMENT, url, service, |world| {
			world.add_observer(move |ev: On<CollectionChange>| {
				told.push(ev.event().collection.clone());
			});
			world.add_observer(move |_: On<SocketReady>| joined.push(()));
		})
		.await;
		if let Some(account) = account {
			sign_in(&mut world, account).await;
		}
		let mut reader = Self { world, told };
		reader.until("joined", |_| !joined.is_empty()).await;
		reader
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

	/// The first row shown.
	fn row(&mut self) -> Entity {
		self.world.query_once::<(Entity, &RecordRow)>()[0].0
	}
}

/// Two people share a list, `ada` and `ben` of the runtime at `url`, and
/// somebody signed in to nothing looks at the same page.
pub(super) async fn suite(url: &str, service: &str, [ada, ben]: [&Pds; 2]) {
	let mut ada = Reader::open(url, service, Some(ada)).await;
	let mut ben = Reader::open(url, service, Some(ben)).await;
	let mut stranger = Reader::open(url, service, None).await;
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

/// A native runtime, the partition hosted in its process.
#[beet_core::test(timeout_ms = 120_000)]
async fn a_native_runtime_tells_its_readers() {
	let served = ServedPds::spawn().await;
	let [ada, ben] = people(&served).await;
	let (dir, store) = (TempDir::new_ws().unwrap(), BlobStore::temp());
	let runtime = ServedRuntime::spawn(
		DOCUMENT.to_string(),
		&store,
		&dir,
		served.plc.resolver(),
	)
	.await;
	suite(&runtime.url, &runtime.service, [&ada, &ben]).await;
}
