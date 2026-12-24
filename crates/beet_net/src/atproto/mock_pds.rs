//! A mock PDS, authorization server and space host on a local port, built
//! from the spaces report (`.agents/reports/spaces.md`), its lexicons
//! (`.agents/reports/spaces/lexicons/`) and the atproto OAuth spec, never
//! from a live PDS: a call the mock and the report disagree on is a bug in
//! the mock.
//!
//! The wire is the protocol's, the storage an [`EmulatorPds`] root per
//! account, so the mock checks what a client sends and answers as a PDS
//! answers:
//!
//! - the authorization server: protected resource and server metadata, PAR,
//!   the authorization page (a browser's with the two answers a person has,
//!   any other caller's the approved redirect's url), the token endpoint for
//!   codes and single use refresh tokens, revocation, PKCE, DPoP proofs and
//!   nonces, a hosted public client's metadata, a confidential client's
//!   assertion, the account a login hints at;
//! - the scopes a session was granted, a write to a public repo refused
//!   without its collection's;
//! - every call of a page of another origin, as a PDS allows it;
//! - a did directory (`/<did>`) answering each account's document, its
//!   handle, its `#atproto` signing key and `#atproto_kem` key beside the
//!   mock's url, and each handle's did (`resolveHandle`);
//! - the account calls of `com.atproto.repo.*`, `com.atproto.sync.getBlob`
//!   and `listBlobs` and `com.atproto.space.*`, with their declared errors;
//! - a space's lifecycle and its writes (no swap, `createRecord` refusing an
//!   existing record), listing descending by uri with a cursor, its commit,
//!   operation log and archive;
//! - one blob pool per account, a blob served from the public repo only
//!   once a public record references it;
//! - a legacy session (an app password's bearer token) refused by every
//!   space call, as the PDS refuses it;
//! - every space call held to the scope its session was granted
//!   ([`SpaceScope`]);
//! - the space host: delegation tokens, `authorizeSpaceSync` under each
//!   space's policy ([`Pds::member_access`], `publicRead` issuing to anyone),
//!   its notification registration confirmed first, credentials expired or
//!   revoked by `jti`, `listWriters`, and every commit and record a
//!   credential reads answered with its MAC;
//! - write notifications, queued in an outbox a test delivers
//!   ([`MockPds::deliver`]) or drops, as a host sends them asynchronously;
//! - atmosphere groups ([`MockPds::add_group`]) by their own specification:
//!   a sign in as one approved by a member, its session held to their roles at
//!   every request, a call of a person's proxied to the group's host, each
//!   join policy and what a membership written or deleted does.
use super::mock_group::MockGroup;
use crate::prelude::*;
use alloc::sync::Arc;
use base64::Engine;
use beet_core::prelude::*;
use bytes::Bytes;
use sha2::Digest;
use std::sync::Mutex;

/// A running mock: its url, its first account and the controls a test
/// turns.
#[derive(Clone)]
pub struct MockPds {
	/// Where it listens.
	pub url: String,
	/// The first account it hosts.
	pub did: Did,
	pub(super) state: Arc<Mutex<MockState>>,
}

/// One account the mock hosts.
#[derive(Clone)]
struct MockAccount {
	repo: EmulatorPds,
	/// Every upload, the account's one pool.
	pool: HashMap<Cid, (Bytes, MediaType)>,
	/// The `#atproto` key its tokens are signed with.
	signing: Es256Key,
	/// The `#atproto_kem` key's private half, held by its repo host.
	kem: p256::SecretKey,
	/// The handle it goes by.
	handle: Option<SmolStr>,
}

/// What a live token is good for.
#[derive(Clone)]
pub(super) struct Grant {
	pub(super) account: Did,
	/// The member whose roles a session signed in as a group acts by, `None`
	/// for a person's.
	pub(super) member: Option<Did>,
	/// The thumbprint of the DPoP key it is bound to.
	jkt: SmolStr,
	/// The scope its login asked for.
	scope: SmolStr,
}

impl Grant {
	/// Whether it may write `collection` in the account's public repo.
	fn writes(&self, collection: &str) -> bool {
		Self::scope_writes(&self.scope, collection)
	}

	/// Whether `scope` lets its holder write `collection` in their public
	/// repo.
	pub(super) fn scope_writes(scope: &str, collection: &str) -> bool {
		scope.split(' ').any(|scope| {
			scope.strip_prefix("repo:").is_some_and(|scope| {
				let named = scope.split('?').next().unwrap_or(scope);
				named == "*" || named == collection
			})
		})
	}
}

impl MockAccount {
	fn new(did: Did) -> Self {
		Self {
			repo: EmulatorPds::new(did, BlobStore::temp()),
			pool: default(),
			signing: Es256Key::generate().unwrap(),
			kem: SpaceKem::generate().unwrap(),
			handle: None,
		}
	}
}

pub(super) struct MockState {
	url: String,
	/// The authorization server's url, the PDS's own unless it is
	/// [apart](MockPds::spawn_apart).
	issuer: String,
	/// The paths answered to no other origin's page.
	same_origin: HashSet<String>,
	accounts: HashMap<Did, MockAccount>,
	/// The account a legacy bearer session is.
	primary: Did,
	nonce: u32,
	pushed: HashMap<SmolStr, Pushed>,
	codes: HashMap<SmolStr, Pushed>,
	/// The groups it hosts beside people's accounts.
	pub(super) groups: HashMap<Did, MockGroup>,
	/// The group the next sign in for a new account makes, `None` where the
	/// server makes none.
	pub(super) makes: Option<Did>,
	/// Live access tokens, by token.
	pub(super) access: HashMap<SmolStr, Grant>,
	/// Live refresh tokens, by token.
	pub(super) refresh: HashMap<SmolStr, Grant>,
	issued: u32,
	/// The confidential client's published key, by client id.
	clients: HashMap<SmolStr, Value>,
	/// The metadata a hosted public client publishes, by client id.
	public_clients: HashMap<SmolStr, Value>,
	/// The endpoint of each service a call is proxied to, by its did and
	/// `#fragment`, as a PDS reads it from the service's did document.
	services: HashMap<SmolStr, String>,
	pub(super) host: HostState,
	/// The largest blob taken, and whether `describeServer` says so.
	blob_limit: Option<(u64, bool)>,
	/// Whether the next upload finds its access token lapsed.
	lapse_upload: bool,
	/// Whether a blob is altered on its way, up or down.
	alter_blobs: bool,
	/// What the mock saw, for a test to read.
	pub seen: Seen,
}

/// The space host's own state.
#[derive(Default)]
pub(super) struct HostState {
	/// Delegation tokens spent, by `jti`: each is single use.
	spent: HashSet<SmolStr>,
	/// Every credential issued, by `jti`.
	credentials: HashMap<SmolStr, Issued>,
	/// Credentials revoked early, by `jti`.
	revoked: HashSet<SmolStr>,
	/// Each space's writer set, by repo.
	writers: HashMap<SpaceRef, HashMap<Did, WriterState>>,
	/// Each space's latest revision.
	space_revs: HashMap<SpaceRef, Tid>,
	registrations: HashMap<SpaceRef, Registered>,
	/// Notifications to send: the endpoint and the body.
	outbox: Vec<(String, Value)>,
}

impl HostState {
	/// The credentials `authority` issued for its spaces, by `jti` with the
	/// space and its reader, and each other account in a writer set of its.
	pub(super) fn issued_by(
		&self,
		authority: &Did,
	) -> (Vec<(SmolStr, SpaceRef, Did)>, Vec<(SpaceRef, Did)>) {
		let credentials = self
			.credentials
			.iter()
			.filter(|(_, issued)| &issued.space.authority == authority)
			.filter_map(|(jti, issued)| {
				let reader = issued.reader.clone()?;
				Some((jti.clone(), issued.space.clone(), reader))
			})
			.collect();
		let writers = self
			.writers
			.iter()
			.filter(|(space, _)| &space.authority == authority)
			.flat_map(|(space, writers)| {
				writers.keys().map(|writer| (space.clone(), writer.clone()))
			})
			.filter(|(_, writer)| writer != authority)
			.collect();
		(credentials, writers)
	}

	/// Refuse the credential `jti` from here on.
	pub(super) fn revoke(&mut self, jti: SmolStr) { self.revoked.insert(jti); }

	/// Take `writer` out of `space`'s writer set.
	pub(super) fn drop_writer(&mut self, space: &SpaceRef, writer: &Did) {
		if let Some(writers) = self.writers.get_mut(space) {
			writers.remove(writer);
		}
	}
}

struct Issued {
	space: SpaceRef,
	/// Whose delegation it was issued on, `None` for a space anyone reads.
	reader: Option<Did>,
	/// Lapsed by the test's clock, ie [`MockPds::expire_credentials`].
	expired: bool,
}

struct Registered {
	registration: SyncRegistration,
	/// The credential it lives as long as.
	credential: SmolStr,
	/// Whether its one `#registrationExpired` was sent.
	lapsed: bool,
}

/// What a test reads back.
#[derive(Debug, Default, Clone)]
pub struct Seen {
	/// Proofs refused for want of the current nonce.
	pub nonce_refusals: u32,
	/// Refresh tokens redeemed.
	pub refreshes: u32,
	/// Sessions their client ended.
	pub revocations: u32,
	/// Client assertions that verified.
	pub assertions: u32,
	/// The scope each authorization asked for, in order.
	pub scopes: Vec<SmolStr>,
	/// Credentials issued.
	pub credentials: u32,
	/// Registrations confirmed with their syncer.
	pub confirmations: u32,
	/// Credentialed reads that asked for no MAC.
	pub unmacd: u32,
	/// Nonce refusals answering a call that carried a body, which a real
	/// PDS may refuse unread, closing the connection mid-body.
	pub refused_bodies: u32,
	/// How many times the server was asked to describe itself.
	pub descriptions: u32,
	/// The length of each upload that arrived, refused ones among them.
	pub uploads: Vec<usize>,
}

#[derive(Clone)]
struct Pushed {
	client_id: SmolStr,
	redirect_uri: SmolStr,
	challenge: SmolStr,
	state: SmolStr,
	scope: SmolStr,
	jkt: SmolStr,
	/// The account the login hinted at.
	account: Did,
	/// The member approving a sign in as a group.
	member: Option<Did>,
	/// Whether the answer is asked for in the redirect's fragment.
	fragment: bool,
}

impl Pushed {
	/// The redirect answering `answer`.
	fn redirect(&self, issuer: &str, answer: (&str, &str)) -> String {
		let answer = serde_urlencoded::to_string([
			answer,
			("state", self.state.as_str()),
			("iss", issuer),
		])
		.unwrap();
		let sign = match self.fragment {
			true => '#',
			false => '?',
		};
		format!("{}{sign}{answer}", self.redirect_uri)
	}
}

impl MockPds {
	/// The bearer token a legacy app password session presents.
	pub const LEGACY_TOKEN: &'static str = "app-password-session";
	/// The secret a test's session is kept in.
	pub const SESSION: SecretRef = SecretRef::new_static("ATPROTO");

	/// A mock hosting `did`, listening, its own authorization server.
	pub async fn spawn(did: Did) -> Self {
		let mock = Self::listen(did).await;
		mock.state.lock().unwrap().issuer = mock.url.clone();
		mock
	}

	/// A mock hosting `did` whose authorization server is at another
	/// address, as a provider of many PDSs has one for them all: neither
	/// answers for the other, and each keeps nonces of its own.
	pub async fn spawn_apart(did: Did) -> Self {
		let mock = Self::listen(did).await;
		let issuer = Self::serve(mock.state.clone(), true).await;
		mock.state.lock().unwrap().issuer = issuer;
		mock
	}

	/// The url of the authorization server.
	pub fn issuer(&self) -> String { self.state.lock().unwrap().issuer.clone() }

	/// Answer `path` to no page of another origin, as a provider that never
	/// thought of one.
	pub fn refuse_cross_origin(&self, path: &str) {
		self.state
			.lock()
			.unwrap()
			.same_origin
			.insert(path.to_string());
	}

	/// The address a server of `state` answers at, `is_issuer` one that is the
	/// authorization server alone.
	async fn serve(state: Arc<Mutex<MockState>>, is_issuer: bool) -> String {
		HttpServer::spawn_test(exchange_ext::handler_async(
			move |request: Request| {
				let state = state.clone();
				async move { MockState::answer(state, is_issuer, request).await }
			},
		))
		.await
	}

