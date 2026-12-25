//! [`ServePds`] and [`PdsVerbs`] beneath a router and over a real server, as
//! a document declares them.
use crate::prelude::*;
use alloc::sync::Arc;
use beet_core::prelude::*;
use beet_net::prelude::*;
use beet_net::sockets::Message;
use beet_net::sockets::Socket;
use beet_scene::prelude::*;
use bevy::tasks::futures_lite::StreamExt;
use std::sync::Mutex;

/// A PDS served as an entry serves one: SQLite tables, a folder of files, and
/// its operator's verbs, mounted for the test to call.
pub(super) struct Served {
	pub url: String,
	/// The world serving it.
	pub world: AsyncWorld,
	plc: TestPlc,
	_dir: TempDir,
}

impl Served {
	pub async fn new(
		change: impl 'static + Send + FnOnce(&mut PdsService),
	) -> Self {
		let dir = TempDir::new_ws().unwrap();
		let plc = TestPlc::spawn().await;
		let mut service = PdsService {
			handle_domains: vec!["pds.example".into()],
			plc_directory: Url::parse(&plc.url).unwrap().xsome(),
			..default()
		};
		let path = dir.path().clone();
		let (send, recv) = std::sync::mpsc::channel();
		let url = HttpServer::spawn_test_world(move |app, server| {
			app.add_plugins((
				WakeRunnerPlugin::minimal(),
				ServerPlugin,
				RouterPlugin,
			));
			let world = app.world_mut();
			service.url = Url::parse(&server.0.local_url()).unwrap().xsome();
			send.send(world.resource::<AsyncWorld>().clone()).unwrap();
			service.tables = world
				.spawn(SqliteStore::new(path.join("accounts.db")))
				.id()
				.xsome();
			service.files =
				world.spawn(FsStore::new(path.join("files"))).id().xsome();
			change(&mut service);
			world.spawn((
				SecretStore::new(MemorySecretStore::default()),
				service,
				GroupHost::default(),
				children![(server, children![(Router, children![
					ServePds.into_snippet_bundle(),
					(route::new("pds", ()), children![
						PdsVerbs.into_snippet_bundle()
					]),
				])])],
			));
		})
		.await;
		Self {
			url,
			world: recv.recv().unwrap(),
			plc,
			_dir: dir,
		}
	}

	/// The answer of one of the operator's verbs.
	pub async fn verb(&self, verb: &str) -> String {
		Request::post(format!("{}/pds/{verb}", self.url))
			.send()
			.await
			.unwrap()
			.into_result()
			.await
			.unwrap()
			.text()
			.await
			.unwrap()
	}

	/// The account `did` signed in to by an app its operator lets in.
	async fn sign_in(&self, did: &Did) -> Pds {
		self.sign_in_by(did, None).await.unwrap()
	}

	/// [`sign_in`](Self::sign_in), `member` the one acting where `did` is a
	/// group.
	async fn sign_in_by(&self, did: &Did, member: Option<&Did>) -> Result<Pds> {
		let (send, recv) = std::sync::mpsc::channel();
		std::thread::spawn(move || {
			let mut app = App::new();
			app.add_plugins((WakeRunnerPlugin::minimal(), ServerPlugin));
			send.send(app.world().resource::<AsyncWorld>().clone()).ok();
			app.run();
		});
		let mut approve =
			Request::post(format!("{}/pds/app/approve", self.url))
				.with_param("account", did.as_str());
		if let Some(member) = member {
			approve = approve.with_param("member", member.as_str());
		}
		let approve = Arc::new(Mutex::new(Some(approve)));
		let session = AtprotoSignIn::public(did.as_str())
			.with_pds(self.url.as_str())
			.with_presenter(move |page| {
				let approve = approve.clone();
				Box::pin(async move {
					// the page says how an operator lets the app in
					let notice = Request::get(page)
						.send()
						.await?
						.into_result()
						.await?
						.text()
						.await?;
					let request = notice
						.split("&request=")
						.nth(1)
						.and_then(|said| said.split_whitespace().next())
						.unwrap();
					let approve = approve.lock().unwrap().take().unwrap();
					let landing = approve
						.with_param("request", request)
						.send()
						.await?
						.into_result()
						.await?
						.text()
						.await?;
					Request::get(landing).send().await?.into_result().await?;
					Ok(None)
				})
			})
			.login(&recv.recv().unwrap())
			.await?;
		let store = SecretStore::new(MemorySecretStore::default());
		let secret = SecretRef::new_static("ATPROTO");
		store
			.overwrite(&secret, &session.to_secret().unwrap(), None, None)
			.await
			.unwrap();
		Pds::new(
			XrpcPds::new(did.clone())
				.with_endpoint(&self.url)
				.with_resolver(self.plc.resolver())
				.with_auth(Some(AtprotoOAuth::new(
					did.clone(),
					StoredSecret::new(store, secret),
				))),
		)
		.xok()
	}
}

