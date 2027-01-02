//! A page shows who it is for the package's records they may read, and none of
//! any other, by every way out of one: one package holding a word each reader
//! may or may not see, looked for in the whole of what each is answered.
use crate::launch::test_package;
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_scene::prelude::*;

/// What anyone, a member and an admin alone may read, each holding a word of
/// its own, and every kind of page showing all three.
const MAIN: &str = r#"<Router {(CacheHeaders, CacheHeadersMiddleware)}>
	<Package name="notes" version="0.1.0"/>
	<Collection name="org.beet.core.packageMember" owner="package"
		read="members" create="role:admin" delete="role:admin"/>
	<Collection name="org.beet.beetmania.notice" owner="package"
		read="anyone" create="role:admin"><StringField name="text"/></Collection>
	<Collection name="org.beet.beetmania.todo" owner="package"
		read="members" create="role:admin"><StringField name="text"/></Collection>
	<Collection name="org.beet.beetmania.ledger" owner="package"
		read="role:admin" create="role:admin"><StringField name="text"/></Collection>
	{STORE}
	<ServeRecords/>
	<ServerIslands/>
	<RssFeed/>
	<SearchIndex/>
	<Route path="scene" {ScenePage{document:"List.bsx"}}/>
	<Route path="layout" {Layout(Document("Shell.bsx"))}><Route path="" {ScenePage{document:"Plain.bsx"}}/></Route>
	<Route path="one" {ScenePage{document:"One.bsx"}}/>
	<Route path="prefab" {PrefabPage}><template><Instance document="List.bsx"/></template></Route>
	<Route path="island" {ScenePage{document:"Island.bsx"}}/>
	<Route path="fixed" {FixedPage}><Instance document="List.bsx"/></Route>
	<RoutesFolder src="routes"/>
</Router>"#;

/// The store line most tests use: in memory, linked and readable from build.
const IN_MEMORY: &str = "<InMemoryTableStore {PackageTableStore}/>";

/// The store line the cold-start test uses: durable tables whose directory is
/// attached only after the build has read, as a served runtime attaches it
/// after its settle.
const DURABLE: &str =
	r#"<DurableObjectStore binding="TABLES" {PackageTableStore}/>"#;

const LIST: &str = r#"<article>
	<ul bx:for="$collection:org.beet.beetmania.notice"><li title=$record:text>{$record:text}</li></ul>
	<ul bx:for="$collection:org.beet.beetmania.todo"><li title=$record:text>{$record:text}</li></ul>
	<ul bx:for="$collection:org.beet.beetmania.ledger"><li title=$record:text>{$record:text}</li></ul>
</article>"#;

/// Each word, and the collection whose one record holds it.
const WORDS: [(&str, &str); 3] = [
	("Greeting", "org.beet.beetmania.notice"),
	("Sowing", "org.beet.beetmania.todo"),
	("Reaping", "org.beet.beetmania.ledger"),
];

/// How a reader asks.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Reader {
	/// Signed out, over a server.
	Nobody,
	/// The process itself, for nobody.
	InProcess,
	/// Signed in and no member.
	Stranger,
	Member,
	Admin,
	/// Whoever runs the process, at its command line.
	Operator,
}

impl Reader {
	const ALL: [Self; 6] = [
		Self::Operator,
		Self::Nobody,
		Self::InProcess,
		Self::Stranger,
		Self::Member,
		Self::Admin,
	];

	/// How many of [`WORDS`] they may read.
	fn reads(&self) -> usize {
		match self {
			Self::Nobody | Self::InProcess | Self::Stranger => 1,
			Self::Member => 2,
			Self::Admin | Self::Operator => 3,
		}
	}
}

struct Site {
	world: World,
	router: Entity,
	owner: Caller,
}

impl Site {
	async fn new() -> Self {
		let mut site = Self::build().await;
		for (word, collection) in WORDS {
			site.create(collection, "kept", value!({ "text": word }))
				.await;
		}
		let member = PackageMember::key_of(member().did().unwrap()).unwrap();
		site.create(
			PackageMember::COLLECTION.as_str(),
			member.as_str(),
			value!({ "name": "bea.example" }),
		)
		.await;
		site
	}

