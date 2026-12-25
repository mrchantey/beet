//! [`ServedPds`]: a whole PDS over a real server.
use crate::prelude::*;
use alloc::sync::Arc;
use beet_core::prelude::*;
use beet_net::prelude::*;

/// A PDS served as an entry serves one: SQLite tables, a folder of files, and
/// its operator's verbs, mounted for the test to call.
pub struct ServedPds {
	/// Where it is served.
	pub url: String,
	/// The world serving it.
	pub world: AsyncWorld,
	/// What it sent.
	pub mail: MemoryMail,
	/// The directory of its accounts.
	pub plc: TestPlc,
	_dir: TempDir,
}

impl ServedPds {
	/// The domain its accounts' names are beneath.
	pub const DOMAIN: &str = "pds.example";

	/// One with a directory of its own.
	pub async fn spawn() -> Self {
		Self::spawn_with(TestPlc::spawn().await, |_| {}).await
	}

	/// One whose accounts `plc` lists, its service changed by `change`.
	pub async fn spawn_with(
		plc: TestPlc,
		change: impl 'static + Send + FnOnce(&mut PdsService),
	) -> Self {
		let dir = TempDir::new_ws().unwrap();
		let mut service = PdsService {
			handle_domains: vec![Self::DOMAIN.into()],
			plc_directory: Url::parse(&plc.url).unwrap().xsome(),
			..default()
		};
		let path = dir.path().clone();
		let (send, recv) = std::sync::mpsc::channel();
		let mail = MemoryMail::default();
		let sender = mail.clone();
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
			service.mail = world.spawn(sender).id().xsome();
			change(&mut service);
			world.spawn((
				SecretStore::new(MemorySecretStore::default()),
				service,
				children![(server, children![(
					Router,
					Layout::of::<PageShell>(),
					children![
						ServePds.into_snippet_bundle(),
						PdsPages.into_snippet_bundle(),
						(route::new("pds", ()), children![
							PdsVerbs.into_snippet_bundle()
						]),
					]
				)])],
			));
		})
		.await;
		Self {
			url,
			world: recv.recv().unwrap(),
			mail,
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
	pub async fn sign_in(&self, did: &Did) -> Pds {
		let (url, account) = (self.url.clone(), did.clone());
		self.sign_in_by(did, move |page| {
			let (url, account) = (url.clone(), account.clone());
			Box::pin(async move {
				// the page of a host with none says how an operator lets the
				// app in, by the request it holds
				let request = Url::parse(&page)?
					.get_param("request_uri")
					.unwrap()
					.to_string();
				Request::post(format!("{url}/pds/app/approve"))
					.with_param("account", account.as_str())
					.with_param("request", &request)
					.send()
					.await?
					.into_result()
					.await?
					.text()
					.await
			})
		})
		.await
	}

	/// The code last sent to `address`.
	///
	/// ## Panics
	/// Panics where none is within a few seconds.
	pub async fn code_for(&self, address: &str) -> String {
		// sent once the answer is on its way
		for _ in 0..500 {
			let last = self
				.mail
				.sent()
				.into_iter()
				.rev()
				.find(|mail| mail.to.as_str() == address);
			let code = last.and_then(|mail| {
				mail.text
					.lines()
					.find_map(|line| line.strip_prefix("    "))
					.map(str::to_string)
			});
			if let Some(code) = code {
				return code;
			}
			time_ext::sleep_millis(20).await;
		}
		panic!("nothing was sent to {address}");
	}

	/// The account `did` signed in to by an app, `visit` answering where the
	/// page it opens sends the browser.
	pub async fn sign_in_by(
		&self,
		did: &Did,
		visit: impl 'static
		+ Send
		+ Sync
		+ Fn(String) -> BoxedFuture<'static, Result<String>>,
	) -> Pds {
		let (send, recv) = std::sync::mpsc::channel();
		std::thread::spawn(move || {
			let mut app = App::new();
			app.add_plugins((WakeRunnerPlugin::minimal(), ServerPlugin));
			send.send(app.world().resource::<AsyncWorld>().clone()).ok();
			app.run();
		});
		let visit = Arc::new(visit);
		let session = AtprotoSignIn::public(did.as_str())
			.with_pds(self.url.as_str())
			.with_presenter(move |page| {
				let visit = visit.clone();
				Box::pin(async move {
					let landing = visit(page).await?;
					Request::get(landing).send().await?.into_result().await?;
					Ok(None)
				})
			})
			.login(&recv.recv().unwrap())
			.await
			.unwrap();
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
	}
}
