//! [`TestPds`]: a [`PdsHost`] on a local port and what a test does to it.
use super::pds_host::*;
use crate::prelude::*;
use alloc::sync::Arc;
use beet_core::prelude::*;
use core::sync::atomic::Ordering;
use std::sync::Mutex;
use std::sync::OnceLock;

/// A did directory on a local port, over memory, checking what it is sent as
/// <https://plc.directory> does.
#[derive(Clone)]
pub(crate) struct TestPlc {
	pub url: String,
	operations: Arc<Mutex<HashMap<Did, Vec<PlcOperation>>>>,
}

impl TestPlc {
	pub async fn spawn() -> Self {
		let operations =
			Arc::new(Mutex::new(HashMap::<Did, Vec<PlcOperation>>::default()));
		let held = operations.clone();
		let url = HttpServer::spawn_test(exchange_ext::handler_async(
			move |request: Request| {
				let held = held.clone();
				async move {
					Self::answer(&held, request).await.unwrap_or_else(|err| {
						Response::from_status(StatusCode::BAD_REQUEST)
							.with_body(err.to_string())
					})
				}
			},
		))
		.await;
		Self { url, operations }
	}

	/// Take `operation` as `did`'s latest, whether or not it follows.
	pub fn seed(&self, did: &Did, operation: PlcOperation) {
		self.operations
			.lock()
			.unwrap()
			.entry(did.clone())
			.or_default()
			.push(operation);
	}

	/// The latest operation of `did`.
	pub fn latest(&self, did: &Did) -> PlcOperation {
		self.operations.lock().unwrap()[did].last().unwrap().clone()
	}

	pub fn resolver(&self) -> DidResolver {
		DidResolver {
			plc_directory: self.url.as_str().into(),
		}
	}

	async fn answer(
		held: &Mutex<HashMap<Did, Vec<PlcOperation>>>,
		request: Request,
	) -> Result<Response> {
		let path = request.url().path().clone();
		let did = Did::parse(path.first().map_or("", |did| did.as_str()))?;
		if request.method() == &HttpMethod::Post {
			let next = request.deserialize::<PlcOperation>().await?;
			let mut held = held.lock().unwrap();
			match held.get(&did).and_then(|log| log.last()) {
				Some(last) => {
					next.verify(&last.rotation_keys)?;
					if next.prev.as_ref() != Some(&last.cid()?) {
						bevybail!("the operation does not follow the last");
					}
				}
				None => {
					next.verify(&next.rotation_keys)?;
					if next.genesis_did()? != did {
						bevybail!("the operation begins another did");
					}
				}
			}
			held.entry(did).or_default().push(next);
			return Response::ok().xok();
		}
		let held = held.lock().unwrap();
		let Some(last) = held.get(&did).and_then(|log| log.last()) else {
			return Response::from_status(StatusCode::NOT_FOUND).xok();
		};
		match path.len() {
			1 => Response::with_json(&last.document(&did)?),
			_ => Response::with_json(last),
		}
	}
}

/// A [`PdsHost`] over memory, listening, its accounts in a [`TestPlc`] and
/// each saying yes to whatever app asks to sign in as it. What it owes
/// others waits for [`deliver`](Self::deliver).
#[derive(Clone)]
pub(crate) struct TestPds {
	pub url: String,
	/// Its first account.
	pub did: Did,
	pub host: PdsHost,
	pub plc: TestPlc,
	watched: Arc<Watched>,
}

/// What a [`TestPds`] saw, and the access tokens it is to call lapsed.
#[derive(Default)]
struct Watched {
	seen: Mutex<Seen>,
	issued: Mutex<HashSet<String>>,
	lapsed: Mutex<HashSet<String>>,
}

/// What a test reads back.
#[derive(Debug, Default, Clone)]
pub(crate) struct Seen {
	/// Calls refused for want of the current nonce.
	pub nonce_refusals: u32,
	/// Of those, the ones that had sent a body.
	pub refused_bodies: u32,
	/// Refresh tokens redeemed.
	pub refreshes: u32,
	/// Calls an app proved itself in.
	pub assertions: u32,
	/// Space credentials issued.
	pub credentials: u32,
}

