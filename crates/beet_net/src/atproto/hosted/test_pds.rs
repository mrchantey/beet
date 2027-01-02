//! [`TestPds`]: a [`PdsHost`] on a local port and what a test does to it.
use super::pds_host::*;
use super::test_group::*;
use crate::prelude::*;
use alloc::sync::Arc;
use beet_core::prelude::*;
use bytes::Bytes;
use core::sync::atomic::AtomicBool;
use core::sync::atomic::Ordering;
use std::sync::Mutex;
use std::sync::OnceLock;

/// A [`PdsHost`] over memory, listening, its accounts in a [`TestPlc`] and
/// each saying yes to whatever app asks to sign in as it, a browser on a page
/// with a link for yes and one for no. What it owes others waits for
/// [`deliver`](Self::deliver).
#[derive(Clone)]
pub struct TestPds {
	/// Where it listens.
	pub url: String,
	/// Its first account.
	pub did: Did,
	/// The host itself.
	pub host: PdsHost,
	/// The directory of its accounts.
	pub plc: TestPlc,
	watched: Arc<Watched>,
}

/// What a [`TestPds`] saw, and what it is to answer otherwise than its host
/// would.
#[derive(Default)]
struct Watched {
	seen: Mutex<PdsSeen>,
	issued: Mutex<HashSet<String>>,
	/// The access tokens to call lapsed.
	lapsed: Mutex<HashSet<String>>,
	/// The authorization server, unless the host is its own.
	issuer: OnceLock<PdsHost>,
	/// The paths answered to no other origin's page.
	same_origin: Mutex<HashSet<String>>,
	/// Whether the next upload finds its access token lapsed.
	lapses_upload: AtomicBool,
	/// Whether a file is altered on its way, up or down.
	alters_files: AtomicBool,
	/// Whether it says it begins no account for someone an app sends.
	begins_none: AtomicBool,
	/// The atmosphere groups among its accounts.
	groups: TestGroups,
}

/// What a test reads back of a [`TestPds`].
#[derive(Debug, Default, Clone)]
pub struct PdsSeen {
	/// Calls refused for want of the current nonce.
	pub nonce_refusals: u32,
	/// Refresh tokens redeemed.
	pub refreshes: u32,
	/// Calls an app proved itself in.
	pub assertions: u32,
	/// Space credentials issued.
	pub credentials: u32,
	/// Sign ins their app ended.
	pub revocations: u32,
	/// The scope each sign in asked for, in order.
	pub scopes: Vec<SmolStr>,
	/// Times it described itself.
	pub descriptions: u32,
	/// The length of each file that arrived, the refused among them.
	pub uploads: Vec<usize>,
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
		let watched = Arc::new(Watched::default());
		let (url, cell) = Self::listen(watched.clone()).await;
		let mut options = PdsHostOptions::new(
			&url,
			TableStore::new(InMemoryTableStore::new()),
			BlobStore::temp(),
			HostSecret::generate().unwrap(),
			PlcSigner::new(Es256Key::generate().unwrap()),
		);
		options.handle_domains = vec![Self::DOMAIN.into()];
		options.resolver = plc.resolver();
		options.groups = Some(GroupHost {
			open: true,
			..default()
		});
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

	/// A host of `did` whose authorization server is at another address, as a
	/// provider of many PDSs has one for them all: neither answers for the
	/// other, and each keeps nonces of its own.
	pub async fn spawn_apart(did: Did) -> Self {
		let this = Self::spawn(did).await;
		let options = this.host.options();
		let (issuer, cell) = Self::listen(this.watched.clone()).await;
		// one provider's two servers, over the same rows and secret
		let mut apart = PdsHostOptions::new(
			&issuer,
			options.rows.clone(),
			options.files.clone(),
			options.secret.clone(),
			options.signer.clone(),
		);
		apart.handle_domains = options.handle_domains.clone();
		apart.resolver = options.resolver.clone();
		let host = PdsHost::new(apart).unwrap();
		host.memory.nonce_shift.fetch_add(1000, Ordering::Relaxed);
		cell.set(host.clone()).unwrap();
		this.watched
			.issuer
			.set(host)
			.unwrap_or_else(|_| unreachable!());
		this
	}