	/// The package built, its routes and its empty in-memory store among them,
	/// no record created yet.
	async fn build() -> Self { Self::build_with(IN_MEMORY).await }

	/// [`build`](Self::build) with `store` as the package's table store line,
	/// ie [`DURABLE`] for the cold-start test.
	async fn build_with(store: &str) -> Self {
		let main = MAIN.replace("{STORE}", store);
		let mut world = (AsyncPlugin, RouterPlugin).into_world();
		world.insert_resource(RuntimeConfig {
			homepage: Some(Url::coerce("https://beetmania.example")),
			..default()
		});
		let one = WORDS
			.map(|(_, collection)| {
				format!(
					"<p {{Record{{id:\"{collection}/kept\"}}}}>{{$record:text}}</p>"
				)
			})
			.concat();
		let one = format!("<article>{one}</article>");
		let shell = format!("<html><body>{LIST}<slot/></body></html>");
		let island = format!(
			"<article><ServerIsland name=\"live\" {{CacheHeaders{{edge_max_age: \"60s\"}}}}>{LIST}</ServerIsland></article>"
		);
		let post = "+++\ntitle = \"Post\"\ncreated = \"2026-01-02\"\n+++\n\n<Instance document=\"List.bsx\"/>\n";
		let router = test_package::load_own_files(&mut world, &[
			("main.bsx", &main),
			("List.bsx", LIST),
			("Plain.bsx", "<p>\"plain\"</p>"),
			("One.bsx", &one),
			("Shell.bsx", &shell),
			("Island.bsx", &island),
			("routes/post.md", post),
		])
		.await;
		let owner = world.with_state::<LinkedPackageQuery, _>(|linked| {
			linked.get(router).unwrap().loader().pds().did().clone()
		});
		Self {
			world,
			router,
			owner: Caller::Account(owner),
		}
	}

	/// Attach `tables` to the package's durable store, as a served runtime
	/// attaches its directory after the build has settled.
	fn attach_tables(&mut self, tables: &TempDir) {
		let store = self
			.world
			.query_filtered::<Entity, With<DurableObjectStore>>()
			.single(&self.world)
			.unwrap();
		self.world.entity_mut(store).insert(
			DurableObjectStore::new("TABLES").with_dir(tables.path().clone()),
		);
	}

	async fn create(&mut self, collection: &str, key: &str, value: Value) {
		let ops = vec![RecordOp::Create { value }];
		let request = Request::post(format!(
			"{}/{}",
			RecordsClient::PATH,
			RecordsClient::CHANGE_RECORD
		))
		.with_param("collection", collection)
		.with_param("rkey", key)
		.with_body(MediaType::Json.serialize(&RecordChange::new(ops)).unwrap())
		.with_content_type(MediaType::Json);
		self.ask(Reader::Admin, request)
			.await
			.status()
			.xpect_eq(StatusCode::OK);
		AsyncRunner::settle_async_tasks(&mut self.world).await;
	}

	async fn ask(&mut self, reader: Reader, request: Request) -> Response {
		let mut request = match reader {
			Reader::InProcess => request,
			Reader::Operator => {
				let (parts, body) = request.into_parts();
				let parts = parts.with_arrived_by(ArrivedBy::CommandLine);
				Operator::stamp(Request::from_parts(parts, body))
			}
			_ => Arrival::now().stamp(request),
		};
		if let Some(caller) = match reader {
			Reader::Stranger => stranger().xsome(),
			Reader::Member => member().xsome(),
			Reader::Admin => self.owner.clone().xsome(),
			_ => None,
		} {
			request.extensions.insert(caller);
		}
		self.world.entity_mut(self.router).exchange(request).await
	}