impl TestPds {
	/// The secret a test's session is kept in.
	pub const SESSION: SecretRef = SecretRef::new_static("ATPROTO");
	/// The domain its accounts' handles are beneath.
	pub const DOMAIN: &'static str = "pds.example";

	/// A host of `did`.
	pub async fn spawn(did: Did) -> Self {
		Self::spawn_with(did, TestPlc::spawn().await, |_| {}).await
	}

	/// A host of `did`, a did of `plc`, its options as `change` leaves them.
	pub async fn spawn_with(
		did: Did,
		plc: TestPlc,
		change: impl FnOnce(&mut PdsHostOptions),
	) -> Self {
		let cell = Arc::new(OnceLock::<PdsHost>::new());
		let watched = Arc::new(Watched::default());
		let (served, watching) = (cell.clone(), watched.clone());
		let url = HttpServer::spawn_test(exchange_ext::handler_async(
			move |request: Request| {
				let (served, watching) = (served.clone(), watching.clone());
				async move {
					watching.answer(served.get().unwrap(), request).await
				}
			},
		))
		.await;
		let mut options = PdsHostOptions::new(
			&url,
			TableStore::new(InMemoryTableStore::new()),
			BlobStore::temp(),
			HostSecret::generate().unwrap(),
			PlcSigner::new(Es256Key::generate().unwrap()),
		);
		options.handle_domains = vec![Self::DOMAIN.into()];
		options.resolver = plc.resolver();
		change(&mut options);
		let host = PdsHost::new(options).unwrap();
		cell.set(host.clone()).unwrap();
		let this = Self {
			url,
			did: did.clone(),
			host,
			plc,
			watched,
		};
		this.add_account(&did).await;
		this
	}

	/// Host `did` too, whatever it is the hash of.
	pub async fn add_account(&self, did: &Did) {
		let label = Cid::raw(did.as_str().as_bytes()).to_string();
		let handle =
			format!("{}.{}", &label[label.len() - 12..], Self::DOMAIN);
		self.host.adopt_account(did, &handle).await.unwrap();
		self.name_here(did).await;
		self.host.activate(did).await.unwrap();
	}

	/// Have `did` name this host and the keys it holds, as its latest
	/// operation.
	pub async fn name_here(&self, did: &Did) {
		let options = self.host.options();
		self.plc.seed(did, PlcOperation {
			r#type: PlcOperation::TYPE.into(),
			rotation_keys: vec![options.signer.did_key()],
			verification_methods: self
				.host
				.keys(did)
				.await
				.unwrap()
				.verification_methods(),
			also_known_as: self
				.host
				.listing(did)
				.await
				.unwrap()
				.handle
				.map(|handle| format!("at://{handle}").into())
				.into_iter()
				.collect(),
			services: self.host.services(),
			prev: None,
			sig: None,
		});
		self.host.document(did, true).await.unwrap();
	}

	/// Know `service`, a did and `#fragment`, to answer at `endpoint`.
	pub fn add_service(&self, service: &str, endpoint: &str) {
		let (did, fragment) = service.split_once('#').unwrap();
		self.host.know(
			DidDocument {
				id: Did::parse(did).unwrap(),
				also_known_as: Vec::new(),
				verification_method: Vec::new(),
				service: vec![DidService {
					id: format!("#{fragment}").into(),
					r#type: "TestService".into(),
					service_endpoint: endpoint.into(),
				}],
			},
			Timestamp::now(),
		);
	}

	/// A token `did`'s key signs to call `lxm` at `aud`.
	pub async fn service_auth(
		&self,
		did: &Did,
		aud: &str,
		lxm: &Nsid,
	) -> String {
		ServiceAuth::new(did.clone(), aud, lxm.clone(), Timestamp::now())
			.sign(&self.host.keys(did).await.unwrap().signing)
			.unwrap()
	}

	/// The resolver of its accounts.
	pub fn resolver(&self) -> DidResolver { self.plc.resolver() }

	/// Move the DPoP nonce past what the last is still taken for.
	pub fn rotate_nonce(&self) {
		self.host.memory.nonce_shift.fetch_add(2, Ordering::Relaxed);
	}