	async fn listen(did: Did) -> Self {
		let mut accounts = HashMap::default();
		accounts.insert(did.clone(), MockAccount::new(did.clone()));
		let state = Arc::new(Mutex::new(MockState {
			url: String::new(),
			issuer: String::new(),
			same_origin: default(),
			accounts,
			primary: did.clone(),
			nonce: 1,
			pushed: default(),
			codes: default(),
			groups: default(),
			makes: None,
			access: default(),
			refresh: default(),
			issued: 0,
			clients: default(),
			public_clients: default(),
			services: default(),
			host: default(),
			blob_limit: None,
			lapse_upload: false,
			alter_blobs: false,
			seen: default(),
		}));
		let url = Self::serve(state.clone(), false).await;
		state.lock().unwrap().url = url.clone();
		Self { url, did, state }
	}

	/// Host `did` too.
	pub fn add_account(&self, did: &Did) {
		self.state
			.lock()
			.unwrap()
			.accounts
			.insert(did.clone(), MockAccount::new(did.clone()));
	}

	/// Have `did` go by `handle`, which resolves to it and which its
	/// document claims.
	pub fn set_handle(&self, did: &Did, handle: &str) {
		if let Some(account) = self.state.lock().unwrap().accounts.get_mut(did)
		{
			account.handle = Some(handle.into());
		}
	}

	/// The resolver of the mock's accounts' handles.
	pub fn handles(&self) -> HandleResolver {
		HandleResolver::Service {
			host: self.url.as_str().into(),
		}
	}

	/// `did`'s repo as the mock keeps it, read around every session.
	pub fn repo(&self, did: &Did) -> Pds {
		Pds::new(self.state.lock().unwrap().accounts[did].repo.clone())
	}

	/// Proxy a call naming `aud` (`atproto-proxy`, a did and `#fragment`)
	/// to `endpoint`, as a PDS does once the service's did document names
	/// it there.
	pub fn add_service(&self, aud: &str, endpoint: &str) {
		self.state
			.lock()
			.unwrap()
			.services
			.insert(aud.into(), endpoint.trim_end_matches('/').to_string());
	}

	/// A service auth token `did`'s key signs to call `lxm` at `aud`, as
	/// `getServiceAuth` answers it.
	pub fn service_auth(&self, did: &Did, aud: &str, lxm: &Nsid) -> String {
		ServiceAuth::new(did.clone(), aud, lxm.clone(), Timestamp::now())
			.sign(&self.state.lock().unwrap().accounts[did].signing)
			.unwrap()
	}

	/// The resolver answering the mock's accounts' documents.
	pub fn resolver(&self) -> DidResolver {
		DidResolver {
			plc_directory: self.url.as_str().into(),
		}
	}

	/// Rotate the DPoP nonce, as a server does every few minutes.
	pub fn rotate_nonce(&self) { self.state.lock().unwrap().nonce += 1; }

	/// Take blobs of up to `limit` bytes, saying so in `describeServer` where
	/// `stated`.
	pub fn limit_blobs(&self, limit: u64, stated: bool) {
		self.state.lock().unwrap().blob_limit = Some((limit, stated));
	}

	/// Lapse every access token as the next upload ends, as one whose token
	/// ran out while it was sent finds it.
	pub fn lapse_next_upload(&self) {
		self.state.lock().unwrap().lapse_upload = true;
	}

	/// Alter every blob from here on, up or down, its length kept.
	pub fn alter_blobs(&self) { self.state.lock().unwrap().alter_blobs = true; }

	/// Lapse every live access token.
	pub fn expire_tokens(&self) { self.state.lock().unwrap().access.clear(); }

	/// Lapse every space credential issued, and with them every
	/// registration they kept.
	pub fn expire_credentials(&self) {
		for issued in self.state.lock().unwrap().host.credentials.values_mut() {
			issued.expired = true;
		}
	}

	/// Revoke every credential issued so far by its `jti`, as
	/// `notifyCredentialsRevoked` does, ahead of its expiry.
	pub fn revoke_all(&self) {
		let mut state = self.state.lock().unwrap();
		let issued = state.host.credentials.keys().cloned().collect::<Vec<_>>();
		state.host.revoked.extend(issued);
	}

	/// Replace `did`'s KEM key, as a PLC update does: a syncer holding the
	/// old one derives secrets the host no longer shares.
	pub fn rotate_kem(&self, did: &Did) {
		if let Some(account) = self.state.lock().unwrap().accounts.get_mut(did)
		{
			account.kem = SpaceKem::generate().unwrap();
		}
	}

	/// List `member` in the memberspace `space`, reading and writing.
	pub fn add_member(
		&self,
		space: &SpaceRef,
		member: &Did,
		read: bool,
		write: bool,
	) {
		let authority = Pds::new(
			self.state.lock().unwrap().accounts[&space.authority]
				.repo
				.clone(),
		);
		async_ext::block_on(
			authority.space(space.clone()).unwrap().put_members(vec![
				SpaceMember {
					did: member.clone(),
					read,
					write,
				},
			]),
		)
		.unwrap();
	}

	/// Publish a confidential client's key set at `client_id`.
	pub fn register_client(&self, client_id: &str, jwk: Value) {
		self.state
			.lock()
			.unwrap()
			.clients
			.insert(client_id.into(), jwk);
	}

	/// Publish a hosted public client's `metadata`, as its site serves it at
	/// the client id it names.
	pub fn publish_client(&self, metadata: Value) {
		let client_id =
			SmolStr::new(metadata["client_id"].as_str().unwrap_or_default());
		self.state
			.lock()
			.unwrap()
			.public_clients
			.insert(client_id, metadata);
	}

	/// Lapse every refresh token, as a server does once a session is as old
	/// as it allows.
	pub fn expire_sessions(&self) {
		let mut state = self.state.lock().unwrap();
		state.access.clear();
		state.refresh.clear();
	}

	/// What the mock saw.
	pub fn seen(&self) -> Seen { self.state.lock().unwrap().seen.clone() }

	/// Whether `token` is a live refresh token.
	pub fn refresh_is_live(&self, token: &str) -> bool {
		self.state.lock().unwrap().refresh.contains_key(token)
	}

	/// Send every queued notification, answering how many went.
	pub async fn deliver(&self) -> Result<usize> {
		let outbox =
			core::mem::take(&mut self.state.lock().unwrap().host.outbox);
		for (endpoint, body) in &outbox {
			Request::post(format!(
				"{endpoint}/xrpc/{}",
				SpaceSyncer::NOTIFY_SPACE_UPDATE
			))
			.with_json_body(body)?
			.send()
			.await?
			.into_result()
			.await?;
		}
		outbox.len().xok()
	}

	/// Drop every queued notification, as a lost request does, answering
	/// how many.
	pub fn drop_notices(&self) -> usize {
		core::mem::take(&mut self.state.lock().unwrap().host.outbox).len()
	}

	/// A test's browser: open the authorization url, which answers the
	/// redirect, and follow it.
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

	/// The session a public login of the first account signs in.
	pub async fn login(&self) -> AtprotoSession {
		self.login_as(&self.did).await
	}

	/// The session a public login of `did` through the mock signs in, its
	/// loopback receiver in a world of its own.
	pub async fn login_as(&self, did: &Did) -> AtprotoSession {
		AtprotoSignIn::public(did.as_str())
			.with_pds(self.url.as_str())
			.with_presenter(|url| Box::pin(Self::approve(url)))
			.login(&crate::oauth::threaded_world())
			.await
			.unwrap()
	}

	/// [`pds`](Self::pds)'s provider itself, for a caller that needs the
	/// `XrpcPds`.
	pub fn xrpc(&self, session: &AtprotoSession) -> XrpcPds {
		self.xrpc_in(session, SecretStore::new(MemorySecretStore::default()))
	}

	/// An `XrpcPds` of the account `session` signs in, through the mock,
	/// its dids resolved by the mock, its session kept in a memory store
	/// the test can read.
	pub fn pds(&self, session: &AtprotoSession) -> (Pds, SecretStore) {
		let store = SecretStore::new(MemorySecretStore::default());
		(Pds::new(self.xrpc_in(session, store.clone())), store)
	}

	/// An `XrpcPds` of the account `session` signs in, its session written
	/// to `store` as [`SESSION`](Self::SESSION) and read and rotated there.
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

/// A refusal in the protocol's shape.
pub(super) fn refuse(
	status: StatusCode,
	error: &str,
	message: &str,
) -> Response {
	Response::from_status(status).with_body(
		value!({ "error": error, "message": message }).to_json_string(),
	)
}

pub(super) fn bad_request(error: &str, message: &str) -> Response {
	refuse(StatusCode::BAD_REQUEST, error, message)
}

fn unauthorized(error: &str, message: &str) -> Response {
	refuse(StatusCode::UNAUTHORIZED, error, message)
}

pub(super) fn json(value: Value) -> Response {
	Response::ok_text(value.to_json_string()).with_content_type(MediaType::Json)
}

/// `response` with each header of `headers`.
fn with_headers(
	response: Response,
	headers: Vec<(&'static str, String)>,
) -> Response {
	headers
		.into_iter()
		.fold(response, |response, (name, value)| {
			response.with_header(name, &value)
		})
}

/// The name a refusal from the emulator carries, read from its message.
pub(super) fn emulator_error(err: BevyError) -> Response {
	let message = err.to_string();
	if RecordConflict::of(&err).is_some() {
		return bad_request("RecordAlreadyExists", &message);
	}
	for name in ["SpaceNotFound", "RecordNotFound", "RepoNotFound"] {
		if message.contains(name) {
			return bad_request(name, &message);
		}
	}
	if message.contains("cannot update") {
		return bad_request("RecordNotFound", &message);
	}
	bad_request("InvalidRequest", &message)
}

/// Who a resource call is from.
enum Caller {
	/// An account's own session.
	Session(Did),
	/// A space credential, its signature verified, for the space it names.
	Credential,
}

/// The parsed parts of one request the dispatch reads.
pub(super) struct Call {
	xrpc: String,
	headers: HeaderMap,
	query: HashMap<&'static str, SmolStr>,
	body: Value,
}

impl Call {
	/// `name` from the query, else the json body.
	fn text(&self, name: &str) -> Result<SmolStr> {
		self.query
			.get(name)
			.cloned()
			.or_else(|| self.body[name].as_str().ok().map(SmolStr::new))
			.ok_or_else(|| bevyhow!("`{name}` is required"))
	}

	/// Whether it is a space's call rather than the public repo's.
	pub(super) fn is_space(&self) -> bool {
		self.xrpc.starts_with("com.atproto.space.")
			|| self.xrpc.starts_with("com.atproto.memberspace.")
	}

	/// The method's own name, its namespace left off.
	fn method(&self) -> &str {
		self.xrpc.rsplit('.').next().unwrap_or_default()
	}

	/// Whether it manages a space rather than its records.
	pub(super) fn is_managing(&self) -> bool {
		[
			"createSpace",
			"updateSpace",
			"deleteSpace",
			"putMembers",
			"removeMembers",
			"removeWriter",
		]
		.contains(&self.method())
	}

	/// Whether it is a space's call changing nothing.
	pub(super) fn is_space_read(&self) -> bool {
		self.is_space()
			&& !self.is_managing()
			&& ![
				"createRecord",
				"putRecord",
				"deleteRecord",
				"applyWrites",
				"clearRecords",
			]
			.contains(&self.method())
	}

	/// The collections of the public repo it writes.
	pub(super) fn public_collections(&self) -> Vec<SmolStr> {
		match self.xrpc.as_str() {
			"com.atproto.repo.createRecord"
			| "com.atproto.repo.putRecord"
			| "com.atproto.repo.deleteRecord" => {
				self.text("collection").into_iter().collect()
			}
			"com.atproto.repo.applyWrites" => self.body["writes"]
				.as_list()
				.into_iter()
				.flatten()
				.filter_map(|write| write["collection"].as_str().ok())
				.map(SmolStr::new)
				.collect(),
			_ => default(),
		}
	}

	fn space(&self) -> Result<Option<SpaceRef>> {
		self.text("space")
			.ok()
			.map(|space| SpaceRef::parse(&space))
			.transpose()
	}
}

/// One `space:` permission of a session's scope (proposal 0016, "OAuth
/// scopes"), as a PDS checks a call against it.
pub(super) struct SpaceScope<'a> {
	space_type: &'a str,
	params: Vec<(&'a str, &'a str)>,
}

impl<'a> SpaceScope<'a> {
	/// Refuse `call`, of the space `space` where it names one, unless a
	/// permission of `scope`, which `holder` granted, covers all it does.
	pub(super) fn check(
		scope: &'a str,
		holder: &Did,
		space: Option<&SpaceRef>,
		call: &Call,
	) -> core::result::Result<(), Response> {
		let method = call.method();
		let text = |name: &str| call.text(name).unwrap_or_default();
		// a call naming no space names one of the holder's by its parts
		let target = match space {
			Some(space) => (
				space.authority.to_string(),
				space.r#type.to_string(),
				space.key.to_string(),
			),
			None => (
				holder.to_string(),
				text("spaceType").to_string(),
				text("skey").to_string(),
			),
		};
		let collection = text("collection").to_string();
		// each thing done: the parameter granting it, its value and the
		// collection it is done to
		let needs = match method {
			"getDelegationToken" => vec![("action", "read", None)],
			"putRecord" => vec![
				("action", "create", Some(collection.clone())),
				("action", "update", Some(collection)),
			],
			"createRecord" => vec![("action", "create", Some(collection))],
			"deleteRecord" => vec![("action", "delete", Some(collection))],
			"clearRecords" => vec![("action", "delete", Some("*".into()))],
			"applyWrites" => call.body["writes"]
				.as_list()
				.into_iter()
				.flatten()
				.map(|write| {
					let kind = write["$type"].as_str().unwrap_or_default();
					let action = ["create", "update", "delete"]
						.into_iter()
						.find(|action| kind.ends_with(action))
						.unwrap_or_default();
					let collection =
						write["collection"].as_str().unwrap_or_default();
					("action", action, Some(collection.to_string()))
				})
				.collect(),
			"createSpace" => vec![("manage", "create", None)],
			"deleteSpace" => vec![("manage", "delete", None)],
			"updateSpace" | "putMembers" | "removeMembers" | "removeWriter" => {
				vec![("manage", "update", None)]
			}
			_ => vec![("action", "read_self", None)],
		};
		let grants = scope
			.split(' ')
			.filter_map(|scope| scope.strip_prefix("space:"))
			.map(Self::read)
			.filter(|grant| grant.covers(holder, &target))
			.collect::<Vec<_>>();
		for (param, value, collection) in needs {
			let granted = grants.iter().any(|grant| {
				grant.grants(param, value)
					&& collection.as_ref().is_none_or(|collection| {
						// no declaration is resolved here, so a grant names
						// its collections
						grant
							.values("collection")
							.any(|held| held == "*" || held == collection)
					})
			});
			if !granted {
				return Err(refuse(
					StatusCode::FORBIDDEN,
					"ScopeMissing",
					&format!(
						"the session's scope grants no `{param}={value}` of \
						 `{}` under `{}`",
						target.1, target.0
					),
				));
			}
		}
		Ok(())
	}

