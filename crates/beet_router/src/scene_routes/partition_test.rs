//! The actions every host is tested with, run inside their package's
//! tables ([`PartitionAction`]) and authored as registered actions so a
//! Worker's document declares them as the native tests do
//! ([`WORKER_ENTRY`]), keeping their count in [`PartitionTestRow`]'s
//! collection.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// The entry a Worker built with `beet/testing` serves to run the case set
/// in its objects: its package's tables a [`DurableObjectStore`] mounted
/// signed at `/tables`, this module's actions routes beside them, and
/// `/interleave` sending an action and a wire write to one object at once
/// from inside the Worker.
pub const WORKER_ENTRY: &str =
	include_str!("../../tests/fixtures/partition_actions.bsx");

/// A row the test actions keep, its collection granting the two that write
/// it, `action:count` and `action:writes`, and hoisted by each, so a
/// package declaring them reaches it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Reflect)]
pub struct PartitionTestRow {
	/// The row's key.
	pub key: String,
	/// A counter or tag.
	pub value: i64,
}

impl PartitionTestRow {
	/// The row `key` holding `value`.
	pub fn new(key: impl Into<String>, value: i64) -> Self {
		Self {
			key: key.into(),
			value,
		}
	}
}

impl TableStoreRow for PartitionTestRow {
	fn key(&self) -> TableKey { self.key.as_str().into() }

	fn collection() -> Option<CollectionDecl> {
		let writers = || {
			[
				Grantee::Action(fwd_path!("count")),
				Grantee::Action(fwd_path!("writes")),
			]
		};
		CollectionDecl::table(
			DefId::of::<Self>().collection(),
			RecordKeyKind::Any,
			ValueSchema::of::<Self>(),
		)
		.with_grant(RecordVerb::Read, writers())
		.with_grant(RecordVerb::Create, writers())
		.with_grant(RecordVerb::Set, writers())
		.with_grant(RecordVerb::Delete, writers())
		.xsome()
	}
}

/// Reads the count through its scope, waits, then writes one more with no
/// precondition, answering the count it wrote: two run at once lose a
/// write unless their host runs them one at a time.
#[action]
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default, SceneMeta)]
#[require(PartitionAction)]
pub async fn PartitionTestCount(
	cx: ActionContext<Request>,
) -> Result<Response> {
	let rows = PartitionScope::of(&cx.input)?
		.store()
		.table::<PartitionTestRow>();
	let count = rows.get("count").await?.map_or(0, |row| row.value);
	time_ext::sleep_millis(20).await;
	rows.put(PartitionTestRow::new("count", count + 1)).await?;
	Response::ok_text((count + 1).to_string()).xok()
}

/// Calls `count` in its own partition through the package's tables, which
/// refuse an action rather than wait on it.
#[action]
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
#[require(PartitionAction)]
pub async fn PartitionTestOwn(cx: ActionContext<Request>) -> Result<Response> {
	PackageTableStore::resolve(&cx.caller)
		.await?
		.call(Request::post("/count"))
		.await
}

/// Calls `count` in partition `lobby` through the package's tables, which
/// refuse an action rather than wait on another partition.
#[action]
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
#[require(PartitionAction)]
pub async fn PartitionTestOther(
	cx: ActionContext<Request>,
) -> Result<Response> {
	PackageTableStore::resolve(&cx.caller)
		.await?
		.partition("lobby")?
		.call(Request::post("/count"))
		.await
}

/// Writes `first`, removes the count, then reads and scans its own
/// partition, answering what it saw, `<first> <count> <rows>`, then fails
/// where its request asks `?fail`, so none of it lands.
#[action]
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default, SceneMeta)]
#[require(PartitionAction)]
pub async fn PartitionTestWrites(
	/// Fail once every write is made.
	#[param]
	fail: bool,
	cx: ActionContext<Request>,
) -> Result<Response> {
	let rows = PartitionScope::of(&cx.input)?
		.store()
		.table::<PartitionTestRow>();
	rows.put(PartitionTestRow::new("first", 1)).await?;
	rows.remove("count").await?;
	let first = rows.get("first").await?.map_or(0, |row| row.value);
	let count = rows.get("count").await?.is_some();
	let seen = rows.get_all().await?.len();
	if fail {
		bevybail!("failed after its writes, which land with none of them");
	}
	Response::ok_text(format!("{first} {count} {seen}")).xok()
}