	/// Which of [`WORDS`] the whole answer to `path` holds, its headers
	/// included.
	async fn words(
		&mut self,
		reader: Reader,
		path: &str,
		accept: MediaType,
	) -> Vec<&'static str> {
		let request = Request::get(path).with_accept(accept.clone());
		let response = self.ask(reader, request).await;
		response.status().xpect_eq(StatusCode::OK);
		// what is for somebody is kept by nobody else
		let kept = response
			.headers
			.get::<header::CacheControl>()
			.and_then(Result::ok)
			.unwrap_or_default();
		if !matches!(reader, Reader::Nobody | Reader::InProcess)
			&& accept == MediaType::Html
			&& path != "fixed"
		{
			kept.xpect_contains("no-store");
		}
		let headers = format!("{:?}", response.headers);
		let body = response.bytes().await.unwrap();
		let body = String::from_utf8_lossy(&body);
		WORDS
			.into_iter()
			.map(|(word, _)| word)
			.filter(|word| body.contains(word) || headers.contains(word))
			.collect()
	}
}

fn member() -> Caller {
	Caller::Account(Did::parse("did:web:beetmaker.beet.org").unwrap())
}

fn stranger() -> Caller {
	Caller::Account(Did::parse("did:web:beetlover.beet.org").unwrap())
}

fn may_read(reader: Reader) -> Vec<&'static str> {
	WORDS[..reader.reads()]
		.iter()
		.map(|(word, _)| *word)
		.collect()
}

/// The page at `path`, built for each request, shows each reader what they
/// may read, in whatever it is answered as and however it reads them.
///
/// REGRESSION: it showed whoever asked every record of the package's own,
/// whatever the records route refused them.
async fn assert_shows_what_its_reader_may_read(path: &str) {
	let mut site = Site::new().await;
	for reader in Reader::ALL {
		for accept in [MediaType::Html, MediaType::Markdown] {
			(
				reader,
				accept.clone(),
				site.words(reader, path, accept.clone()).await,
			)
				.xpect_eq((reader, accept, may_read(reader)));
		}
		// a page as data holds a list's template, and the record shown by
		// itself
		let data = match path {
			"one" => may_read(reader),
			_ => default(),
		};
		(reader, site.words(reader, path, MediaType::Json).await)
			.xpect_eq((reader, data));
	}
}

#[beet_core::test]
async fn a_scene_shows_what_its_reader_may_read() {
	assert_shows_what_its_reader_may_read("scene").await;
}

#[beet_core::test]
async fn a_page_in_a_layout_shows_what_its_reader_may_read() {
	assert_shows_what_its_reader_may_read("layout").await;
}

#[beet_core::test]
async fn a_record_by_itself_shows_what_its_reader_may_read() {
	assert_shows_what_its_reader_may_read("one").await;
}

#[beet_core::test]
async fn a_prefab_shows_what_its_reader_may_read() {
	assert_shows_what_its_reader_may_read("prefab").await;
}

#[beet_core::test]
async fn a_post_shows_what_its_reader_may_read() {
	assert_shows_what_its_reader_may_read("post").await;
}

#[beet_core::test]
async fn an_island_shows_what_its_reader_may_read() {
	assert_shows_what_its_reader_may_read("_server-islands/island/live").await;
}

/// A page holding an island says nothing of what the island shows, and one
/// answered whole holds what its reader may read.
#[beet_core::test]
async fn a_page_with_an_island_shows_what_its_reader_may_read() {
	let mut site = Site::new().await;
	for reader in Reader::ALL {
		site.words(reader, "island", MediaType::Html)
			.await
			.is_empty()
			.xpect_true();
		site.words(reader, "island", MediaType::Markdown)
			.await
			.xpect_eq(may_read(reader));
	}
}

/// One tree answering every request is for anyone from the first time
/// somebody other than whoever runs the process asks for it, whoever asks
/// then.
#[beet_core::test]
async fn a_shared_page_shows_what_anyone_may_read() {
	let mut site = Site::new().await;
	site.words(Reader::Operator, "fixed", MediaType::Html)
		.await
		.xpect_eq(may_read(Reader::Operator));
	for reader in [
		Reader::Nobody,
		Reader::Admin,
		Reader::Operator,
		Reader::Member,
		Reader::Nobody,
	] {
		site.words(reader, "fixed", MediaType::Html)
			.await
			.xpect_eq(may_read(Reader::Nobody));
	}
}

