//! What a long thread costs: opening it, paging back, appending, asking a
//! model and holding it whole.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// The bytes this process holds in memory.
fn resident() -> u64 {
	fs_ext::read_to_string("/proc/self/statm")
		.ok()
		.and_then(|statm| statm.split(' ').nth(1)?.parse::<u64>().ok())
		.unwrap_or_default()
		* 4096
}

/// A thread of `count` posts of 300 bytes, two agents and a person taking
/// turns, one in a thousand 200 KB, over sqlite on disk.
async fn measure(count: usize) {
	let dir = TempDir::new().unwrap();
	let table = TableStore::new(SqliteStore::new(dir.join("thread.db")));
	table.store_try_create().await.unwrap();
	let store = ThreadStore::new(
		&ThreadStore::package(table, BlobStore::temp()),
		fwd_path!("threads"),
	)
	.unwrap();
	let thread = Thread::new("Long");
	let actors = vec![ThreadActor::user(), ThreadActor::agent()];
	let text = |index: usize| match index % 1000 {
		999 => "large ".repeat(200 * 1024 / 6),
		_ => format!("post {index:06} {}", "word ".repeat(58)),
	};
	let posts = (0..count)
		.map(|index| {
			AgentPost::new_text(
				match index % 2 {
					0 => ActorId::USER,
					_ => ActorId::AGENT,
				},
				thread.id(),
				text(index),
				PostStatus::Completed,
			)
		})
		.collect::<Vec<_>>();
	let mut report = Vec::new();
	let mut note = |name: &str, clock: Instant| {
		report.push(format!("{name} {:?}", clock.elapsed()));
	};

	let clock = Instant::now();
	store.store_thread(&thread, actors, posts).await.unwrap();
	note("create", clock);

	let clock = Instant::now();
	let found = store.newest().await.unwrap().unwrap();
	note("find", clock);

	let newest = Reach::Newest {
		count: 50,
		seed: false,
	};
	let clock = Instant::now();
	let mut records = store.open(&found, newest).await.unwrap();
	note("open 50", clock);

	let clock = Instant::now();
	for _ in 0..10 {
		let older = store.read_older(&found, &records).await.unwrap();
		records.merge_stored(older);
	}
	note("page back 10 times", clock);

	let newest_posts = records
		.posts()
		.iter()
		.rev()
		.map(|post| post.id())
		.collect::<Vec<_>>();
	drop(records);

	let clock = Instant::now();
	for index in 0..100 {
		let mut said = ThreadRecords::new();
		said.upsert_post(AgentPost::new_text(
			ActorId::USER,
			thread.id(),
			text(index),
			PostStatus::Completed,
		));
		store.append(&thread, &said).await.unwrap();
	}
	note("append 100, a flush each", clock);

	// a window that held all but those, ie a tab waking
	let clock = Instant::now();
	store
		.read_from(&thread, newest_posts[0], 1_000)
		.await
		.unwrap()
		.posts()
		.len()
		.xpect_eq(101);
	note("sync the 100", clock);

	// a turn ending after its last post landed says what it cost
	let clock = Instant::now();
	for post in newest_posts.iter().take(50) {
		let mut ended = ThreadRecords::new();
		ended.set_meta(ResponseMeta {
			post_id: *post,
			usage: Some(default()),
			..default()
		});
		store.append(&thread, &ended).await.unwrap();
	}
	note("describe 50 stored posts", clock);

	let clock = Instant::now();
	store
		.documents()
		.list_all::<Option<ResponseMeta>>(DocScan::beneath(
			ThreadPaths::posts(thread.id()).unwrap(),
		))
		.await
		.unwrap()
		.iter()
		.filter(|document| {
			document
				.value()
				.as_ref()
				.is_some_and(|meta| meta.usage.is_some())
		})
		.count()
		.xpect_eq(50);
	note("sum what it cost", clock);

	let clock = Instant::now();
	let records = store.open(&found, Reach::Whole).await.unwrap();
	note("open whole", clock);
	// a second grows the heap, the first filling what creating it freed
	let before = resident();
	let second = store.open(&found, Reach::Whole).await.unwrap();
	let held = ByteSize(resident().saturating_sub(before));
	second.posts().len().xpect_eq(records.posts().len());

	let clock = Instant::now();
	let shown = records.shown(..);
	let items = records.model_posts(&shown, &ActorId::AGENT, None);
	let blobs = RequestBlobs::default();
	let messages = items
		.into_iter()
		.map(|item| {
			completions_mapper::post_to_completions_message(
				&ActorId::AGENT,
				item,
				&blobs,
			)
			.unwrap()
			.len()
		})
		.sum::<usize>();
	note("build a context of it whole", clock);
	(messages >= count).xpect_true();
	cross_log!("{count} posts: {}, held whole {held}", report.join(", "));
}

/// Prints each measure of 10,000 and 100,000 posts.
#[ignore = "measures rather than checks"]
#[beet_core::test(timeout_ms = 600_000)]
async fn measures_a_long_thread() {
	for count in [10_000, 100_000] {
		measure(count).await;
	}
}