	fn read(text: &'a str) -> Self {
		let (space_type, params) = text.split_once('?').unwrap_or((text, ""));
		Self {
			space_type,
			params: params
				.split('&')
				.filter_map(|param| param.split_once('='))
				.collect(),
		}
	}

	fn values(&self, name: &str) -> impl Iterator<Item = &'a str> {
		self.params
			.iter()
			.filter(move |(param, _)| *param == name)
			.map(|(_, value)| *value)
	}

	/// Whether it selects the space of `authority`, `type` and `skey`.
	fn covers(
		&self,
		holder: &Did,
		(authority, space_type, skey): &(String, String, String),
	) -> bool {
		(self.space_type == "*" || self.space_type == space_type)
			&& match self.values("authority").next().unwrap_or("self") {
				"*" => true,
				"self" => authority == holder.as_str(),
				named => named == authority,
			} && match self.values("skey").next().unwrap_or("*") {
			"*" => true,
			named => named == skey,
		}
	}

	/// Whether it names `value` for `param`, every action where it names
	/// none and no management.
	fn grants(&self, param: &str, value: &str) -> bool {
		(param == "action" && self.values(param).next().is_none())
			|| self.values(param).any(|held| {
				held == value || (held == "read" && value == "read_self")
			})
	}
}

impl MockState {
	/// The nonce of the server a proof is for, `url` the request's.
	fn nonce(&self, url: &str) -> String {
		match self.is_apart() && url.starts_with(&self.issuer) {
			true => format!("issuer-nonce-{}", self.nonce),
			false => format!("nonce-{}", self.nonce),
		}
	}

	/// Whether the authorization server is at another address.
	fn is_apart(&self) -> bool { self.issuer != self.url }

	/// The query parameters any call reads.
	const PARAMS: [&'static str; 21] = [
		"handle",
		"space",
		"repo",
		"did",
		"collection",
		"rkey",
		"cid",
		"cursor",
		"limit",
		"reverse",
		"spaceDid",
		"spaceType",
		"client_id",
		"request_uri",
		"since",
		"excludeValues",
		"credentialKey",
		"token",
		"challenge",
		"aud",
		"lxm",
	];

	async fn answer(
		state: Arc<Mutex<Self>>,
		is_issuer: bool,
		request: Request,
	) -> Response {
		let same_origin = state
			.lock()
			.unwrap()
			.same_origin
			.contains(&request.url().path_string());
		if same_origin {
			return Self::respond(state, is_issuer, request).await;
		}
		// a page of another origin asks first, naming the headers it sends
		if let Some(headers) =
			request.headers.first_raw("access-control-request-headers")
		{
			return Response::from_status(StatusCode::NO_CONTENT)
				.with_header("access-control-allow-origin", "*")
				.with_header("access-control-allow-methods", "GET, POST")
				.with_header("access-control-allow-headers", headers);
		}
		let carried =
			!matches!(&request.body, Body::Bytes(bytes) if bytes.is_empty());
		let response = Self::respond(state.clone(), is_issuer, request).await;
		if carried
			&& response.status() == StatusCode::UNAUTHORIZED
			&& response.headers().first_raw(DpopNonce::HEADER).is_some()
		{
			state.lock().unwrap().seen.refused_bodies += 1;
		}
		response
			.with_header("access-control-allow-origin", "*")
			.with_header(
				"access-control-expose-headers",
				"dpop-nonce, www-authenticate, content-type",
			)
	}

	async fn respond(
		state: Arc<Mutex<Self>>,
		is_issuer: bool,
		request: Request,
	) -> Response {
		let path = request.url().path_string();
		let query_string = request.parts().query_string();
		let http_method = *request.method();
		let headers = request.headers.clone();
		let method = request.method().into_http().as_str().to_string();
		let (url, issuer, is_apart) = {
			let state = state.lock().unwrap();
			(state.url.clone(), state.issuer.clone(), state.is_apart())
		};
		let is_authorization = path.starts_with("/oauth/")
			|| path == "/.well-known/oauth-authorization-server";
		if is_apart && is_issuer != is_authorization {
			return Response::from_status(StatusCode::NOT_FOUND);
		}
		let full_url = match is_authorization {
			true => format!("{issuer}{path}"),
			false => format!("{url}{path}"),
		};
		let query = Self::PARAMS
			.into_iter()
			.filter_map(|name| {
				request
					.get_param(name)
					.map(|value| (name, SmolStr::new(value)))
			})
			.collect::<HashMap<_, _>>();
		// a body refused or cut short is no empty one, and an upload is longer
		// than a server lets most routes hold
		let body = match request.body.into_bytes_within(Self::MAX_BODY).await {
			Ok(body) => body,
			Err(err) => return Response::from(err),
		};
		let form = serde_urlencoded::from_bytes::<Vec<(String, String)>>(&body)
			.unwrap_or_default()
			.into_iter()
			.collect::<HashMap<_, _>>();
		let body_json =
			Value::parse_json(core::str::from_utf8(&body).unwrap_or("{}"))
				.unwrap_or_default();
		match path.as_str() {
			"/.well-known/oauth-protected-resource" => {
				json(value!({ "authorization_servers": [(issuer.as_str())] }))
			}
			"/.well-known/oauth-authorization-server" => json(value!({
				"prompt_values_supported": (state
					.lock()
					.unwrap()
					.makes
					.iter()
					.map(|_| Value::from(AuthorizationServer::CREATE))
					.collect::<Vec<_>>()),
				"issuer": (issuer.as_str()),
				"authorization_endpoint": (format!("{issuer}/oauth/authorize")),
				"token_endpoint": (format!("{issuer}/oauth/token")),
				"revocation_endpoint": (format!("{issuer}/oauth/revoke")),
				"response_modes_supported": ["query", "fragment", "form_post"],
				"pushed_authorization_request_endpoint": (format!("{issuer}/oauth/par")),
				"require_pushed_authorization_requests": true,
				"dpop_signing_alg_values_supported": ["ES256"],
			})),
			"/oauth/par" => Self::par(&state, &headers, &full_url, &form),
			"/oauth/authorize" => Self::authorize(&state, &headers, &query),
			"/oauth/token" => Self::token(&state, &headers, &full_url, &form),
			"/oauth/revoke" => Self::revoke(&state, &headers, &full_url, &form),
			"/xrpc/com.atproto.identity.resolveHandle" => {
				let state = state.lock().unwrap();
				match state.accounts.iter().find(|(_, account)| {
					account.handle.as_ref() == query.get("handle")
				}) {
					Some((did, account)) if account.handle.is_some() => {
						json(value!({ "did": (did.as_str()) }))
					}
					_ => bad_request("HandleNotFound", "no such handle"),
				}
			}
			path if path.starts_with("/did:") => {
				Self::did_document(&state, &path[1..])
			}
			"/xrpc/com.atproto.server.describeServer" => {
				let mut state = state.lock().unwrap();
				state.seen.descriptions += 1;
				let mut described = value!({ "did": "did:web:localhost" });
				if let Some((limit, true)) = state.blob_limit {
					described.insert("blobUploadLimit", limit).unwrap();
				}
				json(described)
			}
			"/xrpc/com.atproto.repo.uploadBlob" => {
				let limit = {
					let mut state = state.lock().unwrap();
					state.seen.uploads.push(body.len());
					if core::mem::take(&mut state.lapse_upload) {
						state.access.clear();
					}
					state.blob_limit
				};
				let did = match Self::authenticate(
					&state, &headers, &method, &full_url, false,
				) {
					Ok(grant) => grant.account,
					Err(refused) => return refused,
				};
				let mime = headers
					.first_raw("content-type")
					.map(MediaType::from_content_type)
					.unwrap_or(MediaType::Bytes);
				if limit.is_some_and(|(limit, _)| body.len() as u64 > limit) {
					return bad_request("BlobTooLarge", "this file is too big");
				}
				let bytes = Self::altered(&state, Bytes::from(body.to_vec()));
				let blob = BlobRef::of(&bytes, mime);
				if let Some(account) =
					state.lock().unwrap().accounts.get_mut(&did)
				{
					account.pool.insert(
						blob.cid.clone(),
						(bytes, blob.mime_type.clone()),
					);
				}
				json(value!({ "blob": (Value::from_serde(&blob).unwrap()) }))
			}
			"/xrpc/com.atproto.space.authorizeSpaceSync" => {
				Self::authorize_sync(&state, &body_json).await
			}
			"/xrpc/com.atproto.server.getServiceAuth" => {
				let did = match Self::authenticate(
					&state, &headers, &method, &full_url, false,
				) {
					Ok(grant) => grant.account,
					Err(refused) => return refused,
				};
				let (Some(aud), Some(lxm)) = (
					query.get("aud"),
					query.get("lxm").and_then(|lxm| Nsid::parse(lxm).ok()),
				) else {
					return bad_request(
						"InvalidRequest",
						"names no aud and lxm",
					);
				};
				let token = ServiceAuth::new(
					did.clone(),
					aud.clone(),
					lxm,
					Timestamp::now(),
				)
				.sign(&state.lock().unwrap().accounts[&did].signing)
				.unwrap();
				json(value!({ "token": (token) }))
			}
			path if path.starts_with("/xrpc/")
				&& headers.first_raw(XrpcPds::PROXY_HEADER).is_some() =>
			{
				let grant = match Self::authenticate(
					&state, &headers, &method, &full_url, false,
				) {
					Ok(grant) => grant,
					Err(refused) => return refused,
				};
				Self::proxy(
					&state,
					&grant,
					&headers,
					http_method,
					path,
					&query_string,
					body.to_vec(),
				)
				.await
			}
			path if path.starts_with("/xrpc/org.atgrp.") => {
				let grant = match Self::authenticate(
					&state, &headers, &method, &full_url, false,
				) {
					Ok(grant) => grant,
					Err(refused) => return refused,
				};
				let method = path.trim_start_matches("/xrpc/");
				if let Err(refused) =
					Self::granted_method(&grant, method, MockPds::GROUP_SERVICE)
				{
					return refused;
				}
				Self::group_call(
					&state,
					&grant.account,
					grant.member.as_ref(),
					method,
					&body_json,
				)
				.await
			}
			path if path.starts_with("/xrpc/") => {
				let call = Call {
					xrpc: path.trim_start_matches("/xrpc/").to_string(),
					headers,
					query,
					body: body_json,
				};
				Self::resource(&state, &method, &full_url, call).await
			}
			_ => Response::from_status(StatusCode::NOT_FOUND),
		}
	}

