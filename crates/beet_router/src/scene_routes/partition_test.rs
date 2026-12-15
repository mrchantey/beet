//! The actions every host is tested with, run inside their package's
//! tables ([`PartitionAction`]) and authored as registered actions so a
//! Worker's document declares them as the native tests do
//! ([`WORKER_ENTRY`]), beside [`table_test`]'s rows.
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

/// Reads the count through its scope, waits, then writes one more with no
/// precondition, answering the count it wrote: two run at once lose a
/// write unless their host runs them one at a time.
#[action]
#[derive(Debug, Default, Clone, Component, Reflect)]
#[reflect(Component, Default)]
#[require(PartitionAction)]
pub async fn PartitionTestCount(
	cx: ActionContext<Request>,
) -> Result<Response> {
	let rows = PartitionScope::of(&cx.input)?
		.store()
		.table::<table_test::NamedRow>();
	let count = rows.get("count").await?.map_or(0, |row| row.value);
	time_ext::sleep_millis(20).await;
	rows.put(table_test::NamedRow::new("count", count + 1))
		.await?;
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
#[reflect(Component, Default)]
#[require(PartitionAction)]
pub async fn PartitionTestWrites(
	/// Fail once every write is made.
	#[param]
	fail: bool,
	cx: ActionContext<Request>,
) -> Result<Response> {
	let rows = PartitionScope::of(&cx.input)?
		.store()
		.table::<table_test::NamedRow>();
	rows.put(table_test::NamedRow::new("first", 1)).await?;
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
	let rows = lobby.table::<table_test::NamedRow>();
	let (action, write) = beet_core::exports::futures_lite::future::zip(
		lobby.call(Request::post("/count")),
		async {
			time_ext::sleep_millis(5).await;
			rows.put(table_test::NamedRow::new("count", 100)).await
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

/// Registers the actions, so a document declares them.
pub(crate) fn install(app: &mut App) {
	app.register_type::<PartitionTestCount>()
		.register_type::<PartitionTestOwn>()
		.register_type::<PartitionTestOther>()
		.register_type::<PartitionTestWrites>()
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
