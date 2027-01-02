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
use std::sync::Arc;
use std::sync::Mutex;

const TASK: Nsid = nsid!("org.beet.beetmania.task");
const DIARY: Nsid = nsid!("org.beet.beetmania.diary");
/// What anyone reads, so whoever has joined is told of it.
const NOTICE: Nsid = nsid!("org.beet.beetmania.notice");
/// What the package's members read, whoever signs in putting anybody in the
/// list of them.
const MINUTE: Nsid = nsid!("org.beet.beetmania.minute");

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
	<Collection name="org.beet.beetmania.notice" owner="package" key="tid"
		read="anyone" create="signed-in" set="author" delete="author">
		<StringField name="title"/>
	</Collection>
	<Collection name="org.beet.beetmania.minute" owner="package" key="tid"
		read="members" create="members" set="members" delete="members">
		<StringField name="title"/>
	</Collection>
	<Collection name="org.beet.core.packageMember" owner="package"
		read="signed-in" create="signed-in" delete="signed-in"/>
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
		self.leave();
		settle(&mut self.world).await;
		self.joins().await;
	}

	/// Sign out, nothing of it having run yet.
	fn leave(&mut self) {
		let mut user = self.world.global_mut();
		user.remove::<Pds>();
		user.insert(UserAccount::default());
		user.trigger(|entity| UserAccountChanged { entity });
	}

	/// Tell this runtime that `collection` changed, nothing of it having run
	/// yet.
	fn tell(&mut self, collection: Nsid) {
		let told = self.world.spawn_empty().id();
		self.world
			.entity_mut(told)
			.trigger_target(CollectionChange::new(collection));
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

	/// Wait for the tasks shown to be `expected` as `writer` saves them, its
	/// runtime run beside this one.
	async fn sees(&mut self, writer: &mut Reader, expected: &[&str]) {
		let started = Instant::now();
		while titles(&mut self.world) != expected
			&& started.elapsed() < Duration::from_secs(20)
		{
			settle(&mut writer.world).await;
			settle(&mut self.world).await;
			time_ext::sleep_millis(20).await;
		}
		self.shows(expected).await;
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

	/// Put `account` in the package's list of members, shown here.
	async fn let_in(&mut self, account: &Pds) {
		let list = self.world.query_once::<(Entity, &RecordRows)>()[0].0;
		let key = PackageMember::key_of(account.did()).unwrap();
		self.world.entity_mut(list).trigger(|entity| CreateRecord {
			entity,
			collection: PackageMember::COLLECTION,
			value: value!({ "name": "somebody" }),
			key: Some(key.clone()),
		});
		self.until("let in", |world| Self::listed(world, &key).is_some())
			.await;
	}

	/// Take `account` out of the package's list of members, shown here.
	async fn take_out(&mut self, account: &Pds) {
		let key = PackageMember::key_of(account.did()).unwrap();
		let row = Self::listed(&mut self.world, &key).unwrap();
		self.world
			.entity_mut(row)
			.trigger(|entity| DeleteRecord { entity });
		self.until("taken out", |world| Self::listed(world, &key).is_none())
			.await;
	}

	/// The row of the record `key`.
	fn listed(world: &mut World, key: &Rkey) -> Option<Entity> {
		world
			.query_once::<(Entity, &RecordRow)>()
			.into_iter()
			.find(|(_, row)| row.entry == RowEntry::Record(key.clone()))
			.map(|(row, _)| row)
	}

	/// Read every list shown again, as a page loaded afresh does.
	async fn reads_again(&mut self) {
		FollowedCollection::read_all_again(&mut self.world);
		settle(&mut self.world).await;
	}

	/// How many changes of `collection` this was told of.
	fn told_of(&self, collection: &Nsid) -> usize {
		self.told
			.get()
			.iter()
			.filter(|told| *told == collection)
			.count()
	}

	/// The first row shown.
	fn row(&mut self) -> Entity {
		self.world.query_once::<(Entity, &RecordRow)>()[0].0
	}
}

/// Two people share a list, `ada` and `ben` of the runtime at `url`, and
/// somebody signed in to nothing looks at the same page.
pub(super) async fn suite(url: &str, service: &str, [ada, ben]: [&Pds; 2]) {
	let ben_account = ben;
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
	ben.sees(&mut ada, &["water the beans"]).await;
	ben.row().xpect_eq(row);

	ben.world
		.entity_mut(row)
		.trigger(|entity| DeleteRecord { entity });
	ada.sees(&mut ben, &[]).await;
	stranger.shows(&[]).await;
	// what else the package keeps beside them is nobody's to hear of, and the
	// tasks are only theirs who may read them
	post_notice(url, service, ben_account, [&mut stranger]).await;
	stranger.told.get().xpect_eq(vec![NOTICE]);
}

/// `account` posts what everyone is told of, which each of `readers` hears
/// after all that went before it.
async fn post_notice<const COUNT: usize>(
	url: &str,
	service: &str,
	account: &Pds,
	readers: [&mut Reader; COUNT],
) {
	let posted = readers
		.iter()
		.map(|reader| reader.told_of(&NOTICE) + 1)
		.collect::<Vec<_>>();
	let mut poster = Reader::open(url, service, &[NOTICE], Some(account)).await;
	poster.write(NOTICE, "the gate is open").await;
	poster.hears(1).await;
	for (reader, count) in readers.into_iter().zip(posted) {
		let told = reader.told;
		reader
			.until("told of the notice", |_| {
				told.get().iter().filter(|told| **told == NOTICE).count()
					>= count
			})
			.await;
	}
}

/// `ada` is in the package's list of members and `ben` is not, somebody signed
/// in to nothing looking at the same page: only who may read the members' minutes
/// is told that they changed, `ben` once let in and once more as he is taken out.
pub(super) async fn members_suite(
	url: &str,
	service: &str,
	[ada, ben]: [&Pds; 2],
) {
	let lists = &[PackageMember::COLLECTION];
	let mut door = Reader::open(url, service, lists, Some(ada)).await;
	door.let_in(ada).await;
	let mut writer = Reader::open(url, service, &[MINUTE], Some(ada)).await;
	let mut member = Reader::open(url, service, &[MINUTE], Some(ada)).await;
	let mut other = Reader::open(url, service, &[MINUTE], Some(ben)).await;
	let mut stranger = Reader::open(url, service, &[MINUTE], None).await;

	writer.write(MINUTE, "the roof").await;
	writer.shows(&["the roof"]).await;
	member.shows(&["the roof"]).await;
	post_notice(url, service, ben, [&mut other, &mut stranger]).await;
	for reader in [&mut other, &mut stranger] {
		reader.told.get().xpect_eq(vec![NOTICE]);
		reader.shows(&[]).await;
	}

	// let in, and hearing from the read that says so
	door.let_in(ben).await;
	other.reads_again().await;
	other.shows(&["the roof"]).await;
	writer.write(MINUTE, "the fence").await;
	writer.shows(&["the fence", "the roof"]).await;
	other.shows(&["the fence", "the roof"]).await;
	other.told_of(&MINUTE).xpect_eq(1);
	let told = other.told.len();

	// taken out, and told of one more at most
	door.take_out(ben).await;
	writer.write(MINUTE, "the well").await;
	writer.shows(&["the fence", "the roof", "the well"]).await;
	other.hears(told + 1).await;
	other.reads_again().await;
	writer.write(MINUTE, "the gate").await;
	writer
		.shows(&["the fence", "the gate", "the roof", "the well"])
		.await;
	member
		.shows(&["the fence", "the gate", "the roof", "the well"])
		.await;
	post_notice(url, service, ben, [&mut other, &mut stranger]).await;
	other.told_of(&MINUTE).xpect_eq(2);
	stranger.told.get().xpect_eq(vec![NOTICE; 2]);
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
	laptop.sees(&mut phone, &["ada's day"]).await;
	other.write(DIARY, "ben's day").await;
	other.shows(&["ben's day"]).await;
	other.hears(1).await;
	let row = laptop.row();
	laptop
		.world
		.entity_mut(row)
		.trigger(|entity| DeleteRecord { entity });
	phone.sees(&mut laptop, &[]).await;
	other.shows(&["ben's day"]).await;
	phone.sign_out().await;
	let told = phone.told_of(&DIARY);
	laptop.write(DIARY, "ada's night").await;
	laptop.shows(&["ada's night"]).await;

	post_notice(url, service, ben, [&mut phone, &mut other, &mut stranger])
		.await;
	[&phone, &other, &stranger]
		.map(|reader| reader.told_of(&DIARY))
		.xpect_eq([told, 1, 0]);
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

/// A native runtime tells nobody of a members' list but its members.
#[beet_core::test(timeout_ms = 120_000)]
async fn a_native_runtime_tells_its_members() {
	let served = ServedPds::spawn().await;
	let [ada, ben] = people(&served).await;
	let (dir, store) = (TempDir::new_ws().unwrap(), BlobStore::temp());
	let runtime = ServedRuntime::spawn(
		document(&[MINUTE]),
		&store,
		&dir,
		served.plc.resolver(),
	)
	.await;
	members_suite(&runtime.url, &runtime.service, [&ada, &ben]).await;
}

/// A page signed out of asks its origin for nothing that nobody signed out may
/// read, whatever has it read again before it lets go of what it showed: the
/// account going, and a change told as it goes.
#[beet_core::test(timeout_ms = 120_000)]
async fn a_page_signed_out_asks_for_nothing_refused() {
	let served = ServedPds::spawn().await;
	let [ada, _] = people(&served).await;
	let (dir, store) = (TempDir::new_ws().unwrap(), BlobStore::temp());
	let runtime = ServedRuntime::spawn(
		document(&[TASK]),
		&store,
		&dir,
		served.plc.resolver(),
	)
	.await;
	// shown to whoever is signed in, with a button to who may add to it
	let document = DOCUMENT.replace(
		"{list}",
		"<Show when=$entity:UserAccount/UserAccount.did><template>\
		<ul {RecordRows{collection:\"org.beet.beetmania.task\"}}>\
		<template><li>{$record:title}</li></template>\
		<li><button {HeldVerb{verb:RecordVerb::Create}}>Add</button></li>\
		</ul></template></Show>",
	);
	let mut world =
		open_page_at(&document, &runtime.url, &runtime.service, |_| {}).await;
	// what the page asks its origin as nobody, an account's calls going
	// through its own server, but the patches, which anyone reads
	let asked = Store::<Vec<String>>::default();
	let origin = RecordsClient::new("records:origin", move |request| {
		let is_patches = request.get_param("collection")
			== Some(PatchRecord::COLLECTION.as_str());
		let answer = match is_patches {
			true => Response::with_json(&RecordsPage {
				records: default(),
				cursor: None,
				member: None,
			}),
			false => {
				asked.push(request.url().to_string());
				Response::from_status(StatusCode::FORBIDDEN).xok()
			}
		};
		Box::pin(async move { answer })
	});
	world.insert_resource(
		OriginRecords::new(origin).with_service(runtime.service.clone()),
	);
	sign_in(&mut world, &ada).await;
	let mut page = Reader {
		world,
		told: default(),
	};
	page.write(TASK, "plant the beans").await;
	page.shows(&["plant the beans"]).await;
	asked.get().xpect_empty();

	page.leave();
	page.tell(TASK);
	page.shows(&[]).await;
	page.world.query_once::<&RecordRows>().xpect_empty();
	asked.get().xpect_empty();
}

/// What stands before a runtime, noting who reads its tasks.
struct Front {
	url: String,
	service: SmolStr,
	/// Who asked for the tasks, each time.
	asked: Arc<Mutex<Vec<Did>>>,
	/// Whose reading of the tasks waits, then to be told there are more.
	held: Arc<Mutex<Option<Did>>>,
}

impl Front {
	async fn spawn(runtime: &ServedRuntime, resolver: DidResolver) -> Self {
		let asked = Arc::<Mutex<Vec<Did>>>::default();
		let held = Arc::<Mutex<Option<Did>>>::default();
		// named once it is served
		let named = Arc::<Mutex<SmolStr>>::default();
		let router = runtime.router.clone();
		let noted = (asked.clone(), held.clone(), named.clone());
		let url = HttpServer::spawn_test(exchange_ext::handler_async(
			move |request: Request| {
				let (asked, held, named) = noted.clone();
				let (router, resolver) = (router.clone(), resolver.clone());
				async move {
					let is_reading =
						request.url().path().last().is_some_and(|method| {
							*method == RecordsClient::LIST_RECORDS.as_str()
						}) && request.get_param("collection")
							== Some(TASK.as_str());
					if !is_reading {
						return router.exchange(request).await;
					}
					let token = request
						.headers()
						.first_raw("authorization")
						.and_then(|value| value.strip_prefix("Bearer "))
						.expect("the tasks are asked for by nobody")
						.to_string();
					let service = named.lock().unwrap().clone();
					let caller = ServiceAuth::verify(
						&token,
						&service,
						&RecordsClient::LIST_RECORDS,
						&resolver,
						Timestamp::now(),
					)
					.await
					.unwrap()
					.iss;
					asked.lock().unwrap().push(caller.clone());
					let is_held =
						|| held.lock().unwrap().as_ref() == Some(&caller);
					if !is_held() {
						return router.exchange(request).await;
					}
					while is_held() {
						time_ext::sleep_millis(5).await;
					}
					Response::with_json(&RecordsPage {
						records: default(),
						cursor: Some(Rkey::parse("3lf2a7kq3xc2a").unwrap()),
						member: None,
					})
					.unwrap()
				}
			},
		))
		.await
		.replace("127.0.0.1", "localhost");
		let homepage = Url::parse(&url).unwrap();
		let service = RecordsClient::service(homepage.authority().unwrap());
		*named.lock().unwrap() = service.clone();
		runtime
			.world
			.with(move |world: &mut World| {
				world.resource_mut::<RuntimeConfig>().homepage = Some(homepage);
			})
			.await;
		Self {
			url,
			service,
			asked,
			held,
		}
	}

	/// How many times `account` asked for the tasks.
	fn asked_by(&self, account: &Pds) -> usize {
		self.asked
			.lock()
			.unwrap()
			.iter()
			.filter(|caller| *caller == account.did())
			.count()
	}

	/// Have whoever `account` is wait for the tasks, `None` nobody.
	fn hold(&self, account: Option<&Pds>) {
		*self.held.lock().unwrap() = account.map(|held| held.did().clone());
	}
}

/// One person signs out of a page and another signs in to it: nothing is read
/// from then on as who was there, whether told of just before, at the same
/// moment, or under way with more of its list to ask for.
#[beet_core::test(timeout_ms = 120_000)]
async fn a_page_changing_hands_reads_as_who_is_there() {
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
	let front = Front::spawn(&runtime, served.plc.resolver()).await;
	let mut page =
		Reader::open(&front.url, &front.service, &[TASK], Some(&ada)).await;
	page.write(TASK, "plant the beans").await;
	page.shows(&["plant the beans"]).await;
	front.asked_by(&ada).xpect_greater_than(0);

	// told just before, and in the same moment
	let asked = front.asked_by(&ada);
	page.tell(TASK);
	page.leave();
	sign_in(&mut page.world, &ben).await;
	page.tell(TASK);
	page.shows(&["plant the beans"]).await;
	front.asked_by(&ben).xpect_greater_than(0);
	front.asked_by(&ada).xpect_eq(asked);

	// under way, with more to ask for
	let asked = front.asked_by(&ben);
	front.hold(Some(&ben));
	page.tell(TASK);
	while front.asked_by(&ben) == asked {
		page.world.update_local();
		time_ext::sleep_millis(5).await;
	}
	page.leave();
	front.hold(None);
	sign_in(&mut page.world, &ada).await;
	page.shows(&["plant the beans"]).await;
	front.asked_by(&ben).xpect_eq(asked + 1);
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