	/// Lapse every access token issued so far.
	pub fn expire_tokens(&self) {
		let issued =
			core::mem::take(&mut *self.watched.issued.lock().unwrap());
		self.watched.lapsed.lock().unwrap().extend(issued);
	}

	/// Each account's rows.
	async fn partitions(&self) -> Vec<TableStore> {
		self.host
			.rows()
			.table::<HostedListing>()
			.get_all()
			.await
			.unwrap()
			.into_iter()
			.map(|listing| self.host.partition(&listing.did).unwrap())
			.collect()
	}

	/// Lapse every space credential issued, and with them every
	/// registration they kept.
	pub async fn expire_credentials(&self) {
		for rows in self.partitions().await {
			let credentials = rows.table::<HostedCredential>();
			for mut row in credentials.get_all().await.unwrap() {
				row.expiry = Timestamp::from_secs(0);
				credentials.put(row).await.unwrap();
			}
			let registrations = rows.table::<HostedRegistration>();
			for mut row in registrations.get_all().await.unwrap() {
				row.expiry = Timestamp::from_secs(0);
				registrations.put(row).await.unwrap();
			}
		}
	}

	/// Replace `did`'s KEM key, as a change of its did does.
	pub async fn rotate_kem(&self, did: &Did) {
		let mut keys = AccountKeys::clone(&*self.host.keys(did).await.unwrap());
		keys.kem = SpaceKem::generate().unwrap();
		self.host
			.partition(did)
			.unwrap()
			.table()
			.put(
				HostedKeys::seal(&self.host.options().secret, did, &keys)
					.unwrap(),
			)
			.await
			.unwrap();
		lock(&self.host.memory.keys).clear();
		self.name_here(did).await;
	}

	/// List `member` in the memberspace `space`.
	pub async fn add_member(
		&self,
		space: &SpaceRef,
		member: &Did,
		read: bool,
		write: bool,
	) {
		let account = self
			.host
			.account(&space.authority)
			.await
			.unwrap()
			.with_scope(RepoScope::space(
				space.clone(),
				space.authority.clone(),
			));
		PdsProvider::put_members(&account, vec![SpaceMember {
			did: member.clone(),
			read,
			write,
		}])
		.await
		.unwrap();
	}

	/// What it saw.
	pub fn seen(&self) -> Seen { self.watched.seen.lock().unwrap().clone() }

	/// Whether `token` is a refresh token still to be used.
	pub async fn refresh_is_live(&self, token: &str) -> bool {
		let token =
			SessionToken::read(token, &self.host.options().secret).unwrap();
		self.host
			.partition(&token.did)
			.unwrap()
			.table::<HostedSignIn>()
			.get(token.sign_in.as_str())
			.await
			.unwrap()
			.is_some_and(|row| token.refresh.as_ref() == Some(&row.refresh))
	}

	/// Hand on everything its accounts owe, answering how many notices of a
	/// space went.
	pub async fn deliver(&self) -> Result<usize> {
		let notices = self.notices().await.len();
		for listing in
			self.host.rows().table::<HostedListing>().get_all().await?
		{
			self.host.settle(&listing.did).await?;
		}
		self.notices().await.xpect_empty();
		notices.xok()
	}

	/// Lose every notice owed, as a request may be lost, answering how many.
	pub async fn drop_notices(&self) -> usize {
		let notices = self.notices().await;
		for (rows, notice) in &notices {
			rows.table::<OwedNotice>()
				.remove(notice.key())
				.await
				.unwrap();
		}
		notices.len()
	}

	async fn notices(&self) -> Vec<(TableStore, OwedNotice)> {
		let mut notices = Vec::new();
		for rows in self.partitions().await {
			for notice in rows.table::<OwedNotice>().get_all().await.unwrap() {
				notices.push((rows.clone(), notice));
			}
		}
		notices
	}

	/// A test's browser: open the address an app signs in with, where the
	/// host says yes at once, and follow where it sends them.
	pub async fn approve(url: String) -> Result<Option<String>> {
		let landed = Request::get(url)
			.send()
			.await?
			.into_result()
			.await?
			.text()
			.await?;
		if landed.starts_with("http://127.0.0.1") {
			Request::get(&landed).send().await?.into_result().await?;
			return Ok(None);
		}
		Ok(Some(landed))
	}