	/// Whether `scope`, its sets written out, grants a call of `method` at
	/// the service `aud`.
	pub(super) fn grants_method(scope: &str, method: &str, aud: &str) -> bool {
		scope
			.split(' ')
			.filter(|scope| {
				scope
					.strip_prefix("rpc:")
					.and_then(|scope| scope.split('?').next())
					.is_some_and(|held| held == "*" || held == method)
			})
			.any(|scope| AtprotoOAuth::grants_rpc(scope, aud))
	}

	/// Refuse a call of `method` at `aud` its session was granted no scope
	/// for, a legacy session holding every one.
	fn granted_method(
		grant: &Grant,
		method: &str,
		aud: &str,
	) -> core::result::Result<(), Response> {
		match grant.scope.is_empty()
			|| Self::grants_method(
				&PermissionSet::expand(&grant.scope),
				method,
				aud,
			) {
			true => Ok(()),
			false => Err(refuse(
				StatusCode::FORBIDDEN,
				"ScopeMissing",
				&format!("the session was granted no `rpc:{method}`"),
			)),
		}
	}

	/// Forward the session's call of `path` to the service its `atproto-proxy`
	/// header names, presenting a service auth token the account's key
	/// signs for that service and method, and answer what the service does.
	async fn proxy(
		state: &Arc<Mutex<Self>>,
		grant: &Grant,
		headers: &HeaderMap,
		method: HttpMethod,
		path: &str,
		query_string: &str,
		body: Vec<u8>,
	) -> Response {
		let aud = headers.first_raw(XrpcPds::PROXY_HEADER).unwrap_or_default();
		let lxm = path.trim_start_matches("/xrpc/");
		let did = &grant.account;
		if let Err(refused) = Self::granted_method(grant, lxm, aud) {
			return refused;
		}
		// the mock hosts its groups itself
		if aud == MockPds::GROUP_SERVICE {
			let body =
				Value::parse_json(core::str::from_utf8(&body).unwrap_or("{}"))
					.unwrap_or_default();
			return Self::group_call(state, did, None, lxm, &body).await;
		}
		let (Some(endpoint), Ok(lxm)) = (
			state.lock().unwrap().services.get(aud).cloned(),
			Nsid::parse(lxm),
		) else {
			return bad_request(
				"InvalidRequest",
				"the proxied service names no endpoint",
			);
		};
		let token = ServiceAuth::new(did.clone(), aud, lxm, Timestamp::now())
			.sign(&state.lock().unwrap().accounts[did].signing)
			.unwrap();
		let url = match query_string.is_empty() {
			true => format!("{endpoint}{path}"),
			false => format!("{endpoint}{path}?{query_string}"),
		};
		let mut request = Request::new(method, url.as_str()).with_header_raw(
			"authorization",
			&format!("{} {token}", ServiceAuth::SCHEME),
		);
		if let Some(content_type) = headers.first_raw("content-type") {
			request = request
				.with_header_raw("content-type", content_type)
				.with_body(body);
		}
		match request.send().await {
			Ok(response) => response,
			Err(err) => refuse(
				StatusCode::BAD_GATEWAY,
				"UpstreamFailure",
				&err.to_string(),
			),
		}
	}

	/// An account's did document: its handle, its two keys and the mock as
	/// its PDS.
	fn did_document(state: &Arc<Mutex<Self>>, did: &str) -> Response {
		let state = state.lock().unwrap();
		let Some((did, account)) = Did::parse(did).ok().and_then(|did| {
			state.accounts.get(&did).map(|account| (did, account))
		}) else {
			return Response::from_status(StatusCode::NOT_FOUND);
		};
		json(value!({
			"id": (did.as_str()),
			"alsoKnownAs": (account
				.handle
				.iter()
				.map(|handle| Value::from(format!("at://{handle}")))
				.collect::<Vec<_>>()),
			"verificationMethod": [
				{
					"id": (format!("{did}#atproto")),
					"type": "Multikey",
					"controller": (did.as_str()),
					"publicKeyMultibase": (DidKey::of(&account.signing).multibase()),
				},
				{
					"id": (format!("{did}#atproto_kem")),
					"type": "Multikey",
					"controller": (did.as_str()),
					"publicKeyMultibase": (DidKey::new(account.kem.public_key()).multibase()),
				},
			],
			"service": [{
				"id": "#atproto_pds",
				"type": "AtprotoPersonalDataServer",
				"serviceEndpoint": (state.url.as_str()),
			}],
		}))
	}

	/// Check a DPoP proof for `method` and `url`: its signature against its
	/// own key, its nonce the current one, answering the key's thumbprint.
	fn proof(
		state: &Arc<Mutex<Self>>,
		headers: &HeaderMap,
		method: &str,
		url: &str,
		access_token: Option<&str>,
	) -> core::result::Result<SmolStr, Response> {
		let nonce = state.lock().unwrap().nonce(url);
		let use_nonce = |state: &Arc<Mutex<Self>>| {
			state.lock().unwrap().seen.nonce_refusals += 1;
			refuse(
				StatusCode::BAD_REQUEST,
				DpopNonce::USE_NONCE,
				"a fresh nonce is required",
			)
			.with_header(DpopNonce::HEADER, &nonce)
		};
		let Some(proof) = headers.first_raw("dpop") else {
			return Err(bad_request("invalid_dpop_proof", "no DPoP proof"));
		};
		let header = proof
			.split('.')
			.next()
			.and_then(|part| {
				base64::engine::general_purpose::URL_SAFE_NO_PAD
					.decode(part)
					.ok()
			})
			.and_then(|bytes| {
				Value::parse_json(core::str::from_utf8(&bytes).ok()?).ok()
			})
			.unwrap_or_default();
		let jwk = header["jwk"].clone();
		let Ok((_, claims)) = Es256Key::verify_jwt(&jwk, proof) else {
			return Err(bad_request(
				"invalid_dpop_proof",
				"the proof does not verify",
			));
		};
		if claims["htm"].as_str().unwrap_or_default() != method
			|| claims["htu"].as_str().unwrap_or_default() != url
		{
			return Err(bad_request(
				"invalid_dpop_proof",
				"the proof names another request",
			));
		}
		if claims["nonce"].as_str().ok() != Some(nonce.as_str()) {
			return Err(use_nonce(state));
		}
		if let Some(token) = access_token {
			let ath = Es256Key::encode(&sha2::Sha256::digest(token.as_bytes()));
			if claims["ath"].as_str().ok() != Some(ath.as_str()) {
				return Err(bad_request(
					"invalid_dpop_proof",
					"the proof names another token",
				));
			}
		}
		Ok(Es256Key::thumbprint_of(&jwk))
	}

	/// Authenticate a session call, answering its account: a DPoP-bound
	/// access token, or a legacy bearer session, which reaches the public
	/// repo and never a space.
	fn authenticate(
		state: &Arc<Mutex<Self>>,
		headers: &HeaderMap,
		method: &str,
		url: &str,
		space_call: bool,
	) -> core::result::Result<Grant, Response> {
		let authorization =
			headers.first_raw("authorization").unwrap_or_default();
		if let Some(token) = authorization.strip_prefix("Bearer ") {
			return match (token == MockPds::LEGACY_TOKEN, space_call) {
				(true, false) => Ok(Grant {
					account: state.lock().unwrap().primary.clone(),
					member: None,
					jkt: default(),
					scope: default(),
				}),
				(true, true) => Err(unauthorized(
					"InvalidToken",
					"Bad token scope: an app password session cannot reach a space",
				)),
				_ => Err(unauthorized("InvalidToken", "unknown token")),
			};
		}
		let Some(token) = authorization.strip_prefix("DPoP ") else {
			return Err(unauthorized(
				"AuthenticationRequired",
				"no credential",
			));
		};
		let jkt = Self::proof(state, headers, method, url, Some(token))
			.map_err(|refused| {
				// a resource server answers a nonce refusal 401
				match refused.status() == StatusCode::BAD_REQUEST
					&& refused.headers().first_raw(DpopNonce::HEADER).is_some()
				{
					true => {
						let nonce = state.lock().unwrap().nonce(url);
						unauthorized(
							DpopNonce::USE_NONCE,
							"a fresh nonce is required",
						)
						.with_header(DpopNonce::HEADER, &nonce)
						.with_header(
							"www-authenticate",
							"DPoP error=\"use_dpop_nonce\"",
						)
					}
					false => refused,
				}
			})?;
		match state.lock().unwrap().access.get(token) {
			Some(grant) if grant.jkt == jkt => Ok(grant.clone()),
			Some(_) => {
				Err(unauthorized("invalid_token", "bound to another key"))
			}
			None => Err(unauthorized("invalid_token", "the token has expired")
				.with_header(
					"www-authenticate",
					"DPoP error=\"invalid_token\"",
				)),
		}
	}

	/// Check a space credential presented to `audience` for `space`: its
	/// binding signature, its issuer the authority, its signature by the
	/// authority's key, and that it has neither lapsed nor been revoked.
	fn credential(
		state: &Arc<Mutex<Self>>,
		headers: &HeaderMap,
		space: &SpaceRef,
		audience: &Did,
	) -> core::result::Result<(), Response> {
		let invalid =
			|message: &str| unauthorized("InvalidCredential", message);
		let authorization =
			headers.first_raw("authorization").unwrap_or_default();
		let Some((_, jwt)) = authorization.split_once(' ') else {
			return Err(invalid("no credential"));
		};
		let token = SpaceToken::parse(SpaceTokenKind::Credential, jwt.trim())
			.map_err(|err| invalid(&err.to_string()))?;
		let bound = token.bound().map_err(|err| invalid(&err.to_string()))?;
		CredentialSignature::verify(headers, &bound)
			.map_err(|err| invalid(&err.to_string()))?;
		if headers.first_raw(CredentialSignature::AUDIENCE)
			!= Some(audience.as_str())
		{
			return Err(invalid(
				"the credential is presented to another audience",
			));
		}
		let state = state.lock().unwrap();
		if token.iss().ok().as_ref() != Some(&space.authority) {
			return Err(invalid("the credential is not the space authority's"));
		}
		let Some(authority) = state.accounts.get(&space.authority) else {
			return Err(invalid(
				"the mock does not host the space's authority",
			));
		};
		token
			.verify(
				&authority.signing.public_jwk(),
				space,
				None,
				Timestamp::now(),
			)
			.map_err(|err| invalid(&err.to_string()))?;
		if state.host.revoked.contains(token.jti()) {
			return Err(invalid("the credential was revoked"));
		}
		match state.host.credentials.get(token.jti()) {
			Some(issued) if !issued.expired => Ok(()),
			Some(_) => Err(unauthorized(
				"ExpiredCredential",
				"the credential has expired",
			)),
			None => Err(invalid("the credential was never issued here")),
		}
	}