/// A group its operator founds is signed in to as one of its members, whose
/// roles hold what is done as it.
#[beet_core::test(timeout_ms = 60_000)]
async fn hosts_a_group() {
	let served = Served::new(|_| {}).await;
	let ada = Did::parse(&served.verb("account/create/ada.pds.example").await)
		.unwrap();
	let group = Did::parse(
		&served
			.verb("group/create/garden.pds.example?founder=ada.pds.example&name=Garden%20club")
			.await,
	)
	.unwrap();
	let garden = served.sign_in_by(&group, Some(&ada)).await.unwrap();
	GroupRoster::new(garden.clone())
		.list()
		.await
		.unwrap()
		.into_iter()
		.map(|member| member.did)
		.collect::<Vec<_>>()
		.xpect_eq(vec![ada.clone()]);
	garden
		.package_space("todos")
		.unwrap()
		.create_package_space()
		.await
		.unwrap()
		.xpect_true();
	PersonGroups::new(served.sign_in(&ada).await)
		.with_resolver(served.plc.resolver())
		.read(&group)
		.await
		.unwrap()
		.name
		.as_str()
		.xpect_eq("Garden club");
	// nobody acts as a group but one of its members, named
	served
		.sign_in_by(&group, None)
		.await
		.unwrap_err()
		.to_string()
		.xpect_contains("--member");
	served
		.sign_in_by(&ada, Some(&ada))
		.await
		.unwrap_err()
		.to_string()
		.xpect_contains("has no member");
}

/// An account begun by its operator is one any client of the protocol uses:
/// its did resolves to this server, an app signs in to it, and the suite
/// every PDS passes passes over the wire.
#[beet_core::test(timeout_ms = 60_000)]
async fn conforms() {
	let served = Served::new(|_| {}).await;
	let did = Did::parse(&served.verb("account/create/ada.pds.example").await)
		.unwrap();
	served
		.plc
		.resolver()
		.resolve(&did)
		.await
		.unwrap()
		.pds_endpoint()
		.unwrap()
		.to_string()
		.trim_end_matches('/')
		.xpect_eq(served.url.as_str());
	let pds = served.sign_in(&did).await;
	pds_test::run(&pds).await;
	pds_test::run_groups(&pds).await;
}

/// A relay hears an account begin and then each write, one that was away
/// carrying on from the last number it saw.
#[beet_core::test(timeout_ms = 60_000)]
async fn tells_a_relay() {
	let served = Served::new(|_| {}).await;
	let did = Did::parse(&served.verb("account/create/ada.pds.example").await)
		.unwrap();
	let listen = async |cursor: u64| {
		Socket::connect(format!(
			"{}/xrpc/com.atproto.sync.subscribeRepos?cursor={cursor}",
			served.url.replace("http://", "ws://")
		))
		.await
		.unwrap()
	};
	/// The kind of the next event `relay` hears.
	async fn hear(relay: &mut Socket) -> String {
		loop {
			if let Message::Binary(bytes) = relay.next().await.unwrap().unwrap()
			{
				let text = String::from_utf8_lossy(&bytes);
				return ["#identity", "#account", "#commit", "#sync", "#info"]
					.into_iter()
					.find(|kind| text.contains(kind))
					.unwrap_or("?")
					.to_string();
			}
		}
	}
	let mut relay = listen(0).await;
	hear(&mut relay).await.xpect_eq("#identity");
	hear(&mut relay).await.xpect_eq("#account");
	hear(&mut relay).await.xpect_eq("#sync");
	let pds = served.sign_in(&did).await;
	let write = async |key: &str| {
		pds.put_record(
			&nsid!("com.example.note"),
			Rkeyed::new(
				Rkey::parse(key).unwrap(),
				value!({ "text": key }).try_into().unwrap(),
			),
		)
		.await
		.unwrap()
	};
	write("one").await;
	hear(&mut relay).await.xpect_eq("#commit");
	drop(relay);
	write("two").await;
	let mut relay = listen(4).await;
	hear(&mut relay).await.xpect_eq("#commit");
}