	/// The session a public app signs in for the first account.
	pub async fn login(&self) -> AtprotoSession {
		self.login_as(&self.did).await
	}

	/// The session a public app signs in for `did`, its loopback receiver in
	/// a world of its own.
	pub async fn login_as(&self, did: &Did) -> AtprotoSession {
		AtprotoSignIn::public(did.as_str())
			.with_pds(self.url.as_str())
			.with_presenter(|url| Box::pin(Self::approve(url)))
			.login(&crate::oauth::threaded_world())
			.await
			.unwrap()
	}

	/// The account `session` signs in, over the wire.
	pub fn xrpc(&self, session: &AtprotoSession) -> XrpcPds {
		self.xrpc_in(session, SecretStore::new(MemorySecretStore::default()))
	}

	/// [`xrpc`](Self::xrpc) as a [`Pds`], and the store its session is in.
	pub fn pds(&self, session: &AtprotoSession) -> (Pds, SecretStore) {
		let store = SecretStore::new(MemorySecretStore::default());
		(Pds::new(self.xrpc_in(session, store.clone())), store)
	}

	/// [`xrpc`](Self::xrpc), its session written to `store` as
	/// [`SESSION`](Self::SESSION) and read and rotated there.
	pub fn xrpc_in(
		&self,
		session: &AtprotoSession,
		store: SecretStore,
	) -> XrpcPds {
		async_ext::block_on(store.overwrite(
			&Self::SESSION,
			&session.to_secret().unwrap(),
			None,
			None,
		))
		.unwrap();
		XrpcPds::new(session.did.clone())
			.with_endpoint(&self.url)
			.with_resolver(self.resolver())
			.with_auth(Some(AtprotoOAuth::new(
				session.did.clone(),
				StoredSecret::new(store, Self::SESSION),
			)))
	}
}

impl Watched {
	/// The answer of `host` to `request`, watched.
	async fn answer(&self, host: &PdsHost, request: Request) -> Response {
		let (mut parts, body) = request.into_parts();
		let path = parts.path_string();
		if path == PdsHost::AUTHORIZE_PATH {
			return Self::approve(host, &parts).await.unwrap();
		}
		self.lapse(host, &mut parts);
		let body = body.into_bytes().await.unwrap();
		let form = serde_urlencoded::from_bytes::<Vec<(String, String)>>(&body)
			.unwrap_or_default();
		let sent = |name: &str, value: Option<&str>| {
			form.iter().any(|(key, held)| {
				key == name && value.is_none_or(|value| value == held)
			})
		};
		let response = host
			.answer(Request::from_parts(parts, body.clone().into()))
			.await;
		let (head, answer) = response.into_parts();
		let answer = answer.into_bytes().await.unwrap();
		let text = String::from_utf8_lossy(&answer);
		let done = head.status().is_ok();
		let mut seen = self.seen.lock().unwrap();
		if !done && text.contains(DpopNonce::USE_NONCE) {
			seen.nonce_refusals += 1;
			seen.refused_bodies += u32::from(!body.is_empty());
		}
		if done && sent("client_assertion", None) {
			seen.assertions += 1;
		}
		if done && path == "/oauth/token" {
			seen.refreshes +=
				u32::from(sent("grant_type", Some("refresh_token")));
			let access = Value::parse_json(&text).unwrap()["access_token"]
				.as_str()
				.unwrap()
				.to_string();
			self.issued.lock().unwrap().insert(access);
		}
		if done && path == "/xrpc/com.atproto.space.authorizeSpaceSync" {
			seen.credentials += 1;
		}
		drop(seen);
		Response::from_parts(head, answer)
	}