	/// Check the client: a localhost public client, a hosted one whose
	/// metadata is published and says it has no key, or a confidential one
	/// whose assertion verifies against its published key.
	fn client(
		state: &Arc<Mutex<Self>>,
		form: &HashMap<String, String>,
	) -> core::result::Result<SmolStr, Response> {
		let client_id = form.get("client_id").cloned().unwrap_or_default();
		if client_id.starts_with(OAuthPublic::ORIGIN) {
			return Ok(client_id.into());
		}
		if let Some(metadata) =
			state.lock().unwrap().public_clients.get(client_id.as_str())
		{
			return match metadata["token_endpoint_auth_method"].as_str() {
				Ok("none") => Ok(client_id.into()),
				_ => Err(bad_request(
					"invalid_client",
					"a public client's metadata names no authentication",
				)),
			};
		}
		let jwk = state
			.lock()
			.unwrap()
			.clients
			.get(client_id.as_str())
			.cloned();
		let (Some(jwk), Some(assertion)) = (jwk, form.get("client_assertion"))
		else {
			return Err(bad_request("invalid_client", "unknown client"));
		};
		let url = state.lock().unwrap().issuer.clone();
		match Es256Key::verify_jwt(&jwk, assertion) {
			Ok((_, claims))
				if claims["iss"].as_str().ok() == Some(client_id.as_str())
					&& claims["aud"].as_str().ok() == Some(url.as_str()) =>
			{
				state.lock().unwrap().seen.assertions += 1;
				Ok(client_id.into())
			}
			_ => Err(bad_request(
				"invalid_client",
				"the client assertion does not verify",
			)),
		}
	}

	fn par(
		state: &Arc<Mutex<Self>>,
		headers: &HeaderMap,
		url: &str,
		form: &HashMap<String, String>,
	) -> Response {
		let jkt = match Self::proof(state, headers, "POST", url, None) {
			Ok(jkt) => jkt,
			Err(refused) => return refused,
		};
		let client_id = match Self::client(state, form) {
			Ok(client_id) => client_id,
			Err(refused) => return refused,
		};
		let field = |name: &str| {
			SmolStr::new(form.get(name).cloned().unwrap_or_default())
		};
		if field("code_challenge_method") != "S256" || field("state").is_empty()
		{
			return bad_request(
				"invalid_request",
				"PKCE with S256 and a state are required",
			);
		}
		let mut state = state.lock().unwrap();
		// a hosted client asks for no more than its metadata says it may, and
		// is answered nowhere else
		if let Some(metadata) = state.public_clients.get(&client_id) {
			let listed = |name: &str| {
				metadata[name].as_str().unwrap_or_default().to_string()
			};
			if field("scope").split(' ').any(|scope| {
				!listed("scope").split(' ').any(|listed| listed == scope)
			}) {
				return bad_request(
					"invalid_scope",
					"the client's metadata names no such scope",
				);
			}
			if metadata["redirect_uris"][0].as_str().ok()
				!= Some(field("redirect_uri").as_str())
			{
				return bad_request(
					"invalid_request",
					"the client's metadata names another redirect",
				);
			}
		}
		let hint = field("login_hint");
		let account = match field("prompt") == AuthorizationServer::CREATE {
			true => match state.makes.take() {
				Some(made) => made,
				None => {
					return bad_request(
						"invalid_request",
						"the server makes no account",
					);
				}
			},
			false => state
				.accounts
				.iter()
				.find(|(did, account)| {
					did.as_str() == hint
						|| account.handle.as_ref() == Some(&hint)
				})
				.map(|(did, _)| did.clone())
				.unwrap_or_else(|| state.primary.clone()),
		};
		let member = state.approver(&account);
		state.seen.scopes.push(field("scope"));
		state.issued += 1;
		let request_uri = SmolStr::new(format!(
			"urn:ietf:params:oauth:request_uri:{}",
			state.issued
		));
		state.pushed.insert(request_uri.clone(), Pushed {
			client_id,
			redirect_uri: field("redirect_uri"),
			challenge: field("code_challenge"),
			state: field("state"),
			scope: field("scope"),
			jkt,
			account,
			member,
			fragment: field("response_mode") == "fragment",
		});
		let nonce = state.nonce(url);
		json(
			value!({ "request_uri": (request_uri.as_str()), "expires_in": 60 }),
		)
		.with_header(DpopNonce::HEADER, &nonce)
	}

	/// The person's consent: a browser is answered a page with a link for
	/// each answer they have, any other caller the approval's redirect as
	/// its url.
	fn authorize(
		state: &Arc<Mutex<Self>>,
		headers: &HeaderMap,
		query: &HashMap<&str, SmolStr>,
	) -> Response {
		let mut state = state.lock().unwrap();
		let Some(pushed) = query
			.get("request_uri")
			.and_then(|uri| state.pushed.remove(uri))
		else {
			return bad_request("invalid_request", "unknown request_uri");
		};
		if query.get("client_id") != Some(&pushed.client_id) {
			return bad_request("invalid_request", "another client's request");
		}
		state.issued += 1;
		let code = SmolStr::new(format!("code-{}", state.issued));
		let approved = pushed.redirect(&state.issuer, ("code", &code));
		let denied = pushed.redirect(&state.issuer, ("error", "access_denied"));
		let account = pushed.account.clone();
		state.codes.insert(code, pushed);
		let is_browser = headers
			.first_raw("accept")
			.is_some_and(|accept| accept.contains("text/html"));
		if !is_browser {
			return Response::ok_text(approved);
		}
		let attribute = |url: String| url.replace('&', "&amp;");
		Response::ok_text(format!(
			"<!DOCTYPE html><html><body><p>Sign in as {account}</p>\
			 <a href=\"{}\">Approve</a> <a href=\"{}\">Deny</a></body></html>",
			attribute(approved),
			attribute(denied),
		))
		.with_content_type(MediaType::Html)
	}

	/// End the session a client's token is of.
	fn revoke(
		state: &Arc<Mutex<Self>>,
		headers: &HeaderMap,
		url: &str,
		form: &HashMap<String, String>,
	) -> Response {
		if let Err(refused) = Self::proof(state, headers, "POST", url, None)
			.and_then(|_| Self::client(state, form))
		{
			return refused;
		}
		let token = form.get("token").cloned().unwrap_or_default();
		let mut state = state.lock().unwrap();
		if let Some(grant) = state.refresh.remove(token.as_str()) {
			state.access.retain(|_, held| held.jkt != grant.jkt);
			state.seen.revocations += 1;
		}
		json(value!({}))
	}

	fn token(
		state: &Arc<Mutex<Self>>,
		headers: &HeaderMap,
		url: &str,
		form: &HashMap<String, String>,
	) -> Response {
		let jkt = match Self::proof(state, headers, "POST", url, None) {
			Ok(jkt) => jkt,
			Err(refused) => return refused,
		};
		if let Err(refused) = Self::client(state, form) {
			return refused;
		}
		let field = |name: &str| form.get(name).cloned().unwrap_or_default();
		let mut state = state.lock().unwrap();
		let (account, member, scope) = match field("grant_type").as_str() {
			"authorization_code" => {
				let Some(pushed) = state.codes.remove(field("code").as_str())
				else {
					return bad_request("invalid_grant", "unknown code");
				};
				let challenge = Es256Key::encode(&sha2::Sha256::digest(
					field("code_verifier").as_bytes(),
				));
				if challenge != pushed.challenge
					|| field("redirect_uri") != pushed.redirect_uri
					|| jkt != pushed.jkt
				{
					return bad_request(
						"invalid_grant",
						"PKCE, the redirect or the DPoP key differs",
					);
				}
				(pushed.account, pushed.member, pushed.scope)
			}
			"refresh_token" => {
				// single use: redeeming spends it
				match state.refresh.remove(field("refresh_token").as_str()) {
					Some(grant) if grant.jkt == jkt => {
						state.seen.refreshes += 1;
						(grant.account, grant.member, grant.scope)
					}
					_ => {
						return bad_request(
							"invalid_grant",
							"the refresh token is spent",
						);
					}
				}
			}
			_ => return bad_request("unsupported_grant_type", "unknown grant"),
		};
		state.issued += 1;
		let access = SmolStr::new(format!("access-{}", state.issued));
		let refresh = SmolStr::new(format!("refresh-{}", state.issued));
		let grant = Grant {
			account: account.clone(),
			member,
			jkt,
			scope: scope.clone(),
		};
		state.access.insert(access.clone(), grant.clone());
		state.refresh.insert(refresh.clone(), grant);
		let nonce = state.nonce(url);
		json(value!({
			"access_token": (access.as_str()),
			"token_type": "DPoP",
			"expires_in": 3600,
			"refresh_token": (refresh.as_str()),
			"scope": (scope.as_str()),
			"sub": (account.as_str()),
		}))
		.with_header(DpopNonce::HEADER, &nonce)
	}

	/// The root of `did`'s account, `None` where the mock hosts none.
	pub(super) fn hosted(state: &Arc<Mutex<Self>>, did: &Did) -> Option<Pds> {
		Self::root(state, did).ok()
	}

	/// The account `did`'s root.
	fn root(
		state: &Arc<Mutex<Self>>,
		did: &Did,
	) -> core::result::Result<Pds, Response> {
		state
			.lock()
			.unwrap()
			.accounts
			.get(did)
			.map(|account| Pds::new(account.repo.clone()))
			.ok_or_else(|| {
				bad_request("RepoNotFound", "the mock hosts no such account")
			})
	}

	/// A resource call: authenticated as a session or a credential, then
	/// dispatched on the repo it names.
	async fn resource(
		state: &Arc<Mutex<Self>>,
		method: &str,
		url: &str,
		call: Call,
	) -> Response {
		let space_call = call.is_space();
		let public_read = matches!(
			call.xrpc.as_str(),
			"com.atproto.repo.getRecord"
				| "com.atproto.repo.listRecords"
				| "com.atproto.sync.getBlob"
				| "com.atproto.sync.listBlobs"
		);
		let space = match call.space() {
			Ok(space) => space,
			Err(err) => return bad_request("InvalidRequest", &err.to_string()),
		};
		let presented = call
			.headers
			.first_raw("authorization")
			.unwrap_or_default()
			.to_ascii_lowercase()
			.starts_with(&CredentialSignature::SCHEME.to_ascii_lowercase());
		let caller = match (presented, &space) {
			(true, Some(space)) => {
				// a host call is presented to the authority, a repo call to
				// the repo's owner
				let audience = match call.xrpc.as_str() {
					"com.atproto.space.listWriters" => space.authority.clone(),
					_ => {
						match call.text("repo").map(|repo| Did::parse(&repo)) {
							Ok(Ok(repo)) => repo,
							_ => {
								return bad_request(
									"InvalidRequest",
									"`repo` is required",
								);
							}
						}
					}
				};
				if let Err(refused) =
					Self::credential(state, &call.headers, space, &audience)
				{
					return refused;
				}
				Caller::Credential
			}
			(true, None) => {
				return bad_request(
					"InvalidRequest",
					"a credential names its space",
				);
			}
			(false, _) if public_read => {
				Caller::Session(state.lock().unwrap().primary.clone())
			}
			(false, _) => match Self::authenticate(
				state,
				&call.headers,
				method,
				url,
				space_call,
			) {
				Ok(grant) => {
					if space_call
						&& let Err(refused) = SpaceScope::check(
							&PermissionSet::expand(&grant.scope),
							&grant.account,
							space.as_ref(),
							&call,
						) {
						return refused;
					}
					if let Err(refused) = Self::granted(&grant, &call) {
						return refused;
					}
					match Self::check_roles(
						state,
						&grant,
						space.as_ref(),
						&call,
					)
					.await
					{
						Ok(None) => Caller::Session(grant.account),
						Ok(Some(refused)) => return refused,
						Err(err) => return emulator_error(err),
					}
				}
				Err(refused) => return refused,
			},
		};
		let authority = space.as_ref().map(|space| space.authority.clone());
		let answered = Self::dispatch(state, &caller, space, &call).await;
		let settled = match authority {
			Some(authority) => Self::settle(state, &authority).await,
			None => OK,
		};
		match answered.and_then(|response| settled.map(|()| response)) {
			Ok(response) => response,
			Err(err) => emulator_error(err),
		}
	}

	/// Refuse a write to the public repo its session was granted no scope
	/// for, a legacy session holding every one.
	fn granted(
		grant: &Grant,
		call: &Call,
	) -> core::result::Result<(), Response> {
		if grant.scope.is_empty() {
			return Ok(());
		}
		let refused = call
			.public_collections()
			.into_iter()
			.find(|collection| !grant.writes(collection));
		match refused {
			Some(collection) => Err(refuse(
				StatusCode::FORBIDDEN,
				"ScopeMissingError",
				&format!("the session was granted no `repo:{collection}`"),
			)),
			None => Ok(()),
		}
	}

