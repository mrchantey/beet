//! A page shows a thread to whom its folder says reads it, and to anybody else
//! nothing of it, by every way out of one: a folder for each `read`, its thread
//! holding words looked for in the whole of what each reader is answered.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_router::prelude::*;
use beet_scene::prelude::*;

/// Each folder, and the `read` it is declared with.
const FOLDERS: [(&str, &str); 5] = [
	("open", r#"read="anyone""#),
	("accounts", r#"read="signed-in""#),
	("members", r#"read="members""#),
	("admins", r#"read="role:admin""#),
	("unsaid", ""),
];

/// What is said of each thread, its title, its author and its post.
const WORDS: [&str; 3] = ["Marigold", "Foxglove", "Periwinkle"];

/// The kinds of page showing a thread, each at its folder's name and this.
const PAGES: [&str; 3] = ["prefab", "document", "island"];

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

	/// How many of [`FOLDERS`] they may read, which are in that order.
	fn reads(&self) -> usize {
		match self {
			Self::Nobody | Self::InProcess => 1,
			Self::Stranger => 2,
			Self::Member => 3,
			Self::Admin => 4,
			Self::Operator => 5,
		}
	}
}

struct Site {
	world: World,
	router: Entity,
	owner: Caller,
	/// Where each folder's blobs are kept.
	_files: TempDir,
}

impl Site {
	async fn new() -> Self {
		let window = |name: &str| {
			format!(
				r#"<Thread bx:ref="{name}" {{PageWindow}}><Actor kind="Person" {{DocMeta{{title:"Ann"}}}}/></Thread>
<ThreadView {{ThreadRef($entity:{name})}}/>
<VoiceControls {{ThreadRef($entity:{name})}}/>
<CreatePostForm actor="ann" {{ThreadRef($entity:{name})}}/>"#
			)
		};
		let document = format!("<article>{}</article>", window("shown"));
		let island = format!(
			"<article><ServerIsland name=\"live\">{}</ServerIsland></article>",
			window("apart")
		);
		let folders = FOLDERS
			.map(|(name, read)| {
				let page = window(name);
				format!(
					r#"<InMemoryTableStore bx:ref="{name}_kept"/>
<DocFolder path="{name}" store=$entity:{name}_kept blobs=$entity:files partition="Child" backup="0s" {read}/>
<Route path="{name}/prefab" {{(PrefabPage, MountThreadStore{{path:"{name}"}})}}><template>{page}</template></Route>
<Route path="{name}/document" {{(ScenePage{{document:"Document.bsx"}}, MountThreadStore{{path:"{name}"}})}}/>
<Route path="{name}/island" {{(ScenePage{{document:"Island.bsx"}}, MountThreadStore{{path:"{name}"}})}}/>"#
				)
			})
			.join("\n");
		let files = TempDir::new().unwrap();
		let path = files.to_string();
		let main = format!(
			r#"<Router {{(CacheHeaders, CacheHeadersMiddleware)}}>
	<Package name="chats" version="0.1.0"/>
	<Collection name="org.beet.core.packageMember" owner="package"
		read="members" create="role:admin" delete="role:admin"/>
	<InMemoryTableStore {{PackageTableStore}}/>
	<ServeRecords/>
	<ServerIslands/>
	<SearchIndex/>
	<FsStore bx:ref="files" path="{path}"/>
	{folders}
	<Route path="written" {{FixedPage}}>
		<Thread bx:ref="written" {{DocMeta{{title:"Marigold"}}}}>
			<Participant role="User"><PostText text="Periwinkle"/></Participant>
		</Thread>
		<ThreadView {{ThreadRef($entity:written)}}/>
	</Route>
	<Route path="written-apart" {{PrefabPage}}><template>
		<ThreadView {{ThreadRef($entity:written)}}/>
	</template></Route>
	<Thread bx:ref="running" {{MountThreadStore{{path:"members"}}}}/>
	<Route path="running" {{PrefabPage}}><template>
		<ThreadView {{ThreadRef($entity:running)}}/>
	</template></Route>
</Router>"#
		);
		let mut world = (
			AsyncPlugin,
			RouterPlugin,
			ThreadPlugin::default(),
			ThreadUiPlugin,
		)
			.into_world();
		let router = test_package::load_own_files(&mut world, &[
			("main.bsx", &main),
			("Document.bsx", &document),
			("Island.bsx", &island),
		])
		.await;
		let owner = world.with_state::<LinkedPackageQuery, _>(|linked| {
			linked.get(router).unwrap().loader().pds().did().clone()
		});
		let mut site = Self {
			world,
			router,
			owner: Caller::Account(owner),
			_files: files,
		};
		let member = PackageMember::key_of(member().did().unwrap()).unwrap();
		let change = RecordChange::new(vec![RecordOp::Create {
			value: value!({ "name": "bea.example" }),
		}]);
		let request = Request::post(format!(
			"{}/{}",
			RecordsClient::PATH,
			RecordsClient::CHANGE_RECORD
		))
		.with_param("collection", PackageMember::COLLECTION.as_str())
		.with_param("rkey", member.as_str())
		.with_body(MediaType::Json.serialize(&change).unwrap())
		.with_content_type(MediaType::Json);
		site.ask(Reader::Admin, request)
			.await
			.status()
			.xpect_eq(StatusCode::OK);
		AsyncRunner::settle_async_tasks(&mut site.world).await;
		site
	}

	/// Store the thread of every folder.
	async fn store_threads(&mut self) {
		for (folder, _) in FOLDERS {
			let router = self.router;
			let documents = self
				.world
				.with_state::<DocStoreQuery, _>(|documents| {
					documents.get(router)
				})
				.unwrap();
			let store =
				ThreadStore::new(&documents, FwdPath::new(folder).unwrap())
					.unwrap();
			let thread = Thread::new("Marigold");
			let author = ThreadActor::new("Foxglove", ActorRole::User).unwrap();
			let post = AgentPost::new_text(
				author.id().clone(),
				thread.id(),
				"Periwinkle",
				PostStatus::Completed,
			);
			store
				.store_thread(&thread, vec![author], vec![post])
				.await
				.unwrap();
		}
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

	/// What `beet check` says of the pages, never an error.
	async fn advice(&mut self) -> Vec<String> {
		let router = self.router;
		self.world
			.run_async_local_then(async move |world| {
				CheckReport::check_routes(&world, router).await
			})
			.await
			.unwrap()
			.diagnostics
			.into_iter()
			.filter(|found| found.kind == DiagnosticKind::PageCheck)
			.inspect(|found| {
				found.severity.xpect_eq(DiagnosticSeverity::Warn);
			})
			.map(|found| found.to_string())
			.collect()
	}

	/// The whole answer to `path`, its headers and then its body.
	async fn answer(
		&mut self,
		reader: Reader,
		path: &str,
		accept: MediaType,
	) -> String {
		let response = self
			.ask(reader, Request::get(path).with_accept(accept))
			.await;
		response.status().xpect_eq(StatusCode::OK);
		let headers = format!("{:?}", response.headers);
		let body = response.bytes().await.unwrap();
		format!("{headers}\n{}", String::from_utf8_lossy(&body))
	}
}

fn member() -> Caller {
	Caller::Account(Did::parse("did:web:bea.example").unwrap())
}

fn stranger() -> Caller {
	Caller::Account(Did::parse("did:web:cal.example").unwrap())
}

/// How a page is asked for: as html, as prose and as data.
fn formats() -> [MediaType; 4] {
	[
		MediaType::Html,
		MediaType::Markdown,
		MediaType::Text,
		MediaType::Json,
	]
}

/// Whether anything of a thread is in `answer`.
fn holds_any(answer: &str) -> bool {
	WORDS.iter().any(|word| answer.contains(word))
}

/// Each way a page is answered shows its thread to whom its folder says reads
/// it, and tells anybody else the same whether or not there is one.
#[beet_core::test]
async fn a_page_shows_its_thread_to_whom_its_folder_says() {
	let mut site = Site::new().await;
	let asked = FOLDERS
		.iter()
		.enumerate()
		.flat_map(|(index, (folder, _))| {
			PAGES
				.into_iter()
				.map(move |page| (index, format!("{folder}/{page}")))
		})
		.flat_map(|(index, path)| {
			let island = format!("_server-islands/{path}/live");
			match path.ends_with("island") {
				true => vec![(index, path), (index, island)],
				false => vec![(index, path)],
			}
		})
		.collect::<Vec<_>>();
	// once each folder has opened
	for (_, path) in &asked {
		site.answer(Reader::Operator, path, MediaType::Html).await;
	}
	let mut closed = Vec::new();
	for (index, path) in &asked {
		for reader in Reader::ALL {
			for accept in formats() {
				if *index >= reader.reads() {
					closed.push((
						path,
						reader,
						accept.clone(),
						site.answer(reader, path, accept).await,
					));
				}
			}
		}
	}
	site.store_threads().await;
	for (path, reader, accept, before) in closed {
		let after = site.answer(reader, path, accept.clone()).await;
		(path, reader, &accept, holds_any(&after))
			.xpect_eq((path, reader, &accept, false));
		(path, reader, &accept, after)
			.xpect_eq((path, reader, &accept, before));
	}
	for (index, path) in &asked {
		for reader in Reader::ALL {
			for accept in [MediaType::Html, MediaType::Markdown] {
				let answer = site.answer(reader, path, accept.clone()).await;
				// a page as html leaves its island to be asked for
				let is_apart = accept == MediaType::Html
					&& path.ends_with("island")
					&& !path.starts_with("_server-islands");
				let reads = *index < reader.reads();
				(path, reader, &accept, answer.contains("Periwinkle"))
					.xpect_eq((path, reader, &accept, reads && !is_apart));
				(
					path,
					reader,
					&accept,
					answer.contains(ThreadReaders::CLOSED),
				)
					.xpect_eq((path, reader, &accept, !reads && !is_apart));
			}
		}
	}
}

/// A thread written in a page is whoever runs the process's alone, as is one
/// whose folder names nobody.
#[beet_core::test]
async fn a_thread_no_folder_keeps_is_the_packages_own() {
	let mut site = Site::new().await;
	site.answer(Reader::Operator, "written", MediaType::Html)
		.await
		.xpect_contains("Periwinkle");
	for reader in [Reader::Nobody, Reader::Member, Reader::Admin] {
		for accept in formats() {
			let answer = site.answer(reader, "written", accept.clone()).await;
			(reader, &accept, holds_any(&answer))
				.xpect_eq((reader, &accept, false));
		}
	}
}

/// A page each reader has their own of is the operator's still, whoever else
/// asked for theirs.
#[beet_core::test]
async fn a_page_apart_is_the_operators_still() {
	let mut site = Site::new().await;
	for (reader, shown) in [
		(Reader::Operator, "Periwinkle"),
		(Reader::Nobody, ThreadReaders::CLOSED),
		(Reader::Operator, "Periwinkle"),
		(Reader::Admin, ThreadReaders::CLOSED),
		(Reader::Operator, "Periwinkle"),
	] {
		let answer =
			site.answer(reader, "written-apart", MediaType::Html).await;
		(reader, answer.contains(shown)).xpect_eq((reader, true));
		(reader, holds_any(&answer))
			.xpect_eq((reader, reader == Reader::Operator));
	}
}

/// A page showing a thread the runtime holds itself says whether its reader
/// may read it the first time they ask, and an answer from long ago says
/// nothing of them now.
#[beet_core::test]
async fn a_running_thread_is_judged_as_its_page_is_built() {
	let mut site = Site::new().await;
	site.store_threads().await;
	let running = site
		.world
		.query_filtered::<(Entity, &MountThreadStore), With<Thread>>()
		.iter(&site.world)
		.find(|(_, mount)| mount.path.as_str() == "members")
		.map(|(entity, _)| entity)
		.unwrap();
	site.world
		.run_async_local_then(async move |world| {
			let entry =
				ThreadEntry::parse(Request::get("running").parts().clone())?;
			Thread::enter(world, running, entry).await
		})
		.await
		.unwrap();
	for reader in [
		Reader::Nobody,
		Reader::Stranger,
		Reader::Member,
		Reader::Admin,
		Reader::Operator,
	] {
		let reads = reader.reads() > 2;
		for accept in formats() {
			let answer = site.answer(reader, "running", accept.clone()).await;
			(reader, &accept, holds_any(&answer))
				.xpect_eq((reader, &accept, reads));
			(reader, &accept, answer.contains(ThreadReaders::CLOSED))
				.xpect_eq((reader, &accept, !reads));
		}
	}

	// taken out of the group, and back once the last answer lapsed
	let member = PackageMember::key_of(member().did().unwrap()).unwrap();
	let change = RecordChange::new(vec![RecordOp::Delete]);
	let request = Request::post(format!(
		"{}/{}",
		RecordsClient::PATH,
		RecordsClient::CHANGE_RECORD
	))
	.with_param("collection", PackageMember::COLLECTION.as_str())
	.with_param("rkey", member.as_str())
	.with_body(MediaType::Json.serialize(&change).unwrap())
	.with_content_type(MediaType::Json);
	site.ask(Reader::Admin, request)
		.await
		.status()
		.xpect_eq(StatusCode::OK);
	site.world
		.get_mut::<JudgedReaders>(running)
		.unwrap()
		.lapse();
	let answer = site
		.answer(Reader::Member, "running", MediaType::Html)
		.await;
	holds_any(&answer).xpect_false();
	answer.as_str().xpect_contains(ThreadReaders::CLOSED);
}

/// A search index holds no thread, whoever asks for it.
#[beet_core::test]
async fn an_index_holds_no_thread() {
	let mut site = Site::new().await;
	site.store_threads().await;
	for reader in Reader::ALL {
		let answer = site
			.answer(reader, "search-index.json", MediaType::Json)
			.await;
		(reader, holds_any(&answer)).xpect_eq((reader, false));
	}
}

/// `beet check` says where to keep a thread written in a page others are
/// served, and nothing of one whose folder says who reads it or of an entry
/// serving this machine's terminal alone.
#[beet_core::test]
async fn a_check_says_where_to_keep_a_written_thread() {
	let mut site = Site::new().await;
	site.advice().await.xpect_empty();
	let router = site.router;
	site.world.spawn((ChildOf(router), HttpServer::default()));
	let advice = site.advice().await;
	// each page showing it, one everybody shares told to be each reader's own
	advice.len().xpect_eq(2);
	for page in &advice {
		page.as_str()
			.xpect_contains("written")
			.xpect_contains("read=\"members\"");
		page.contains("PrefabPage")
			.xpect_eq(!page.contains("written-apart"));
	}
}