	/// Have a lapsed token read as the one it became.
	fn lapse(&self, host: &PdsHost, parts: &mut RequestParts) {
		let Some((scheme, token)) = parts
			.headers()
			.first_raw("authorization")
			.and_then(|header| header.split_once(' '))
			.map(|(scheme, token)| (scheme.to_string(), token.to_string()))
		else {
			return;
		};
		if self.lapsed.lock().unwrap().contains(&token) {
			let secret = &host.options().secret;
			let mut token = SessionToken::read(&token, secret).unwrap();
			token.exp = 1;
			let token = token.sign(secret, Timestamp::from_secs(0));
			parts.headers_mut().remove_raw("authorization");
			parts
				.headers_mut()
				.set_raw("authorization", format!("{scheme} {token}"));
		}
	}

	async fn approve(host: &PdsHost, parts: &RequestParts) -> Result<Response> {
		let uri = parts.get_param("request_uri").unwrap();
		let hint = host.app_request(uri).await?.hint.unwrap();
		let did = host.find(&hint).await?;
		let landed = host.approve_app(uri, &did, did.as_str()).await?;
		Response::ok_text(landed).xok()
	}
}

mod test {
	use super::*;

	fn did() -> Did { Did::parse("did:plc:mockmockmockmockmockmock").unwrap() }

	fn collection() -> Nsid { nsid!("com.example.note") }

	fn note(key: &str) -> Rkeyed<AtprotoValue> {
		Rkeyed::new(
			Rkey::parse(key).unwrap(),
			value!({ "k": key }).try_into().unwrap(),
		)
	}

	/// The same suite the emulator passes, over the wire.
	#[beet_core::test]
	async fn xrpc_conforms() {
		let host = TestPds::spawn(did()).await;
		let (pds, _) = host.pds(&host.login().await);
		crate::atproto::space::suite::run(&pds).await;
	}

	/// A lapsed access token is refreshed and the call retried, the rotated
	/// session written back and the spent refresh token dead.
	#[beet_core::test]
	async fn refreshes_an_expired_token() {
		let host = TestPds::spawn(did()).await;
		let session = host.login().await;
		let spent = session.tokens().refresh_token().unwrap().to_string();
		let (pds, store) = host.pds(&session);
		pds.put_record(&collection(), note("a")).await.unwrap();
		host.expire_tokens();
		pds.put_record(&collection(), note("b")).await.unwrap();
		host.seen().refreshes.xpect_eq(1);
		host.refresh_is_live(&spent).await.xpect_false();
		let kept = AtprotoSession::parse(
			"ATPROTO",
			&store
				.get(&TestPds::SESSION)
				.await
				.unwrap()
				.unwrap()
				.expose(),
		)
		.unwrap();
		(kept.tokens().refresh_token() != Some(spent.as_str())).xpect_true();
		host.refresh_is_live(kept.tokens().refresh_token().unwrap())
			.await
			.xpect_true();
	}

	/// A refresh rotates the session into this machine's per-user store,
	/// and the source directory beside it is left as it was.
	#[cfg(all(feature = "vault", feature = "fs", not(target_arch = "wasm32")))]
	#[beet_core::test]
	async fn persists_a_refresh_outside_the_source() {
		let source = TempDir::new().unwrap();
		fs_ext::write(source.join("secrets.toml"), "# no sessions").unwrap();
		let before = ReadDir::files(&*source).unwrap();
		let (user_dir, user) = UserSecretStore::temp();
		let store = SecretStore::new(user);
		let host = TestPds::spawn(did()).await;
		let session = host.login().await;
		let pds = Pds::new(host.xrpc_in(&session, store.clone()));
		host.expire_tokens();
		pds.put_record(&collection(), note("a")).await.unwrap();
		host.seen().refreshes.xpect_eq(1);
		let kept = store.get(&TestPds::SESSION).await.unwrap().unwrap();
		AtprotoSession::parse("ATPROTO", kept.expose())
			.unwrap()
			.xpect_not_eq(session);
		fs_ext::exists(user_dir.join("ATPROTO.age"))
			.unwrap()
			.xpect_true();
		ReadDir::files(&*source).unwrap().xpect_eq(before);
		fs_ext::read_to_string(source.join("secrets.toml"))
			.unwrap()
			.xpect_eq("# no sessions");
	}