/// What draws pages with no reader holds what anyone may read, whoever asks
/// for it.
#[beet_core::test]
async fn a_feed_and_an_index_hold_what_anyone_may_read() {
	let mut site = Site::new().await;
	for reader in Reader::ALL {
		for path in ["rss.xml", "search-index.json"] {
			let response = site.ask(reader, Request::get(path)).await;
			let text = response.text().await.unwrap();
			for (word, _) in WORDS {
				(path, reader, word, text.contains(word)).xpect_eq((
					path,
					reader,
					word,
					word == "Greeting",
				));
			}
		}
	}
}

/// What is not its reader's to see is no fault of the page's, so a served
/// page's refusals are never warned of, naming each reader in the log.
#[beet_core::test]
async fn a_refusal_on_a_served_page_is_no_warning() {
	let mut site = Site::new().await;
	site.world
		.insert_resource(bevy::ecs::error::FallbackErrorHandler(|err, _| {
			assert_eq!(
				err.severity(),
				bevy::ecs::error::Severity::Debug,
				"{err}"
			);
		}));
	for reader in [Reader::Nobody, Reader::Member, Reader::Stranger] {
		site.words(reader, "scene", MediaType::Html)
			.await
			.xpect_eq(may_read(reader));
	}
}

/// A fixed page, the package's records in its store but not taken into the one
/// shared tree it serves, asked as a server just up is: it must never answer
/// `200` with its lists empty under a cache that keeps that the whole minute,
/// the records being there to read.
#[beet_core::test(timeout_ms = 30_000)]
async fn a_fixed_page_asked_before_its_lists_are_read() {
	let tables = TempDir::new_ws().unwrap();
	// a run that wrote the records to the durable tables and stopped
	{
		let mut writer = Site::build_with(DURABLE).await;
		writer.attach_tables(&tables);
		AsyncRunner::settle_async_tasks(&mut writer.world).await;
		for (word, collection) in WORDS {
			writer
				.create(collection, "kept", value!({ "text": word }))
				.await;
		}
	}
	// a run that starts on the same tables: its tree is built and read over a
	// store not yet attached, then the tables holding the records attached in
	// place, as a served runtime attaches its directory after its settle
	let mut site = Site::build_with(DURABLE).await;
	site.attach_tables(&tables);
	// asked as soon as it listens, for nobody: it must never answer `200` with
	// its lists empty under a cache that keeps that, the notice being there to
	// read. It holds the notice, or says it is not ready and is kept by nobody.
	let response = site
		.ask(
			Reader::Nobody,
			Request::get("fixed").with_accept(MediaType::Html),
		)
		.await;
	let status = response.status();
	let cache = format!(
		"{}",
		response
			.headers
			.get::<header::CacheControl>()
			.and_then(Result::ok)
			.unwrap_or_default()
	);
	let body = response.bytes().await.unwrap();
	let body = String::from_utf8_lossy(&body);
	let empty = WORDS.iter().all(|(word, _)| !body.contains(word));
	let cacheable = !cache.contains("no-store");
	(
		"a cacheable empty answer",
		status == StatusCode::OK && empty && cacheable,
	)
		.xpect_eq(("a cacheable empty answer", false));
	// the notice is there to read, so once read nobody sees it
	AsyncRunner::settle_async_tasks(&mut site.world).await;
	site.words(Reader::Nobody, "fixed", MediaType::Html)
		.await
		.xpect_eq(vec!["Greeting"]);
}

/// The same page asked of a real server over http ([`ServedRuntime`]).
#[cfg(all(
	feature = "testing",
	feature = "atproto",
	feature = "http",
	feature = "sqlite"
))]
mod served {
	use super::*;