/// What a PDS says of itself, at the addresses the network asks.
#[beet_core::test(timeout_ms = 60_000)]
async fn says_who_it_is() {
	let served = Served::new(|service| service.invite_only = true).await;
	let did = served.verb("account/create/ada.pds.example").await;
	let get = async |path: &str, host: Option<&str>| {
		let mut request = Request::get(format!("{}/{path}", served.url));
		if let Some(host) = host {
			let headers = request.request_parts_mut().headers_mut();
			headers.remove_raw("host");
			headers.set_raw("host", host);
		}
		request.send().await.unwrap()
	};
	get(".well-known/did.json", None)
		.await
		.json::<Value>()
		.await
		.unwrap()["service"][0]["serviceEndpoint"]
		.as_str()
		.unwrap()
		.xpect_eq(served.url.as_str());
	get(".well-known/atproto-did", Some("ada.pds.example"))
		.await
		.text()
		.await
		.unwrap()
		.xpect_eq(did);
	get("xrpc/com.atproto.server.describeServer", None)
		.await
		.json::<Value>()
		.await
		.unwrap()["inviteCodeRequired"]
		.as_bool()
		.unwrap()
		.xpect_true();
	// a method no PDS has is refused as the protocol refuses one
	let missing = get("xrpc/com.atproto.server.getNothing", None).await;
	missing.status().xpect_eq(StatusCode::NOT_IMPLEMENTED);
}

/// Each verb of the operator does what it says, and what was done to an
/// account is kept beside why.
#[beet_core::test(timeout_ms = 60_000)]
async fn answers_its_operator() {
	let served = Served::new(|_| {}).await;
	let did = served.verb("account/create/ada.pds.example").await;
	served
		.verb("account/standing/ada.pds.example?to=takendown&reason=spam")
		.await
		.xpect_eq(format!("{did} is takendown"));
	served
		.verb("account/list")
		.await
		.xpect_contains("ada.pds.example  takendown");
	served
		.verb(&format!("account/standing/{did}?to=active"))
		.await
		.xpect_eq(format!("{did} is active"));
	served
		.verb("acts")
		.await
		.xpect_contains("takedown  spam")
		.xpect_contains("restore  -");
	let password = served
		.verb("account/app-password/ada.pds.example?name=laptop")
		.await;
	let sign_in = async |password: &str| {
		Request::post(format!(
			"{}/xrpc/com.atproto.server.createSession",
			served.url
		))
		.with_json_body(&value!({
			"identifier": "ada.pds.example",
			"password": password,
		}))
		.unwrap()
		.send()
		.await
		.unwrap()
		.status()
	};
	sign_in(&password).await.xpect_eq(StatusCode::OK);
	served
		.verb("account/remove-app-password/ada.pds.example?name=laptop")
		.await;
	sign_in(&password).await.xpect_eq(StatusCode::UNAUTHORIZED);
	served
		.verb("account/code/ada.pds.example?for=identity")
		.await
		.is_empty()
		.xpect_false();
	served
		.verb("account/limits/ada.pds.example?file-bytes=10")
		.await;
	served.verb("invite?uses=2").await.is_empty().xpect_false();
	served.verb("tend").await.xpect_eq("tended");
}

/// The groups a server hosts, and of whom, are declared beside it.
#[beet_core::test]
fn declares_a_group_host() {
	let mut world = (ScenePlugin, RouterPlugin).into_world();
	let declared = |world: &mut World, spread: &str| {
		let markup =
			format!(r#"<PdsService url="https://pds.example" {spread}/>"#);
		let body = BsxParser::body(world, &markup).unwrap();
		world
			.spawn_template(body)
			.unwrap()
			.get::<GroupHost>()
			.cloned()
	};
	let ada = Did::parse("did:plc:bbbbbbbbbbbbbbbbbbbbbbbb").unwrap();
	declared(&mut world, "").xpect_none();
	declared(&mut world, "{GroupHost}")
		.unwrap()
		.is_founder(&ada)
		.xpect_false();
	declared(&mut world, "{GroupHost{open:true}}")
		.unwrap()
		.is_founder(&ada)
		.xpect_true();
	declared(
		&mut world,
		r#"{GroupHost{founders:["did:plc:bbbbbbbbbbbbbbbbbbbbbbbb"]}}"#,
	)
	.unwrap()
	.is_founder(&ada)
	.xpect_true();
}