	/// Two holders of one session in one per-user store, each holding a
	/// copy the PDS has expired: one redeems the refresh token under the
	/// store's lock, the other reads its rotation rather than redeeming the
	/// spent token, and both write.
	#[cfg(all(feature = "vault", feature = "fs", not(target_arch = "wasm32")))]
	#[beet_core::test]
	async fn two_holders_redeem_once() {
		let (_user_dir, user) = UserSecretStore::temp();
		let store = SecretStore::new(user);
		let host = TestPds::spawn(did()).await;
		let session = host.login().await;
		let first = Pds::new(host.xrpc_in(&session, store.clone()));
		let second = Pds::new(host.xrpc_in(&session, store.clone()));
		first.put_record(&collection(), note("a")).await.unwrap();
		second.put_record(&collection(), note("b")).await.unwrap();
		host.expire_tokens();
		let (one, two) = futures_lite::future::zip(
			first.put_record(&collection(), note("c")),
			second.put_record(&collection(), note("d")),
		)
		.await;
		one.unwrap();
		two.unwrap();
		host.seen().refreshes.xpect_eq(1);
	}

	/// A rotated nonce is answered with the new one, and the call retried.
	#[beet_core::test]
	async fn retries_on_a_fresh_nonce() {
		let host = TestPds::spawn(did()).await;
		let (pds, _) = host.pds(&host.login().await);
		pds.put_record(&collection(), note("a")).await.unwrap();
		let before = host.seen().nonce_refusals;
		host.rotate_nonce();
		pds.put_record(&collection(), note("b")).await.unwrap();
		host.seen().nonce_refusals.xpect_eq(before + 1);
	}

	/// A first call carrying a body is never the one refused for a nonce: a
	/// bodiless call learns it first.
	#[beet_core::test]
	async fn learns_the_nonce_before_a_body() {
		let host = TestPds::spawn(did()).await;
		let (pds, _) = host.pds(&host.login().await);
		// signing in learns it from the first call it makes, a form
		let before = host.seen().refused_bodies;
		pds.put_record(&collection(), note("a")).await.unwrap();
		host.seen().refused_bodies.xpect_eq(before);
		// a rotated nonce is still learned by the call that finds it stale
		host.rotate_nonce();
		pds.put_record(&collection(), note("b")).await.unwrap();
		host.seen().refused_bodies.xpect_eq(before + 1);
	}

	/// The bearer token of an older program's sign in.
	struct AppPasswordSession(String);

	impl RequestAuth for AppPasswordSession {
		fn authorize(
			&self,
			request: Request,
		) -> SendBoxedFuture<Result<Request>> {
			let token = self.0.clone();
			Box::pin(async move { request.with_auth_bearer(&token).xok() })
		}
	}

	/// An app password signs an older program in to the public repo, and to
	/// no space.
	#[beet_core::test]
	async fn refuses_an_app_password_session_in_a_space() {
		let host = TestPds::spawn(did()).await;
		let (password, _) = host
			.host
			.create_app_password(&did(), "reader")
			.await
			.unwrap();
		let session = Request::post(format!(
			"{}/xrpc/com.atproto.server.createSession",
			host.url
		))
		.with_json_body(&value!({
			"identifier": (did().as_str()),
			"password": password,
		}))
		.unwrap()
		.send()
		.await
		.unwrap()
		.into_result()
		.await
		.unwrap()
		.json::<Value>()
		.await
		.unwrap();
		session["did"].as_str().unwrap().xpect_eq(did().as_str());
		let pds = Pds::new(
			XrpcPds::new(did()).with_endpoint(&host.url).with_auth(Some(
				AppPasswordSession(
					session["accessJwt"].as_str().unwrap().into(),
				),
			)),
		);
		pds.put_record(&collection(), note("a")).await.unwrap();
		pds.package_space("todos")
			.unwrap()
			.create_space()
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("an app password cannot reach this");
	}