	/// The repo a call names: the public one, the caller's own in a space,
	/// or under a credential any member's.
	fn scope(
		state: &Arc<Mutex<Self>>,
		caller: &Caller,
		space: Option<&SpaceRef>,
		call: &Call,
	) -> core::result::Result<(Did, Pds), Response> {
		let repo = call.text("repo").ok().map(|repo| Did::parse(&repo));
		let (did, space) = match (caller, space) {
			(Caller::Session(did), None) => {
				return Ok((did.clone(), Self::root(state, did)?));
			}
			(Caller::Session(did), Some(space)) => match repo {
				Some(Ok(repo)) if &repo != did && !call.is_managing() => {
					return Err(refuse(
						StatusCode::FORBIDDEN,
						"Forbidden",
						"repo must be the caller's own",
					));
				}
				_ => (did.clone(), space),
			},
			(Caller::Credential, Some(space)) => match repo {
				Some(Ok(repo)) => (repo, space),
				_ => (space.authority.clone(), space),
			},
			(Caller::Credential, None) => {
				return Err(bad_request(
					"InvalidRequest",
					"a credential names its space",
				));
			}
		};
		Self::root(state, &did)?
			.space(space.clone())
			.map(|pds| (did, pds))
			.map_err(|err| bad_request("InvalidRequest", &err.to_string()))
	}

	/// The longest body read.
	const MAX_BODY: usize = 64 * 1024 * 1024;

	/// `bytes` as they pass, their first flipped under
	/// [`MockPds::alter_blobs`].
	fn altered(state: &Arc<Mutex<Self>>, bytes: Bytes) -> Bytes {
		if !state.lock().unwrap().alter_blobs || bytes.is_empty() {
			return bytes;
		}
		let mut bytes = bytes.to_vec();
		bytes[0] ^= 0xff;
		bytes.into()
	}

	/// Copy every pooled blob `record` references into the scope it is
	/// written to, as a reference makes an upload the repo's, refusing a
	/// reference naming another type than the upload was stored under.
	async fn take_blobs(
		state: &Arc<Mutex<Self>>,
		did: &Did,
		pds: &Pds,
		record: &AtprotoValue,
	) -> Result<Option<Response>> {
		for blob in record.blob_refs() {
			let pooled = state
				.lock()
				.unwrap()
				.accounts
				.get(did)
				.and_then(|account| account.pool.get(&blob.cid).cloned());
			if let Some((bytes, mime)) = pooled {
				if mime != blob.mime_type {
					return Ok(Some(bad_request(
						"InvalidMimeType",
						&format!(
							"Referenced Mimetype does not match stored blob. \
							 Expected: {mime}, Got: {}",
							blob.mime_type
						),
					)));
				}
				pds.upload_blob(bytes, mime).await?;
			}
		}
		Ok(None)
	}

	/// The MAC headers answering `call`'s `Accept-Signature` for `profile`
	/// over `header`, keyed by `author`'s KEM key: required of a
	/// credential, optional for an account reading its own repo.
	fn mac(
		state: &Arc<Mutex<Self>>,
		caller: &Caller,
		call: &Call,
		author: &Did,
		profile: MacProfile,
		header: impl FnOnce() -> Result<String>,
	) -> Result<core::result::Result<Vec<(&'static str, String)>, Response>> {
		let request = match call.headers.first_raw("accept-signature") {
			Some(field) => SpaceMac::parse_request(field, profile)?,
			None => None,
		};
		let Some(request) = request else {
			return match caller {
				Caller::Credential => {
					state.lock().unwrap().seen.unmacd += 1;
					Ok(Err(bad_request(
						InvalidSpaceMac::NAME,
						"a credential's read asks for a MAC",
					)))
				}
				Caller::Session(_) => Ok(Ok(Vec::new())),
			};
		};
		let Some(kem) = state
			.lock()
			.unwrap()
			.accounts
			.get(author)
			.map(|account| account.kem.clone())
		else {
			bevybail!("RepoNotFound: the mock hosts no {author}");
		};
		let secret = SpaceKem::decapsulate(&kem, &request.key_share);
		Ok(Ok(SpaceMac::respond(
			profile,
			header()?,
			&request,
			&secret,
		)?))
	}