	/// Listen for the host set in the cell answered, before which there is
	/// nobody to ask it anything.
	async fn listen(watched: Arc<Watched>) -> (String, Arc<OnceLock<PdsHost>>) {
		let cell = Arc::new(OnceLock::<PdsHost>::new());
		let served = cell.clone();
		let url = HttpServer::spawn_test(exchange_ext::handler_async(
			move |request: Request| {
				let (served, watched) = (served.clone(), watched.clone());
				async move { watched.answer(served.get().unwrap(), request).await }
			},
		))
		.await;
		(url, cell)
	}

	/// The url of its authorization server.
	pub fn issuer(&self) -> String {
		self.watched
			.issuer
			.get()
			.unwrap_or(&self.host)
			.url()
			.to_string()
	}

	/// Answer `path` to no page of another origin, as a provider that never
	/// thought of one.
	pub fn refuse_cross_origin(&self, path: &str) {
		self.watched
			.same_origin
			.lock()
			.unwrap()
			.insert(path.to_string());
	}

	/// Say from here on whether an account is `begun` for someone an app
	/// sends, as a provider that never thought of it does not.
	pub fn begin_accounts(&self, begun: bool) {
		self.watched.begins_none.store(!begun, Ordering::Relaxed);
	}

	/// Have `did` go by `handle`, beneath [`DOMAIN`](Self::DOMAIN), which
	/// resolves to it and which its document claims.
	pub async fn set_handle(&self, did: &Did, handle: &str) {
		self.host.set_handle(did, handle).await.unwrap();
		// listed as it now is, as a server does once it answered
		self.host.settle(did).await.unwrap();
	}

	/// The resolver of its accounts' handles.
	pub fn handles(&self) -> HandleResolver {
		HandleResolver::service(self.url.as_str())
	}

	/// `did`'s public repo, read around every sign in.
	pub async fn repo(&self, did: &Did) -> Pds {
		Pds::new(self.host.account(did).await.unwrap())
	}

	/// Know the app `metadata` describes, as its site serves it at the client
	/// id it names.
	pub fn publish_client(&self, metadata: Value) {
		let client_id = metadata["client_id"].as_str().unwrap();
		self.watched.issuer.get().unwrap_or(&self.host).know_client(
			OAuthClientMetadata::parse(client_id, &metadata, None).unwrap(),
			Timestamp::now(),
		);
	}

	/// End every sign in, as a host does once one is as old as it allows.
	pub async fn expire_sessions(&self) {
		for rows in self.partitions().await {
			let sign_ins = rows.table::<HostedSignIn>();
			for sign_in in sign_ins.get_all().await.unwrap() {
				sign_ins.remove(sign_in.key()).await.unwrap();
			}
		}
	}