	/// A confidential client signs in through a pasted redirect, its
	/// assertion verified on the push, the code and every refresh.
	#[beet_core::test]
	async fn signs_in_a_confidential_client() {
		let host = TestPds::spawn(did()).await;
		let key = Es256Key::generate().unwrap();
		let client = OAuthConfidential::new(
			"https://beetmania.example",
			key.thumbprint(),
			&key,
		);
		host.host.know_client(
			OAuthClientMetadata::parse(
				&client.client_id(),
				&OAuthConfidential::metadata(
					client.site(),
					"Beetmania",
					AtprotoOAuth::SCOPE,
					client.public_keys().unwrap(),
				),
				client.public_keys().unwrap().xmap(Some),
			)
			.unwrap(),
			Timestamp::now(),
		);
		let session = AtprotoSignIn::confidential(did().as_str(), client)
			.with_pds(host.url.as_str())
			.with_presenter(|url| Box::pin(TestPds::approve(url)))
			.login(&crate::oauth::threaded_world())
			.await
			.unwrap();
		session
			.client
			.clone()
			.xpect_eq(AtprotoClient::OauthConfidential(
				OAuthConfidential::new(
					"https://beetmania.example",
					key.thumbprint(),
					&key,
				),
			));
		session
			.to_secret()
			.unwrap()
			.xpect_contains(r#""kind":"oauth_confidential""#);
		let (pds, _) = host.pds(&session);
		host.expire_tokens();
		pds.put_record(&collection(), note("a")).await.unwrap();
		// the push, the code and the refresh
		host.seen().assertions.xpect_eq(3);
	}

	/// A record names its blob as the PDS stored it, sniffed from the
	/// content: an executable uploaded as raw bytes is stored as one, a
	/// reference naming it raw bytes is refused, and [`BlobRef::of`]'s is
	/// admitted, as Bluesky's PDS answers.
	#[beet_core::test]
	async fn a_blob_is_referenced_as_stored() {
		let host = TestPds::spawn(did()).await;
		let (public, _) = host.pds(&host.login().await);
		let space = public.package_space("todos").unwrap();
		space.create_space().await.unwrap();
		let bytes = b"\x7FELF\x02\x01\x01";
		let blob = space
			.upload_blob(&bytes[..], MediaType::Bytes)
			.await
			.unwrap();
		blob.mime_type
			.xpect_eq(MediaType::Other("application/x-elf".into()));
		let record = |blob: &BlobRef| -> Rkeyed<AtprotoValue> {
			Rkeyed::new(
				Rkey::parse("a").unwrap(),
				value!({ "main": (Value::from_serde(blob).unwrap()) })
					.try_into()
					.unwrap(),
			)
		};
		let as_bytes = BlobRef {
			mime_type: MediaType::Bytes,
			..blob.clone()
		};
		space
			.put_record(&collection(), record(&as_bytes))
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("InvalidMimeType");
		space
			.put_record(
				&collection(),
				record(&BlobRef::of(bytes, MediaType::Bytes)),
			)
			.await
			.unwrap();
	}

	/// A publish over one PDS copies no bytes: the public copy's reference
	/// makes the space's upload public, and its cid is the original's.
	#[beet_core::test]
	async fn a_copy_reuses_the_upload() {
		let host = TestPds::spawn(did()).await;
		let (public, _) = host.pds(&host.login().await);
		let space = public.package_space("todos").unwrap();
		space.create_space().await.unwrap();
		public.shares_blobs_with(&space).xpect_true();
		let blob = space.upload_blob("shared", MediaType::Png).await.unwrap();
		let record: Rkeyed<AtprotoValue> = Rkeyed::new(
			Rkey::parse("a").unwrap(),
			value!({ "image": (Value::from_serde(&blob).unwrap()) })
				.try_into()
				.unwrap(),
		);
		let original = space.put_record(&collection(), record).await.unwrap();
		public.get_blob(&blob.cid).await.unwrap().xpect_none();
		let stored = space
			.get_record(&collection(), original.uri.rkey())
			.await
			.unwrap()
			.unwrap()
			.into_rkeyed();
		let mut report = ConvergeReport::default();
		public
			.converge_copy(&space, &collection(), stored, &mut report)
			.await
			.unwrap()
			.cid
			.xpect_eq(original.cid);
		public
			.get_blob(&blob.cid)
			.await
			.unwrap()
			.unwrap()
			.as_ref()
			.xpect_eq(b"shared".as_slice());
	}
}