	/// The smallest package a real server can serve the cold-start scenario from: a
	/// fixed page over one `anyone` collection, its records in a durable store.
	const SERVE_DOC: &str = r#"<Router {(CacheHeaders, CacheHeadersMiddleware)}>
	<Package name="notes" version="0.1.0"/>
	<Collection name="org.beet.beetmania.notice" owner="package"
		read="anyone" create="role:admin"><StringField name="text"/></Collection>
	<DurableObjectStore binding="TABLES" {PackageTableStore}/>
	<ServeRecords/>
	<Route path="fixed" {FixedPage}><Instance document="List2.bsx"/></Route>
</Router>"#;

	const LIST2: &str = r#"<article><ul bx:for="$collection:org.beet.beetmania.notice"><li title=$record:text>{$record:text}</li></ul></article>"#;

	/// The fixed page, asked of a real server started on a store a previous run
	/// wrote and stopped, from the first moment it answers, over and over and on
	/// twenty fresh starts: it is whole or says it is not ready, never a cacheable
	/// empty `200`. A server attaches its store before its listener binds (a
	/// served runtime `with_dir`s before it signals it is up), so no request
	/// precedes the lists it reads.
	///
	/// REGRESSION: a fixed page asked as a server just up answered `200` with its
	/// lists empty under a cache that kept that the whole minute.
	#[beet_core::test(timeout_ms = 120_000)]
	async fn a_real_server_never_serves_a_cacheable_empty_fixed_page() {
		let tables = TempDir::new_ws().unwrap();
		let store = BlobStore::temp();
		store
			.insert(&fwd_path!("List2.bsx"), LIST2.to_string())
			.await
			.unwrap();
		// one run writes the package's record to the store and stops
		{
			let run = ServedRuntime::spawn(
				SERVE_DOC.to_string(),
				&store,
				&tables,
				DidResolver::default(),
			)
			.await;
			let owner = run
				.router
				.with_state::<LinkedPackageQuery, _>(|router, linked| {
					linked.get(router).unwrap().loader().pds().did().clone()
				})
				.await
				.unwrap();
			let ops = vec![RecordOp::Create {
				value: value!({ "text": "Greeting" }),
			}];
			let mut request = Arrival::now().stamp(
				Request::post(format!(
					"{}/{}",
					RecordsClient::PATH,
					RecordsClient::CHANGE_RECORD
				))
				.with_param("collection", "org.beet.beetmania.notice")
				.with_param("rkey", "kept")
				.with_body(
					MediaType::Json.serialize(&RecordChange::new(ops)).unwrap(),
				)
				.with_content_type(MediaType::Json),
			);
			request.extensions.insert(Caller::Account(owner.clone()));
			run.router
				.exchange(request)
				.await
				.status()
				.xpect_eq(StatusCode::OK);
			// the single writer has the record on disk before the run stops
			PackageTableStore::resolve(&run.router)
				.await
				.unwrap()
				.kept()
				.await
				.unwrap();
			run.stop().await;
		}
		// twenty fresh starts on the same store, each asked at once
		for start in 0..20 {
			let run = ServedRuntime::spawn(
				SERVE_DOC.to_string(),
				&store,
				&tables,
				DidResolver::default(),
			)
			.await;
			let response =
				run.router
					.exchange(Arrival::now().stamp(
						Request::get("fixed").with_accept(MediaType::Html),
					))
					.await;
			let status = response.status();
			let cache = format!(
				"{}",
				response
					.headers
					.get::<header::CacheControl>()
					.and_then(Result::ok)
					.unwrap_or_default()
			);
			let body = response.bytes().await.unwrap();
			let body = String::from_utf8_lossy(&body);
			let whole = body.contains("Greeting");
			let not_ready = status == StatusCode::SERVICE_UNAVAILABLE
				&& cache.contains("no-store");
			(
				start,
				"whole or not-ready, never a cacheable empty 200",
				whole || not_ready,
			)
				.xpect_eq((
					start,
					"whole or not-ready, never a cacheable empty 200",
					true,
				));
			run.stop().await;
		}
	}
}