	async fn dispatch(
		state: &Arc<Mutex<Self>>,
		caller: &Caller,
		space: Option<SpaceRef>,
		call: &Call,
	) -> Result<Response> {
		let (did, pds) = match Self::scope(state, caller, space.as_ref(), call)
		{
			Ok(scope) => scope,
			Err(refused) => return Ok(refused),
		};
		let collection = || Nsid::parse(&call.text("collection")?);
		let rkey = || Rkey::parse(&call.text("rkey")?);
		let record = || -> Result<Rkeyed<AtprotoValue>> {
			Rkeyed::new(
				rkey()?,
				AtprotoValue::from_wire(call.body["record"].clone())?,
			)
			.xok()
		};
		let written = |written: StrongRef| {
			json(
				value!({ "uri": (written.uri.to_string()), "cid": (written.cid.as_str()) }),
			)
		};
		let credential = matches!(caller, Caller::Credential);
		let writes = [
			"com.atproto.space.putRecord",
			"com.atproto.space.createRecord",
			"com.atproto.space.deleteRecord",
			"com.atproto.space.applyWrites",
			"com.atproto.space.clearRecords",
		];
		if credential && writes.contains(&call.xrpc.as_str()) {
			return Ok(unauthorized("InvalidToken", "a credential only reads"));
		}
		// an account's own PDS lets it take back what it wrote anywhere
		let takes_back = call.xrpc.ends_with("deleteRecord")
			|| call.xrpc.ends_with("clearRecords");
		if let Some(space) = &space
			&& writes.contains(&call.xrpc.as_str())
			&& !takes_back
			&& let Some(refused) =
				Self::check_member_write(state, space, &did).await?
		{
			return Ok(refused);
		}
		let response = match call.xrpc.as_str() {
			"com.atproto.repo.getRecord" => {
				match pds.get_record(&collection()?, &rkey()?).await? {
					Some(entry) => json(Value::from_serde(&entry)?),
					None => bad_request("RecordNotFound", "no record"),
				}
			}
			"com.atproto.space.getRecord" => {
				match pds.get_record(&collection()?, &rkey()?).await? {
					Some(entry) => {
						match Self::mac(
							state,
							caller,
							call,
							&did,
							MacProfile::Record,
							|| SpaceMac::record_header(&entry.uri, &entry.cid),
						)? {
							Ok(headers) => with_headers(
								json(Value::from_serde(&entry)?),
								headers,
							),
							Err(refused) => refused,
						}
					}
					None => bad_request("RecordNotFound", "no record"),
				}
			}
			"com.atproto.repo.putRecord" => {
				let record = record()?;
				if let Some(refused) =
					Self::take_blobs(state, &did, &pds, &record).await?
				{
					return Ok(refused);
				}
				let precondition = match call.body.get("swapRecord") {
					None => Precondition::Any,
					Some(Value::Null) => Precondition::Absent,
					Some(cid) => {
						Precondition::Matches(Cid::parse(cid.as_str()?)?)
					}
				};
				match pds
					.put_record_if(&collection()?, record, precondition)
					.await
				{
					Ok(done) => written(done),
					Err(err) if RecordConflict::of(&err).is_some() => {
						bad_request("InvalidSwap", &err.to_string())
					}
					Err(err) => return Err(err),
				}
			}
			"com.atproto.space.putRecord"
			| "com.atproto.space.createRecord" => {
				let record = record()?;
				if let Some(refused) =
					Self::take_blobs(state, &did, &pds, &record).await?
				{
					return Ok(refused);
				}
				let precondition = match call.xrpc.ends_with("createRecord") {
					true => Precondition::Absent,
					false => Precondition::Any,
				};
				written(
					pds.put_record_if(&collection()?, record, precondition)
						.await?,
				)
			}
			"com.atproto.repo.deleteRecord"
			| "com.atproto.space.deleteRecord" => {
				pds.delete_record(&collection()?, &rkey()?).await?;
				json(value!({}))
			}
			"com.atproto.repo.listRecords" => {
				let mut records = pds.list_records(&collection()?).await?;
				if call.query.get("reverse").map(SmolStr::as_str)
					!= Some("true")
				{
					records.reverse();
				}
				json(value!({ "records": (Value::from_serde(&records)?) }))
			}
			"com.atproto.space.listRecords" => {
				Self::list_space_records(&pds, call).await?
			}
			"com.atproto.sync.getBlob" | "com.atproto.space.getBlob" => {
				match pds.get_blob(&Cid::parse(&call.text("cid")?)?).await? {
					Some(bytes) => {
						Response::ok().with_body(Self::altered(state, bytes))
					}
					None => bad_request("BlobNotFound", "no blob"),
				}
			}
			"com.atproto.sync.listBlobs" | "com.atproto.space.listBlobs" => {
				let cids = pds.list_blobs().await?;
				json(value!({ "cids": (Value::from_serde(&cids)?) }))
			}
			"com.atproto.repo.applyWrites"
			| "com.atproto.space.applyWrites" => {
				let mut writes = Vec::new();
				for write in call.body["writes"].as_list()? {
					let collection =
						Nsid::parse(write["collection"].as_str()?)?;
					let rkey = Rkey::parse(write["rkey"].as_str()?)?;
					let value = || -> Result<Rkeyed<AtprotoValue>> {
						Rkeyed::new(
							rkey.clone(),
							AtprotoValue::from_wire(write["value"].clone())?,
						)
						.xok()
					};
					let kind = write["$type"]
						.as_str()?
						.rsplit('#')
						.next()
						.unwrap_or_default();
					writes.push(match kind {
						"create" => RecordWrite::Create {
							collection,
							record: value()?,
						},
						"update" => RecordWrite::Update {
							collection,
							record: value()?,
						},
						_ => RecordWrite::Delete { collection, rkey },
					});
				}
				for write in &writes {
					if let RecordWrite::Create { record, .. }
					| RecordWrite::Update { record, .. } = write
					{
						if let Some(refused) =
							Self::take_blobs(state, &did, &pds, record).await?
						{
							return Ok(refused);
						}
					}
				}
				let results = pds
					.apply_writes(writes)
					.await?
					.into_iter()
					.map(|result| match result {
						Some(done) => {
							value!({ "uri": (done.uri.to_string()), "cid": (done.cid.as_str()) })
						}
						None => value!({}),
					})
					.collect::<Vec<_>>();
				json(value!({ "results": (Value::List(results)) }))
			}
			"com.atproto.space.clearRecords" => {
				pds.clear_records().await?;
				json(value!({}))
			}
			"com.atproto.space.createSpace" => {
				let space = SpaceRef::keyed(
					did.clone(),
					Nsid::parse(&call.text("spaceType")?)?,
					&call.text("skey")?,
				)?;
				let policy = SpacePolicy::new(AtprotoValue::from_wire(
					call.body["policy"].clone(),
				)?)?;
				let created = Self::root(state, &did)
					.map_err(|_| bevyhow!("RepoNotFound"))?
					.space(space.clone())?
					.provider()
					.create_space(policy)
					.await?;
				match created {
					true => json(value!({ "space": (space.to_string()) })),
					false => {
						bad_request("SpaceAlreadyExists", "the space exists")
					}
				}
			}
			"com.atproto.space.getSpace" => match pds.get_space().await? {
				Some(policy) => json(value!({
					"space": (call.text("space")?.as_str()),
					"policy": (policy.value().clone().into_wire()),
				})),
				None => bad_request("SpaceNotFound", "no such space"),
			},
			"com.atproto.space.updateSpace" => {
				pds.update_space(SpacePolicy::new(AtprotoValue::from_wire(
					call.body["policy"].clone(),
				)?)?)
				.await?;
				json(value!({}))
			}
			"com.atproto.space.deleteSpace" => {
				pds.delete_space().await?;
				json(value!({}))
			}
			"com.atproto.space.removeWriter" => {
				let Some(space) = &space else {
					bevybail!("a writer set names its space");
				};
				if space.authority != did {
					return Ok(bad_request(
						"NotAuthorized",
						"only the authority drops a writer",
					));
				}
				let writer = Did::parse(&call.text("repo")?)?;
				state.lock().unwrap().host.drop_writer(space, &writer);
				json(value!({}))
			}
			"com.atproto.space.listSpaces" => {
				let r#type = Nsid::parse(&call.text("spaceType")?)?;
				let mut spaces = pds.list_spaces(&r#type).await?;
				// each it wrote in, unless one authority's are asked for
				if call.text("spaceDid").is_err() {
					spaces.extend(pds.written_spaces(&r#type).await?);
				}
				let spaces = spaces
					.into_iter()
					.map(|space| value!({ "space": (space.to_string()) }))
					.collect::<Vec<_>>();
				json(value!({ "spaces": (Value::List(spaces)) }))
			}
			"com.atproto.space.getDelegationToken" => {
				let Some(space) = &space else {
					bevybail!("a delegation token names its space");
				};
				let signing =
					state.lock().unwrap().accounts[&did].signing.clone();
				let token = SpaceToken::delegation(
					&did,
					space,
					&format!("{}#atproto_pds", space.authority),
					&signing,
					Timestamp::now(),
				)?;
				json(value!({ "token": (token.jwt.as_str()) }))
			}
			"com.atproto.space.getLatestCommit" => {
				match pds.latest_commit().await? {
					Some(commit) => {
						let body = json(
							value!({ "commit": (commit.to_value().into_wire()) }),
						);
						match Self::mac(
							state,
							caller,
							call,
							&did,
							MacProfile::Commit,
							|| SpaceMac::commit_header(&commit),
						)? {
							Ok(headers) => with_headers(body, headers),
							Err(refused) => refused,
						}
					}
					None => bad_request(
						"RepoNotFound",
						"the repo has never been written",
					),
				}
			}
			"com.atproto.space.listRepoOps" => {
				let since = call
					.text("since")
					.ok()
					.map(|since| Tid::parse(&since))
					.transpose()?;
				let ops = pds.list_repo_ops(since).await?;
				let body = json(value!({
					"ops": (Value::from_serde(&ops.ops)?),
					"commit": (ops.commit.to_value().into_wire()),
				}));
				match Self::mac(
					state,
					caller,
					call,
					&did,
					MacProfile::Commit,
					|| SpaceMac::commit_header(&ops.commit),
				)? {
					Ok(headers) => with_headers(body, headers),
					Err(refused) => refused,
				}
			}
			"com.atproto.space.getRepo" => match pds.get_repo().await? {
				Some((commit, records)) => {
					let body = Response::ok()
						.with_body(RepoArchive::write(&commit, &records)?)
						.with_content_type(MediaType::Star);
					match Self::mac(
						state,
						caller,
						call,
						&did,
						MacProfile::Commit,
						|| SpaceMac::commit_header(&commit),
					)? {
						Ok(headers) => with_headers(body, headers),
						Err(refused) => refused,
					}
				}
				None => bad_request(
					"RepoNotFound",
					"the repo has never been written",
				),
			},
			"com.atproto.space.listWriters" => {
				let Some(space) = &space else {
					bevybail!("a writer listing names its space");
				};
				let repos = state
					.lock()
					.unwrap()
					.host
					.writers
					.get(space)
					.map(|writers| {
						let mut writers =
							writers.values().cloned().collect::<Vec<_>>();
						writers
							.sort_by(|left, right| left.repo.cmp(&right.repo));
						writers
							.into_iter()
							.map(|writer| {
								let mut value = writer.to_value();
								value
									.insert("$type", SpaceNotice::REPO_WRITE)
									.ok();
								value
							})
							.collect::<Vec<_>>()
					})
					.unwrap_or_default();
				json(value!({ "repos": (Value::List(repos)) }))
			}
			"com.atproto.memberspace.putMembers"
			| "com.atproto.memberspace.removeMembers"
			| "com.atproto.memberspace.listMembers"
				if !matches!(
					pds.get_space().await?.map(|policy| policy.r#type()).transpose()?,
					Some(r#type) if r#type == SpacePolicy::MEMBER
				) =>
			{
				bad_request("PolicyMismatch", "the space is no memberspace")
			}
			"com.atproto.memberspace.removeMembers" => {
				let Some(space) = &space else {
					bevybail!("a member listing names its space");
				};
				if space.authority != did {
					bad_request(
						"NotAuthorized",
						"only the authority removes members",
					)
				} else {
					pds.remove_members(
						call.body["members"].clone().into_serde()?,
					)
					.await?;
					json(value!({}))
				}
			}
			"com.atproto.memberspace.listMembers" => {
				let members = pds.list_members().await?;
				json(value!({ "members": (Value::from_serde(&members)?) }))
			}
			"com.atproto.memberspace.putMembers" => {
				let Some(space) = &space else {
					bevybail!("a member listing names its space");
				};
				if space.authority != did {
					bad_request(
						"NotAuthorized",
						"only the authority lists members",
					)
				} else {
					pds.put_members(call.body["members"].clone().into_serde()?)
						.await?;
					json(value!({}))
				}
			}
			other => bad_request("MethodNotImplemented", other),
		};
		if response.status().is_ok()
			&& let Some(space) = &space
		{
			match call.xrpc.as_str() {
				"com.atproto.space.deleteSpace" => Self::deleted(state, space),
				xrpc if writes.contains(&xrpc) => {
					Self::announce(state, space, &pds, &did).await?
				}
				_ => {}
			}
		}
		response.xok()
	}

	/// A space's `listRecords`: descending by uri, cursored by the last
	/// uri answered, every collection when none is named, values excluded
	/// when asked.
	async fn list_space_records(pds: &Pds, call: &Call) -> Result<Response> {
		let mut records = match call.text("collection") {
			Ok(collection) => pds
				.list_records(&Nsid::parse(&collection)?)
				.await?
				.into_iter()
				.map(|entry| (entry.strong_ref(), Some(entry.value)))
				.collect::<Vec<_>>(),
			Err(_) => pds
				.list_refs()
				.await?
				.into_iter()
				.map(|reference| (reference, None))
				.collect(),
		};
		records.sort_by_key(|(reference, _)| reference.uri.to_string());
		records.reverse();
		let exclude = call.query.get("excludeValues").map(SmolStr::as_str)
			== Some("true");
		let limit = call
			.query
			.get("limit")
			.and_then(|limit| limit.parse::<usize>().ok())
			.unwrap_or(50);
		let start = match call.query.get("cursor") {
			Some(cursor) => records
				.iter()
				.position(|(reference, _)| {
					reference.uri.to_string() == cursor.as_str()
				})
				.map_or(records.len(), |index| index + 1),
			None => 0,
		};
		let page = records
			.into_iter()
			.skip(start)
			.take(limit)
			.collect::<Vec<_>>();
		let cursor = (page.len() == limit)
			.then(|| {
				page.last().map(|(reference, _)| reference.uri.to_string())
			})
			.flatten();
		let mut listed = Vec::with_capacity(page.len());
		for (reference, value) in page {
			let mut record = value!({
				"collection": (reference.uri.collection().as_str()),
				"rkey": (reference.uri.rkey().as_str()),
				"cid": (reference.cid.as_str()),
			});
			if !exclude {
				let value = match value {
					Some(value) => value,
					None => pds
						.get_record(
							reference.uri.collection(),
							reference.uri.rkey(),
						)
						.await?
						.map(|entry| entry.value)
						.unwrap_or_default(),
				};
				record.insert("value", value.into_wire())?;
			}
			listed.push(record);
		}
		let mut answer = value!({ "records": (Value::List(listed)) });
		if let Some(cursor) = cursor {
			answer.insert("cursor", cursor)?;
		}
		json(answer).xok()
	}

	/// Refuse a write by `writer` into `space` its policy does not allow
	/// ([`Pds::member_access`]). A space hosted elsewhere is not checked.
	async fn check_member_write(
		state: &Arc<Mutex<Self>>,
		space: &SpaceRef,
		writer: &Did,
	) -> Result<Option<Response>> {
		if writer == &space.authority {
			return Ok(None);
		}
		let Ok(authority) = Self::root(state, &space.authority) else {
			return Ok(None);
		};
		let hosted = authority.space(space.clone())?;
		let allowed = hosted.get_space().await?.is_some()
			&& hosted.member_access(writer).await?.write;
		match allowed {
			true => Ok(None),
			false => Ok(Some(refuse(
				StatusCode::FORBIDDEN,
				"NotAuthorized",
				"the space's policy does not let this account write",
			))),
		}
	}

	/// Record `repo`'s new commit in `space`'s writer set at a new space
	/// revision, queueing the notice for a live registration, or its one
	/// `#registrationExpired` once its credential lapsed.
	async fn announce(
		state: &Arc<Mutex<Self>>,
		space: &SpaceRef,
		pds: &Pds,
		repo: &Did,
	) -> Result {
		let Some(commit) = pds.latest_commit().await? else {
			return OK;
		};
		let mut state = state.lock().unwrap();
		let host = &mut state.host;
		let prev = host.space_revs.get(space).copied();
		let space_rev = match prev {
			Some(prev) => Tid::after(prev),
			None => Tid::now(),
		};
		host.space_revs.insert(space.clone(), space_rev);
		let writer = WriterState {
			repo: repo.clone(),
			repo_rev: commit.rev,
			data: commit.data,
			space_rev: Some(space_rev),
		};
		host.writers
			.entry(space.clone())
			.or_default()
			.insert(repo.clone(), writer.clone());
		let Some(registered) = host.registrations.get(space) else {
			return OK;
		};
		let lapsed = host
			.credentials
			.get(&registered.credential)
			.is_none_or(|issued| issued.expired);
		let notice = match (lapsed, registered.lapsed) {
			(false, _) => SpaceNotice::RepoWrite {
				writer,
				prev_space_rev: prev,
			},
			(true, false) => SpaceNotice::RegistrationExpired { space_rev },
			(true, true) => return OK,
		};
		let registration = registered.registration.clone();
		if lapsed && let Some(registered) = host.registrations.get_mut(space) {
			registered.lapsed = true;
		}
		host.outbox.push((
			registration.endpoint.to_string(),
			value!({
				"space": (space.to_string()),
				"token": (registration.token.as_str()),
				"update": (notice.to_value()),
			}),
		));
		OK
	}

	/// The space is gone: one `#spaceDeleted` to its registration, and its
	/// host state with it.
	fn deleted(state: &Arc<Mutex<Self>>, space: &SpaceRef) {
		let mut state = state.lock().unwrap();
		let host = &mut state.host;
		host.writers.remove(space);
		host.space_revs.remove(space);
		if let Some(registered) = host.registrations.remove(space) {
			host.outbox.push((
				registered.registration.endpoint.to_string(),
				value!({
					"space": (space.to_string()),
					"token": (registered.registration.token.as_str()),
					"update": (SpaceNotice::SpaceDeleted.to_value()),
				}),
			));
		}
	}

	/// `authorizeSpaceSync`: a credential bound to the key asked for, once
	/// the delegation (if any) verifies, the policy admits its reader and a
	/// registration (if any) is confirmed with its syncer.
	async fn authorize_sync(
		state: &Arc<Mutex<Self>>,
		body: &Value,
	) -> Response {
		match Self::authorize_sync_inner(state, body).await {
			Ok(response) => response,
			Err(err) => bad_request("InvalidRequest", &err.to_string()),
		}
	}

	async fn authorize_sync_inner(
		state: &Arc<Mutex<Self>>,
		body: &Value,
	) -> Result<Response> {
		let space = SpaceRef::parse(body["space"].as_str()?)?;
		let bound = DidKey::parse(body["credentialKey"].as_str()?)?;
		let Ok(authority) = Self::root(state, &space.authority) else {
			return Ok(bad_request(
				"SpaceNotFound",
				"the mock hosts no such authority",
			));
		};
		let hosted = authority.space(space.clone())?;
		let Some(policy) = hosted.get_space().await? else {
			return Ok(bad_request("SpaceNotFound", "no such space"));
		};
		// the reader a delegation names, verified and spent
		let reader = match body["delegationToken"].as_str() {
			Ok(jwt) => {
				let token = SpaceToken::parse(SpaceTokenKind::Delegation, jwt)?;
				let iss = token.iss()?;
				let mut state = state.lock().unwrap();
				let Some(signing) = state
					.accounts
					.get(&iss)
					.map(|account| account.signing.clone())
				else {
					return Ok(bad_request(
						"InvalidDelegationToken",
						"an unknown issuer",
					));
				};
				if token
					.verify(
						&signing.public_jwk(),
						&space,
						Some(&format!("{}#atproto_pds", space.authority)),
						Timestamp::now(),
					)
					.is_err() || !state.host.spent.insert(token.jti().into())
				{
					return Ok(bad_request(
						"InvalidDelegationToken",
						"the delegation does not verify",
					));
				}
				Some(iss)
			}
			Err(_) => None,
		};
		let allowed = policy.public_read()
			|| match &reader {
				Some(reader) => hosted.member_access(reader).await?.read,
				None => false,
			};
		if !allowed {
			return Ok(bad_request(
				match reader {
					Some(_) => "AccountNotAuthorized",
					None => "NotAuthorized",
				},
				"the space's policy does not admit this reader",
			));
		}
		// a registration is confirmed before it is kept
		let registration = match &body["notify"] {
			Value::Map(_) => {
				let registration = SyncRegistration::new(
					body["notify"]["endpoint"].as_str()?,
					body["notify"]["token"].as_str()?,
				);
				let challenge = SyncRegistration::mint_token()?;
				let echoed = Request::post(format!(
					"{}/xrpc/{}",
					registration.endpoint,
					SpaceSyncer::CONFIRM_REGISTRATION
				))
				.with_json_body(&value!({
					"space": (space.to_string()),
					"token": (registration.token.as_str()),
					"challenge": (challenge.as_str()),
				}))?
				.send()
				.await?;
				let echoed = match echoed.status().is_ok() {
					true => echoed.json::<Value>().await?,
					false => Value::Null,
				};
				if echoed["challenge"].as_str().ok() != Some(challenge.as_str())
				{
					return Ok(bad_request(
						"RegistrationNotConfirmed",
						"the endpoint did not echo the challenge",
					));
				}
				state.lock().unwrap().seen.confirmations += 1;
				Some(registration)
			}
			_ => None,
		};
		let mut state = state.lock().unwrap();
		let signing = state.accounts[&space.authority].signing.clone();
		let credential = SpaceToken::credential(
			&space.authority,
			&space,
			&bound,
			&signing,
			Timestamp::now(),
			SpaceTokenKind::Credential.lifetime(),
		)?;
		let host = &mut state.host;
		host.credentials.insert(credential.jti().into(), Issued {
			space: space.clone(),
			reader,
			expired: false,
		});
		if let Some(registration) = registration {
			host.registrations.insert(space.clone(), Registered {
				registration,
				credential: credential.jti().into(),
				lapsed: false,
			});
		}
		let space_rev = host.space_revs.get(&space).copied();
		state.seen.credentials += 1;
		let mut answer = value!({ "credential": (credential.jwt.as_str()) });
		if let Some(space_rev) = space_rev {
			answer.insert("spaceRev", space_rev.to_string())?;
		}
		json(answer).xok()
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
	#[beet_core::test]
	async fn xrpc_conforms() {
		let mock = MockPds::spawn(did()).await;
		let (pds, _) = mock.pds(&mock.login().await);
		crate::atproto::space::suite::run(&pds).await;
	}

	/// A lapsed access token is refreshed and the call retried, the rotated
	/// session written back and the spent refresh token dead.
	#[beet_core::test]
	async fn refreshes_an_expired_token() {
		let mock = MockPds::spawn(did()).await;
		let session = mock.login().await;
		let spent = session.tokens().refresh_token().unwrap().to_string();
		let (pds, store) = mock.pds(&session);
		pds.put_record(&collection(), note("a")).await.unwrap();
		mock.expire_tokens();
		pds.put_record(&collection(), note("b")).await.unwrap();
		mock.seen().refreshes.xpect_eq(1);
		mock.refresh_is_live(&spent).xpect_false();
		let kept = AtprotoSession::parse(
			"ATPROTO",
			&store
				.get(&MockPds::SESSION)
				.await
				.unwrap()
				.unwrap()
				.expose(),
		)
		.unwrap();
		(kept.tokens().refresh_token() != Some(spent.as_str())).xpect_true();
		mock.refresh_is_live(kept.tokens().refresh_token().unwrap())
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
		let mock = MockPds::spawn(did()).await;
		let session = mock.login().await;
		let pds = Pds::new(mock.xrpc_in(&session, store.clone()));
		mock.expire_tokens();
		pds.put_record(&collection(), note("a")).await.unwrap();
		mock.seen().refreshes.xpect_eq(1);
		let kept = store.get(&MockPds::SESSION).await.unwrap().unwrap();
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
		let mock = MockPds::spawn(did()).await;
		let read = async |user: UserSecretStore| {
			let xrpc = XrpcPds::signed_in_from(did(), user)
				.with_endpoint(&mock.url)
				.with_resolver(mock.resolver());
			Pds::new(xrpc)
				.package_space("todos")
				.unwrap()
				.list_records(&collection())
				.await
		};
		let signed = Pds::new(mock.xrpc(&mock.login().await));
		let space = signed.package_space("todos").unwrap();
		space.create_space().await.unwrap();
		space.put_record(&collection(), note("a")).await.unwrap();

		store
			.overwrite(&SecretRef::new("A_KEY"), "beets", None, None)
			.await
			.unwrap();
		read(user.clone()).await.unwrap_err();
		let session = mock.login().await.to_secret().unwrap();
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
		let mock = MockPds::spawn(did()).await;
		let session = mock.login().await;
		let first = Pds::new(mock.xrpc_in(&session, store.clone()));
		let second = Pds::new(mock.xrpc_in(&session, store.clone()));
		first.put_record(&collection(), note("a")).await.unwrap();
		second.put_record(&collection(), note("b")).await.unwrap();
		mock.expire_tokens();
		let (one, two) = futures_lite::future::zip(
			first.put_record(&collection(), note("c")),
			second.put_record(&collection(), note("d")),
		)
		.await;
		one.unwrap();
		two.unwrap();
		mock.seen().refreshes.xpect_eq(1);
	}

	/// A rotated nonce is answered with the new one, and the call retried.
	#[beet_core::test]
	async fn retries_on_a_fresh_nonce() {
		let mock = MockPds::spawn(did()).await;
		let (pds, _) = mock.pds(&mock.login().await);
		pds.put_record(&collection(), note("a")).await.unwrap();
		let before = mock.seen().nonce_refusals;
		mock.rotate_nonce();
		pds.put_record(&collection(), note("b")).await.unwrap();
		mock.seen().nonce_refusals.xpect_eq(before + 1);
	}

	/// A first call carrying a body is never the one refused for a nonce: a
	/// bodiless call learns it first.
	#[beet_core::test]
	async fn learns_the_nonce_before_a_body() {
		let mock = MockPds::spawn(did()).await;
		let (pds, _) = mock.pds(&mock.login().await);
		pds.put_record(&collection(), note("a")).await.unwrap();
		mock.seen().refused_bodies.xpect_eq(0);
		// a rotated nonce is still learned by the call that finds it stale
		mock.rotate_nonce();
		pds.put_record(&collection(), note("b")).await.unwrap();
		mock.seen().refused_bodies.xpect_eq(1);
	}

	/// The credential an app password session is: a bearer token, which the
	/// public repo takes and a space refuses.
	struct LegacySession;

	impl RequestAuth for LegacySession {
		fn authorize(
			&self,
			request: Request,
		) -> SendBoxedFuture<Result<Request>> {
			Box::pin(async move {
				request.with_auth_bearer(MockPds::LEGACY_TOKEN).xok()
			})
		}
	}

	/// A member writes a branch of a group's package with the scope a login
	/// asks for, and a session granted its own packages alone is refused,
	/// told to sign in again.
	#[beet_core::test]
	async fn a_member_writes_a_group_package() {
		let ada = Did::parse("did:plc:bbbbbbbbbbbbbbbbbbbbbbbb").unwrap();
		let mock = MockPds::spawn(did()).await;
		mock.add_account(&ada);
		let (group, _) = mock.pds(&mock.login().await);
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

		let (member, _) = mock.pds(&mock.login_as(&ada).await);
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
			.with_pds(mock.url.as_str())
			.with_scope(
				"atproto repo:* blob:*/* \
				 space:org.beet.space.package?skey=*&collection=*&manage=create",
			)
			.with_presenter(|url| Box::pin(MockPds::approve(url)))
			.login(&crate::oauth::threaded_world())
			.await
			.unwrap();
		mock.pds(&own_packages)
			.0
			.space(space)
			.unwrap()
			.put_record(&collection(), note("main"))
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("sign in again with `beet atproto/login`");
	}

	#[beet_core::test]
	async fn refuses_an_app_password_session_in_a_space() {
		let mock = MockPds::spawn(did()).await;
		let pds = Pds::new(
			XrpcPds::new(did())
				.with_endpoint(&mock.url)
				.with_auth(Some(LegacySession)),
		);
		pds.put_record(&collection(), note("a")).await.unwrap();
		pds.package_space("todos")
			.unwrap()
			.create_space()
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("cannot reach a space");
	}

	/// A confidential client signs in through a pasted redirect, its
	/// assertion verified on the push, the code and every refresh.
	#[beet_core::test]
	async fn signs_in_a_confidential_client() {
		let mock = MockPds::spawn(did()).await;
		let key = Es256Key::generate().unwrap();
		let client = OAuthConfidential::new(
			"https://beet.example",
			key.thumbprint(),
			&key,
		);
		mock.register_client(
			&client.client_id(),
			client.public_keys().unwrap()["keys"][0].clone(),
		);
		let session = AtprotoSignIn::confidential(did().as_str(), client)
			.with_pds(mock.url.as_str())
			.with_presenter(|url| Box::pin(MockPds::approve(url)))
			.login(&crate::oauth::threaded_world())
			.await
			.unwrap();
		session
			.client
			.clone()
			.xpect_eq(AtprotoClient::OauthConfidential(
				OAuthConfidential::new(
					"https://beet.example",
					key.thumbprint(),
					&key,
				),
			));
		session
			.to_secret()
			.unwrap()
			.xpect_contains(r#""kind":"oauth_confidential""#);
		let (pds, _) = mock.pds(&session);
		mock.expire_tokens();
		pds.put_record(&collection(), note("a")).await.unwrap();
		// the push, the code and the refresh
		mock.seen().assertions.xpect_eq(3);
	}

	/// A record names its blob as the PDS stored it, sniffed from the
	/// content: an executable uploaded as raw bytes is stored as one, a
	/// reference naming it raw bytes is refused, and [`BlobRef::of`]'s is
	/// admitted, as Bluesky's PDS answers.
	#[beet_core::test]
	async fn a_blob_is_referenced_as_stored() {
		let mock = MockPds::spawn(did()).await;
		let (public, _) = mock.pds(&mock.login().await);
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
		let mock = MockPds::spawn(did()).await;
		let (public, _) = mock.pds(&mock.login().await);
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
		let mock = MockPds::spawn(did()).await;
		let (pds, _) = mock.pds(&mock.login().await);
		let (source, blob) = film(SIZE).await;
		mock.lapse_next_upload();
		pds.upload_blob_from(source, &blob)
			.await
			.unwrap()
			.xpect_eq(blob.clone());
		mock.seen().uploads.xpect_eq(vec![SIZE, SIZE]);
		mock.seen().refreshes.xpect_eq(1);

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
		let mock = MockPds::spawn(did()).await;
		let (pds, _) = mock.pds(&mock.login().await);
		pds.put_record(&collection(), note("a")).await.unwrap();
		mock.expire_tokens();
		let (source, blob) = film(1200 * 1024).await;
		pds.upload_blob_from(source, &blob).await.unwrap();
		mock.seen().uploads.len().xpect_eq(1);
	}

	/// A blob altered on its way is an error either way, and no store shows
	/// one.
	#[beet_core::test]
	async fn refuses_a_blob_altered_on_the_way() {
		let mock = MockPds::spawn(did()).await;
		let (pds, _) = mock.pds(&mock.login().await);
		let (source, blob) = film(100).await;
		pds.upload_blob_from(source.clone(), &blob).await.unwrap();
		pds.put_record(&collection(), keeping(&blob)).await.unwrap();
		mock.alter_blobs();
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
		cache.open(&pds, &blob.cid).await.unwrap_err();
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
		let mock = MockPds::spawn(did()).await;
		let (pds, _) = mock.pds(&mock.login().await);
		let (held_source, held) = film(12).await;
		mock.limit_blobs(12, true);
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
		mock.seen().uploads.xpect_eq(vec![12]);
		mock.seen().descriptions.xpect_eq(1);
	}

	/// A server stating no limit is tried, and its own refusal the answer.
	#[beet_core::test]
	async fn passes_on_an_unstated_limit() {
		let mock = MockPds::spawn(did()).await;
		let (pds, _) = mock.pds(&mock.login().await);
		mock.limit_blobs(12, false);
		let (source, blob) = film(13).await;
		let err = pds.upload_blob_from(source, &blob).await.unwrap_err();
		XrpcError::is(&err, "BlobTooLarge").xpect_true();
		mock.seen().uploads.xpect_eq(vec![13]);
	}
}