/// Runs `count` in partition `lobby` and, 5ms into it, writes the count
/// `100` over the wire, answering the count it then reads: `100` where the
/// host runs the write after the action, anything else where the write
/// landed between the action's read and its write. From a Worker's route,
/// an action and a wire request in flight to one object at once.
#[action]
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
pub async fn PartitionTestInterleave(
	cx: ActionContext<Request>,
) -> Result<Response> {
	let lobby = PackageTableStore::resolve(&cx.caller)
		.await?
		.partition("lobby")?;
	let rows = lobby.table::<PartitionTestRow>();
	let (action, write) = beet_core::exports::futures_lite::future::zip(
		lobby.call(Request::post("/count")),
		async {
			time_ext::sleep_millis(5).await;
			rows.put(PartitionTestRow::new("count", 100)).await
		},
	)
	.await;
	action?.into_result().await?;
	write?;
	rows.get("count")
		.await?
		.map_or(0, |row| row.value)
		.to_string()
		.xmap(Response::ok_text)
		.xok()
}

/// Names the directory of dids a Worker's document resolves its callers by,
/// one on this machine.
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
#[component(on_add = PartitionTestDirectory::on_add)]
pub struct PartitionTestDirectory {
	/// Where it answers.
	pub url: SmolStr,
}

impl PartitionTestDirectory {
	/// A build that signs nobody in resolves no dids.
	#[cfg_attr(not(feature = "atproto"), allow(unused_variables))]
	fn on_add(world: DeferredWorld, cx: HookContext) {
		#[cfg(feature = "atproto")]
		{
			let mut world = world;
			let plc_directory =
				world.get::<Self>(cx.entity).unwrap().url.clone();
			world
				.commands()
				.insert_resource(DidResolver { plc_directory });
		}
	}
}

/// Marks every note its caller keeps with the runtime as done, answering how
/// many were not: an action run as an account, over its records alone.
#[action]
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
#[require(PartitionAction = PartitionAction::Account)]
pub async fn PartitionTestFinish(
	cx: ActionContext<Request>,
) -> Result<Response> {
	const NOTES: &str = "org.beet.beetmania.note";
	let store = PartitionScope::of(&cx.input)?.store().clone();
	let mut finished = 0;
	for stored in store.scan_all(NOTES, default()).await? {
		let (key, _, row) = stored.into_parts();
		if row.field("done") == Some(&Value::Bool(true)) {
			continue;
		}
		let mut fields = row.into_map();
		fields.insert("done", true);
		store
			.put(NOTES, StoredRow::new(key, Row::new(fields))?, default())
			.await?;
		finished += 1;
	}
	Response::ok_text(finished.to_string()).xok()
}

/// Keeping its row, the action hoists its collection.
impl SceneMeta for PartitionTestCount {
	fn apply(cx: &mut SceneMetaContext) -> Result {
		PartitionTestRow::declare_collection(cx)
	}
}

/// Keeping its row, the action hoists its collection.
impl SceneMeta for PartitionTestWrites {
	fn apply(cx: &mut SceneMetaContext) -> Result {
		PartitionTestRow::declare_collection(cx)
	}
}

/// Registers the actions, so a document declares them.
pub(crate) fn install(app: &mut App) {
	app.register_type::<PartitionTestCount>()
		.register_type::<PartitionTestOwn>()
		.register_type::<PartitionTestOther>()
		.register_type::<PartitionTestWrites>()
		.register_type::<PartitionTestFinish>()
		.register_type::<PartitionTestDirectory>()
		.register_type::<PartitionTestInterleave>();
}

/// The actions of [`WORKER_ENTRY`], each at its path.
pub fn partition_routes() -> impl Bundle {
	children![
		route::new("count", PartitionTestCount),
		route::new("nested/own", PartitionTestOwn),
		route::new("nested/other", PartitionTestOther),
		route::new("writes", PartitionTestWrites),
	]
}