	/// Host `did` too, whatever it is the hash of.
	pub async fn add_account(&self, did: &Did) {
		let label = Cid::raw(did.as_str().as_bytes()).to_string();
		let domain = &self.host.options().handle_domains[0];
		let handle = format!("{}.{domain}", &label[label.len() - 12..]);
		self.host
			.adopt_account(did, &handle, default())
			.await
			.unwrap();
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
	pub fn expire_tokens(&self) { self.watched.expire_tokens(); }

	/// Lapse every access token as the next upload ends, as one whose token
	/// ran out while it was sent finds it.
	pub fn lapse_next_upload(&self) {
		self.watched.lapses_upload.store(true, Ordering::Relaxed);
	}

	/// Alter every file from here on, up or down, its length kept.
	pub fn alter_files(&self) {
		self.watched.alters_files.store(true, Ordering::Relaxed);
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

	/// The atmosphere groups among its accounts.
	pub(super) fn groups(&self) -> &TestGroups { &self.watched.groups }

	/// What it saw.
	pub fn seen(&self) -> PdsSeen { self.watched.seen.lock().unwrap().clone() }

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
		self.login_for(did, AtprotoOAuth::SCOPE).await
	}

	/// [`login_as`](Self::login_as) asking for `scope`.
	pub async fn login_for(&self, did: &Did, scope: &str) -> AtprotoSession {
		AtprotoSignIn::public(did.as_str())
			.with_scope(scope)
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
	const UPLOAD: &'static str = "/xrpc/com.atproto.repo.uploadBlob";
	/// The longest body read.
	const MAX_BODY: usize = 64 * 1024 * 1024;

	fn expire_tokens(&self) {
		let issued = core::mem::take(&mut *self.issued.lock().unwrap());
		self.lapsed.lock().unwrap().extend(issued);
	}

	/// `bytes` as they pass, where they are a file their first flipped under
	/// [`TestPds::alter_files`].
	fn altered(&self, is_file: bool, bytes: Bytes) -> Bytes {
		if !is_file
			|| bytes.is_empty()
			|| !self.alters_files.load(Ordering::Relaxed)
		{
			return bytes;
		}
		let mut bytes = bytes.to_vec();
		bytes[0] ^= 0xff;
		bytes.into()
	}

	/// The answer of `host` to `request`, watched.
	async fn answer(&self, host: &PdsHost, request: Request) -> Response {
		let (mut parts, body) = request.into_parts();
		let path = parts.path_string();
		let asks_leave = parts.method() == &HttpMethod::Options;
		let issuer = self.issuer.get();
		let authorizes = path.starts_with("/oauth/")
			|| path == "/.well-known/oauth-authorization-server";
		if issuer
			.is_some_and(|issuer| (issuer.url() == host.url()) != authorizes)
		{
			return Response::from_status(StatusCode::NOT_FOUND);
		}
		if path == PdsHost::AUTHORIZE_PATH {
			return self.approve(host, &parts).await.unwrap();
		}
		let body = body.into_bytes_within(Self::MAX_BODY).await.unwrap();
		let uploads = path == Self::UPLOAD && !asks_leave;
		let body = self.altered(uploads, body);
		if uploads {
			self.seen.lock().unwrap().uploads.push(body.len());
			if self.lapses_upload.swap(false, Ordering::Relaxed) {
				self.expire_tokens();
			}
		}
		self.lapse(host, &mut parts);
		let form = serde_urlencoded::from_bytes::<Vec<(String, String)>>(&body)
			.unwrap_or_default();
		let sent = |name: &str, value: Option<&str>| {
			form.iter().any(|(key, held)| {
				key == name && value.is_none_or(|value| value == held)
			})
		};
		// a file arrives a piece at a time
		let passed = match uploads {
			true => Body::stream(futures_lite::stream::iter(
				body.chunks(64 * 1024)
					.map(|chunk| Ok(body.slice_ref(chunk)))
					.collect::<Vec<_>>(),
			)),
			false => body.clone().into(),
		};
		let response = host.answer(Request::from_parts(parts, passed)).await;
		let (mut head, answer) = response.into_parts();
		let answer = answer.into_bytes().await.unwrap();
		let mut answer = self.altered(path.ends_with(".getBlob"), answer);
		if self.same_origin.lock().unwrap().contains(&path) {
			for name in ["origin", "headers", "methods"] {
				head.headers_mut()
					.remove_raw(&format!("access-control-allow-{name}"));
			}
		}
		if let Some(issuer) = issuer
			&& path == "/.well-known/oauth-protected-resource"
		{
			let servers = value!({ "authorization_servers": [(issuer.url())] });
			answer = servers.to_json_string().into();
		}
		if self.begins_none.load(Ordering::Relaxed)
			&& path == "/.well-known/oauth-authorization-server"
		{
			let mut metadata =
				Value::parse_json(&String::from_utf8_lossy(&answer)).unwrap();
			metadata
				.insert("prompt_values_supported", value!(["login"]))
				.unwrap();
			answer = metadata.to_json_string().into();
		}
		let text = String::from_utf8_lossy(&answer);
		// a browser asking leave for a call has done nothing yet
		let done = head.status().is_ok() && !asks_leave;
		let mut seen = self.seen.lock().unwrap();
		if !done && text.contains(DpopNonce::USE_NONCE) {
			seen.nonce_refusals += 1;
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
		if done && path == "/xrpc/com.atproto.server.describeServer" {
			seen.descriptions += 1;
		}
		if done && path == "/oauth/par" {
			let scope = form.iter().find(|(key, _)| key == "scope");
			seen.scopes.extend(scope.map(|(_, scope)| scope.into()));
		}
		if done && path == "/oauth/revoke" && sent("token", None) {
			seen.revocations += 1;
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

	/// The account's answer to the app asking: a browser's own, by the link it
	/// follows, else yes, told as where to go next.
	async fn approve(
		&self,
		host: &PdsHost,
		parts: &RequestParts,
	) -> Result<Response> {
		// a browser asking by no navigation shows nobody the page, ie firefox
		// trying an address before it opens a window, refused as the reference
		// does
		let header = |name: &str| parts.headers().first_raw(name);
		let is_browser = header("user-agent")
			.is_some_and(|agent| agent.starts_with("Mozilla/"));
		if is_browser && header("sec-fetch-mode") != Some("navigate") {
			return Response::from_status(StatusCode::BAD_REQUEST).xok();
		}
		let uri = parts.get_param("request_uri").unwrap();
		// one naming no account asks for a new one
		let did = match host.app_request(uri).await?.hint {
			Some(hint) => host.find(&hint).await?,
			None => self.groups.makes().ok_or_else(|| {
				bevyhow!("this sign in was told of no account to make")
			})?,
		};
		let approver = self.groups.approver(&did);
		let approve = async || {
			self.groups.made(&did);
			host.approve_app(
				uri,
				&ProvenSignIn::new(
					did.clone(),
					approver.clone(),
					SignInProof::Operator,
				),
			)
			.await
		};
		match parts.get_param("answer") {
			Some("approve") => {
				return Response::temporary_redirect(approve().await?).xok();
			}
			Some(_) => {
				let landed = host.refuse_app(uri).await?;
				return Response::temporary_redirect(landed).xok();
			}
			None => {}
		}
		if !is_browser {
			return Response::ok_text(approve().await?).xok();
		}
		let link = |answer: &str| {
			let query = [("request_uri", uri), ("answer", answer)];
			serde_urlencoded::to_string(query)
				.map(|query| format!("?{}", query.replace('&', "&amp;")))
		};
		Response::ok_text(format!(
			"<!DOCTYPE html><html><body><p>Sign in as {did}</p>\
			 <a href=\"{}\">Approve</a> <a href=\"{}\">Deny</a></body></html>",
			link("approve")?,
			link("deny")?,
		))
		.with_content_type(MediaType::Html)
		.xok()
	}
}

#[cfg(test)]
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
	#[beet_core::test(timeout_ms = 60_000)]
	async fn xrpc_conforms() {
		let host = TestPds::spawn(did()).await;
		let (pds, _) = host.pds(&host.login().await);
		pds_test::run(&pds).await;
		pds_test::run_groups(&pds).await;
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

	/// A session its store would not have is answered, so no sign in is lost,
	/// and one it keeps is not.
	#[beet_core::test]
	async fn answers_a_session_it_cannot_keep() {
		let host = TestPds::spawn(did()).await;
		let session = host.login().await;
		let kept = async |store: SecretStore| {
			session.keep(&store, &TestPds::SESSION).await.unwrap()
		};
		kept(SecretStore::new(MemorySecretStore::default()))
			.await
			.xpect_none();
		kept(SecretStore::new(EnvSecretStore))
			.await
			.unwrap()
			.xmap(|session| AtprotoSession::parse("ATPROTO", &session))
			.unwrap()
			.xpect_eq(session.clone());
	}

	/// A space is read as the account this machine is signed in to, found by
	/// its did whatever secret keeps it, beside secrets that are no session.
	///
	/// REGRESSION: a launch at `--package=at:space/..` read its account's
	/// private space anonymously, so only a handle built in code opened one.
	#[cfg(all(feature = "vault", feature = "fs", not(target_arch = "wasm32")))]
	#[beet_core::test]
	async fn a_space_is_read_as_the_signed_in_account() {
		let (_user_dir, user) = UserSecretStore::temp();
		let store = SecretStore::new(user.clone());
		let host = TestPds::spawn(did()).await;
		let read = async |user: UserSecretStore| {
			let xrpc = XrpcPds::signed_in_from(did(), user)
				.with_endpoint(&host.url)
				.with_resolver(host.resolver());
			Pds::new(xrpc)
				.package_space("todos")
				.unwrap()
				.list_records(&collection())
				.await
		};
		let signed = Pds::new(host.xrpc(&host.login().await));
		let space = signed.package_space("todos").unwrap();
		space.create_space().await.unwrap();
		space.put_record(&collection(), note("a")).await.unwrap();

		store
			.overwrite(&SecretRef::new("A_KEY"), "beets", None, None)
			.await
			.unwrap();
		read(user.clone()).await.unwrap_err();
		let session = host.login().await.to_secret().unwrap();
		store
			.overwrite(&SecretRef::new("TODOS_OAUTH"), &session, None, None)
			.await
			.unwrap();
		read(user).await.unwrap().len().xpect_eq(1);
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

	/// A session granted creating or updating alone writes what it was
	/// granted, whether its caller says what it found or not, and is told
	/// the one it lacks of the other.
	#[beet_core::test]
	async fn a_write_asks_for_the_one_action_it_is() {
		let host = TestPds::spawn(did()).await;
		let granted = async |action: &str| {
			let session = AtprotoSignIn::public(did().as_str())
				.with_pds(host.url.as_str())
				.with_scope(format!(
					"atproto repo:{}?action={action}",
					collection()
				))
				.with_presenter(|url| Box::pin(TestPds::approve(url)))
				.login(&crate::oauth::threaded_world())
				.await
				.unwrap();
			host.pds(&session).0
		};
		let creator = granted("create").await;
		let updater = granted("update").await;
		let refused = |written: Result<StrongRef>, action: &str| {
			written
				.unwrap_err()
				.to_string()
				.xpect_contains(&format!("?action={action}`"));
		};

		let first = creator.put_record(&collection(), note("a")).await.unwrap();
		creator
			.put_record_if(&collection(), note("b"), Precondition::Absent)
			.await
			.unwrap();
		RecordConflict::of(
			&creator
				.put_record_if(&collection(), note("b"), Precondition::Absent)
				.await
				.unwrap_err(),
		)
		.is_some()
		.xpect_true();
		refused(creator.put_record(&collection(), note("a")).await, "update");

		let over = Precondition::Matches(first.cid.clone());
		refused(
			creator
				.put_record_if(&collection(), note("a"), over.clone())
				.await,
			"update",
		);
		updater
			.put_record_if(&collection(), note("a"), over)
			.await
			.unwrap();
		updater.put_record(&collection(), note("b")).await.unwrap();
		refused(updater.put_record(&collection(), note("c")).await, "create");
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

	/// A member writes a branch of a group's package with the scope a login
	/// asks for, and a session granted its own packages alone is refused,
	/// told to sign in again.
	#[beet_core::test]
	async fn a_member_writes_a_group_package() {
		let ada = Did::parse("did:plc:bbbbbbbbbbbbbbbbbbbbbbbb").unwrap();
		let host = TestPds::spawn(did()).await;
		host.add_account(&ada).await;
		let (group, _) = host.pds(&host.login().await);
		let package = group.package_space("todos").unwrap();
		package.create_space().await.unwrap();
		let mut policy = GroupPolicy::package();
		policy.set_grant(
			RoleGrant::new(RoleId::MEMBER)
				.with_read(true)
				.with_write(true),
		);
		package
			.update_space(SpacePolicy::of_group(&policy))
			.await
			.unwrap();
		let members = group.group_members(&did()).unwrap();
		members.create_space().await.unwrap();
		members
			.put(&Rkeyed::new(
				MembershipRecord::rkey_of(&ada).unwrap(),
				MembershipRecord::new([RoleId::MEMBER]),
			))
			.await
			.unwrap();
		let space = package.scope().space_ref().unwrap().clone();

		let (member, _) = host.pds(&host.login_as(&ada).await);
		let branches = member.space(space.clone()).unwrap();
		branches
			.put_record(&collection(), note("main"))
			.await
			.unwrap();
		branches
			.list_records(&collection())
			.await
			.unwrap()
			.len()
			.xpect_eq(1);

		let own_packages = AtprotoSignIn::public(ada.as_str())
			.with_pds(host.url.as_str())
			.with_scope(
				"atproto repo:* blob:*/* \
				 space:org.beet.space.package?skey=*&collection=*&manage=create",
			)
			.with_presenter(|url| Box::pin(TestPds::approve(url)))
			.login(&crate::oauth::threaded_world())
			.await
			.unwrap();
		host.pds(&own_packages)
			.0
			.space(space)
			.unwrap()
			.put_record(&collection(), note("main"))
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("sign in again with `beet atproto/login`");
	}

	/// An app password signs an older program in to the public repo, and to
	/// no space.
	#[beet_core::test]
	async fn refuses_an_app_password_session_in_a_space() {
		let host = TestPds::spawn(did()).await;
		let (password, _) = host
			.host
			.create_app_password(
				&ProvenSignIn::operator(did()),
				"reader",
				false,
			)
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
		let pds =
			Pds::new(XrpcPds::new(did()).with_endpoint(&host.url).with_auth(
				Some(AppPasswordSession(
					session["accessJwt"].as_str().unwrap().into(),
				)),
			));
		pds.put_record(&collection(), note("a")).await.unwrap();
		pds.package_space("todos")
			.unwrap()
			.create_space()
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("an app password cannot reach this");
	}

	/// An app password speaks for the person elsewhere, but for their private
	/// messages, which one made for them reaches.
	#[beet_core::test]
	async fn an_app_password_reaches_messages_where_told() {
		let host = TestPds::spawn(did()).await;
		for privileged in [false, true] {
			let (password, _) = host
				.host
				.create_app_password(
					&ProvenSignIn::operator(did()),
					&format!("messages-{privileged}"),
					privileged,
				)
				.await
				.unwrap();
			let session =
				PdsSession::sign_in(&host.url, did().as_str(), &password)
					.await
					.unwrap();
			for (method, allowed) in [
				("app.bsky.feed.getTimeline", true),
				("chat.bsky.convo.listConvos", privileged),
			] {
				session
					.call("com.atproto.server.getServiceAuth", true, |url| {
						Request::get(url)
							.with_param("aud", "did:web:view.example")
							.with_param("lxm", method)
							.xok()
					})
					.await
					.is_ok()
					.xpect_eq(allowed);
			}
		}
	}

	/// A body too large, or from someone who may send none, is refused.
	#[beet_core::test]
	async fn refuses_a_strangers_archive() {
		let host = TestPds::spawn(did()).await;
		for method in [
			"com.atproto.repo.uploadBlob",
			"com.atproto.repo.importRepo",
			"com.atproto.space.importRepo",
			"com.atproto.space.importSpaceMeta",
		] {
			// refused as a stranger, never for what the body holds
			Request::post(format!("{}/xrpc/{method}", host.url))
				.with_body(vec![0_u8; 1000])
				.send()
				.await
				.unwrap()
				.status()
				.xpect_eq(StatusCode::UNAUTHORIZED);
		}
		Request::post(format!("{}/oauth/par", host.url))
			.with_body(vec![b'a'; 40_000])
			.send()
			.await
			.unwrap()
			.status()
			.xpect_eq(StatusCode::CONTENT_TOO_LARGE);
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

	/// A store holding `film.mp4` of `size` bytes, as a source and the blob it
	/// comes to.
	async fn film(size: usize) -> (BlobSource, BlobRef) {
		let store = BlobStore::temp();
		let path = fwd_path!("film.mp4");
		let bytes = (0..size).map(|idx| idx as u8).collect::<Vec<_>>();
		store.insert(&path, bytes).await.unwrap();
		let source = BlobSource::open(&store, &path).await.unwrap();
		let blob = source.blob_ref().await.unwrap();
		(source, blob)
	}

	/// A record keeping `blob`, which a repo serves only once one does.
	fn keeping(blob: &BlobRef) -> Rkeyed<AtprotoValue> {
		Rkeyed::new(
			Rkey::parse("film").unwrap(),
			value!({ "film": (Value::from_serde(blob).unwrap()) })
				.try_into()
				.unwrap(),
		)
	}

	/// A token that runs out while a file is sent is refreshed and the file
	/// sent whole again, from its start, and it is fetched into a store as it
	/// was.
	#[beet_core::test]
	async fn resends_a_whole_file_past_an_expired_token() {
		const SIZE: usize = 1200 * 1024;
		let test = TestPds::spawn(did()).await;
		let (pds, _) = test.pds(&test.login().await);
		let (source, blob) = film(SIZE).await;
		test.lapse_next_upload();
		pds.upload_blob_from(source, &blob)
			.await
			.unwrap()
			.xpect_eq(blob.clone());
		test.seen().uploads.xpect_eq(vec![SIZE, SIZE]);
		test.seen().refreshes.xpect_eq(1);

		pds.has_blob(&blob).await.unwrap().xpect_false();
		pds.put_record(&collection(), keeping(&blob)).await.unwrap();
		pds.has_blob(&blob).await.unwrap().xpect_true();
		let store = BlobStore::temp();
		let path = fwd_path!("fetched.mp4");
		pds.fetch_blob(&blob.cid, &store, &path)
			.await
			.unwrap()
			.xpect_true();
		BlobSource::open(&store, &path)
			.await
			.unwrap()
			.hash()
			.await
			.unwrap()
			.cid()
			.xpect_eq(blob.cid);
	}

	/// A token already stale is replaced before a long file is sent, never
	/// after.
	#[beet_core::test]
	async fn recovers_a_stale_token_before_a_long_file() {
		let test = TestPds::spawn(did()).await;
		let (pds, _) = test.pds(&test.login().await);
		pds.put_record(&collection(), note("a")).await.unwrap();
		test.expire_tokens();
		let (source, blob) = film(1200 * 1024).await;
		pds.upload_blob_from(source, &blob).await.unwrap();
		test.seen().uploads.len().xpect_eq(1);
	}

	/// A blob altered on its way is an error either way, and no store shows
	/// one.
	#[beet_core::test]
	async fn refuses_a_blob_altered_on_the_way() {
		let test = TestPds::spawn(did()).await;
		let (pds, _) = test.pds(&test.login().await);
		let (source, blob) = film(100).await;
		pds.upload_blob_from(source.clone(), &blob).await.unwrap();
		pds.put_record(&collection(), keeping(&blob)).await.unwrap();
		test.alter_files();
		let store = BlobStore::temp();
		let path = fwd_path!("fetched.mp4");
		pds.fetch_blob(&blob.cid, &store, &path)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains(blob.cid.as_str())
			.xpect_contains("hashing to");
		store.exists(&path).await.unwrap().xpect_false();
		let cache = BlobCache::new(store);
		cache.open(&pds, &blob).await.unwrap_err();
		cache.store().list().await.unwrap().xpect_empty();
		pds.upload_blob_from(source, &blob)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("altered on the way");
	}

	/// A blob over the limit the server states is refused by name with none
	/// of it sent, dry or not, the limit asked for once. One the repo already
	/// holds is not.
	#[beet_core::test]
	async fn refuses_a_file_over_the_stated_limit() {
		let test =
			TestPds::spawn_with(did(), TestPlc::spawn().await, |options| {
				options.limits.file_bytes = 12;
			})
			.await;
		let (pds, _) = test.pds(&test.login().await);
		let (held_source, held) = film(12).await;
		// so the upload is not the call refused for a nonce
		pds.put_record(&collection(), note("a")).await.unwrap();
		pds.upload_blob_from(held_source, &held).await.unwrap();
		pds.put_record(&collection(), keeping(&held)).await.unwrap();
		let (source, blob) = film(13).await;
		for pds in [&pds, &pds.dry()] {
			pds.upload_blob_from(source.clone(), &blob)
				.await
				.unwrap_err()
				.to_string()
				.xpect_contains("`film.mp4` is 13 bytes")
				.xpect_contains("up to 12 bytes")
				.xpect_contains(&pds.describe());
		}
		pds.upload_file(
			&fwd_path!("cover.png"),
			"a cover image",
			MediaType::Png,
		)
		.await
		.unwrap_err()
		.to_string()
		.xpect_contains("`cover.png` is 13 bytes");
		test.seen().uploads.xpect_eq(vec![12]);
		test.seen().descriptions.xpect_eq(1);
	}

	/// An account's own limit, less than its server states, is found by trying
	/// and the server's refusal the answer.
	#[beet_core::test]
	async fn passes_on_a_limit_of_the_account() {
		let test = TestPds::spawn(did()).await;
		let (pds, _) = test.pds(&test.login().await);
		let own = PdsLimits {
			file_bytes: 12,
			..default()
		};
		test.host
			.account(&did())
			.await
			.unwrap()
			.set_limits(Some(own))
			.await
			.unwrap();
		// so the upload is not the call refused for a nonce
		pds.put_record(&collection(), note("a")).await.unwrap();
		let (source, blob) = film(13).await;
		let err = pds.upload_blob_from(source, &blob).await.unwrap_err();
		XrpcError::is(&err, "BlobTooLarge").xpect_true();
		test.seen().uploads.xpect_eq(vec![13]);
	}
}
