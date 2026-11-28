//! A mock PDS and authorization server on a local port, built from the
//! spaces report (`.agents/reports/spaces.md`) and the atproto OAuth spec,
//! never from a live PDS: a call the mock and the report disagree on is a
//! bug in the mock.
//!
//! The wire is the protocol's, the storage an [`EmulatorPds`] per scope, so
//! the mock checks what a client sends and answers as a PDS answers:
//!
//! - the authorization server: protected resource and server metadata, PAR,
//!   the authorization redirect (answered as its url, for a test's browser
//!   to follow), the token endpoint for codes and single use refresh tokens,
//!   PKCE, DPoP proofs and nonces, a confidential client's assertion;
//! - the account calls of `com.atproto.repo.*`, `com.atproto.sync.getBlob`
//!   and `listBlobs` and `com.atproto.space.*`, with their declared errors;
//! - a space's lifecycle and its writes (no swap, `createRecord` refusing an
//!   existing record), listing descending by uri with a cursor;
//! - one blob pool per account, a blob served from the public repo only
//!   once a public record references it;
//! - a legacy session (an app password's bearer token) refused by every
//!   space call, as the PDS refuses it.
use crate::prelude::*;
use alloc::sync::Arc;
use base64::Engine;
use beet_core::prelude::*;
use bytes::Bytes;
use sha2::Digest;
use std::sync::Mutex;

/// A running mock: its url and the controls a test turns.
#[derive(Clone)]
pub(crate) struct MockPds {
	pub url: String,
	pub did: Did,
	state: Arc<Mutex<MockState>>,
}

/// The bearer token a legacy app password session presents.
pub(crate) const LEGACY_TOKEN: &str = "app-password-session";

struct MockState {
	did: Did,
	url: String,
	repo: EmulatorPds,
	/// Every upload, the account's one pool.
	pool: HashMap<Cid, (Bytes, MediaType)>,
	nonce: u32,
	pushed: HashMap<SmolStr, Pushed>,
	codes: HashMap<SmolStr, Pushed>,
	/// Live access tokens, by token, the DPoP key each is bound to.
	access: HashMap<SmolStr, SmolStr>,
	/// Live refresh tokens, by token, the DPoP key each is bound to.
	refresh: HashMap<SmolStr, SmolStr>,
	issued: u32,
	/// The confidential client's published key, by client id.
	clients: HashMap<SmolStr, Value>,
	/// What the mock saw, for a test to read.
	pub seen: Seen,
}

/// What a test reads back.
#[derive(Debug, Default, Clone)]
pub(crate) struct Seen {
	pub nonce_refusals: u32,
	pub refreshes: u32,
	pub assertions: u32,
}

#[derive(Clone)]
struct Pushed {
	client_id: SmolStr,
	redirect_uri: SmolStr,
	challenge: SmolStr,
	state: SmolStr,
	scope: SmolStr,
	jkt: SmolStr,
}

impl MockPds {
	/// A mock for `did`, listening.
	pub async fn spawn(did: Did) -> Self {
		let state = Arc::new(Mutex::new(MockState {
			did: did.clone(),
			url: String::new(),
			repo: EmulatorPds::new(did.clone(), BlobStore::temp()),
			pool: default(),
			nonce: 1,
			pushed: default(),
			codes: default(),
			access: default(),
			refresh: default(),
			issued: 0,
			clients: default(),
			seen: default(),
		}));
		let handler_state = state.clone();
		let url = HttpServer::spawn_test(exchange_ext::handler_async(
			move |request: Request| {
				let state = handler_state.clone();
				async move { MockState::answer(state, request).await }
			},
		))
		.await;
		state.lock().unwrap().url = url.clone();
		Self { url, did, state }
	}

	/// Rotate the DPoP nonce, as a server does every few minutes.
	pub fn rotate_nonce(&self) { self.state.lock().unwrap().nonce += 1; }

	/// Lapse every live access token.
	pub fn expire_tokens(&self) { self.state.lock().unwrap().access.clear(); }

	/// Publish a confidential client's key set at `client_id`.
	pub fn register_client(&self, client_id: &str, jwk: Value) {
		self.state
			.lock()
			.unwrap()
			.clients
			.insert(client_id.into(), jwk);
	}

	/// What the mock saw.
	pub fn seen(&self) -> Seen { self.state.lock().unwrap().seen.clone() }

	/// Whether `token` is a live refresh token.
	pub fn refresh_is_live(&self, token: &str) -> bool {
		self.state.lock().unwrap().refresh.contains_key(token)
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

	/// The session a public login through the mock signs in, its loopback
	/// receiver in a world of its own.
	pub async fn login(&self) -> AtprotoSession {
		AtprotoSignIn::public(self.did.as_str())
			.with_pds(self.url.as_str())
			.with_presenter(|url| Box::pin(Self::approve(url)))
			.login(&crate::oauth::threaded_world())
			.await
			.unwrap()
	}

	/// An `XrpcPds` signed in to the mock through `session`, kept in a
	/// memory store the test can read.
	pub fn pds(&self, session: &AtprotoSession) -> (Pds, SecretStore) {
		let store = SecretStore::new(MemorySecretStore::default());
		let secret = SecretRef::new("ATPROTO");
		async_ext::block_on(store.overwrite(
			&secret,
			&session.to_secret().unwrap(),
			None,
			None,
		))
		.unwrap();
		let auth = AtprotoOAuth::new(
			self.did.clone(),
			StoredSecret::new(store.clone(), secret),
		);
		(
			Pds::new(
				XrpcPds::new(self.did.clone())
					.with_endpoint(&self.url)
					.with_auth(Some(auth)),
			),
			store,
		)
	}
}

/// A refusal in the protocol's shape.
fn refuse(status: StatusCode, error: &str, message: &str) -> Response {
	Response::from_status(status).with_body(
		value!({ "error": error, "message": message }).to_json_string(),
	)
}

fn bad_request(error: &str, message: &str) -> Response {
	refuse(StatusCode::BAD_REQUEST, error, message)
}

fn json(value: Value) -> Response {
	Response::ok_text(value.to_json_string()).with_content_type(MediaType::Json)
}

/// The name a refusal from the emulator carries, read from its message.
fn emulator_error(err: BevyError) -> Response {
	let message = err.to_string();
	if RecordConflict::of(&err).is_some() {
		return bad_request("RecordAlreadyExists", &message);
	}
	for name in ["SpaceNotFound", "RecordNotFound"] {
		if message.contains(name) {
			return bad_request(name, &message);
		}
	}
	if message.contains("cannot update") {
		return bad_request("RecordNotFound", &message);
	}
	bad_request("InvalidRequest", &message)
}

impl MockState {
	fn nonce(&self) -> String { format!("nonce-{}", self.nonce) }

	async fn answer(state: Arc<Mutex<Self>>, request: Request) -> Response {
		let path = request.url().path_string();
		let params = |name: &str| request.get_param(name).map(SmolStr::new);
		let headers = request.headers.clone();
		let method = request.method().into_http().as_str().to_string();
		let full_url = {
			let url = state.lock().unwrap().url.clone();
			format!("{url}{path}")
		};
		let query = [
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
		]
		.into_iter()
		.filter_map(|name| params(name).map(|value| (name, value)))
		.collect::<HashMap<_, _>>();
		let body = request.body.into_bytes().await.unwrap_or_default();
		let form = serde_urlencoded::from_bytes::<Vec<(String, String)>>(&body)
			.unwrap_or_default()
			.into_iter()
			.collect::<HashMap<_, _>>();
		let body_json =
			Value::parse_json(core::str::from_utf8(&body).unwrap_or("{}"))
				.unwrap_or_default();
		let url = state.lock().unwrap().url.clone();
		match path.as_str() {
			"/.well-known/oauth-protected-resource" => {
				json(value!({ "authorization_servers": [(url.as_str())] }))
			}
			"/.well-known/oauth-authorization-server" => json(value!({
				"issuer": (url.as_str()),
				"authorization_endpoint": (format!("{url}/oauth/authorize")),
				"token_endpoint": (format!("{url}/oauth/token")),
				"pushed_authorization_request_endpoint": (format!("{url}/oauth/par")),
				"require_pushed_authorization_requests": true,
				"dpop_signing_alg_values_supported": ["ES256"],
			})),
			"/oauth/par" => Self::par(&state, &headers, &full_url, &form),
			"/oauth/authorize" => Self::authorize(&state, &query),
			"/oauth/token" => Self::token(&state, &headers, &full_url, &form),
			"/xrpc/com.atproto.repo.uploadBlob" => {
				if let Err(refused) = Self::authenticate(
					&state, &headers, &method, &full_url, false,
				) {
					return refused;
				}
				let mime = headers
					.first_raw("content-type")
					.map(MediaType::from_content_type)
					.unwrap_or(MediaType::Bytes);
				let bytes = Bytes::from(body.to_vec());
				let blob = BlobRef::of(&bytes, mime.clone());
				state
					.lock()
					.unwrap()
					.pool
					.insert(blob.cid.clone(), (bytes, mime));
				json(value!({ "blob": (Value::from_serde(&blob).unwrap()) }))
			}
			path if path.starts_with("/xrpc/") => {
				let xrpc = path.trim_start_matches("/xrpc/");
				let space_call = xrpc.starts_with("com.atproto.space.");
				let public_read = matches!(
					xrpc,
					"com.atproto.repo.getRecord"
						| "com.atproto.repo.listRecords"
						| "com.atproto.sync.getBlob"
						| "com.atproto.sync.listBlobs"
				);
				if !public_read
					&& let Err(refused) = Self::authenticate(
						&state, &headers, &method, &full_url, space_call,
					) {
					return refused;
				}
				Self::xrpc(&state, xrpc, &query, body_json).await
			}
			_ => Response::from_status(StatusCode::NOT_FOUND),
		}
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
		let nonce = state.lock().unwrap().nonce();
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

	/// Authenticate a resource call: a DPoP-bound access token, or a legacy
	/// bearer session, which reaches the public repo and never a space.
	fn authenticate(
		state: &Arc<Mutex<Self>>,
		headers: &HeaderMap,
		method: &str,
		url: &str,
		space_call: bool,
	) -> core::result::Result<(), Response> {
		let authorization =
			headers.first_raw("authorization").unwrap_or_default();
		if let Some(token) = authorization.strip_prefix("Bearer ") {
			return match (token == LEGACY_TOKEN, space_call) {
				(true, false) => Ok(()),
				(true, true) => Err(refuse(
					StatusCode::UNAUTHORIZED,
					"InvalidToken",
					"Bad token scope: an app password session cannot reach a space",
				)),
				_ => Err(refuse(
					StatusCode::UNAUTHORIZED,
					"InvalidToken",
					"unknown token",
				)),
			};
		}
		let Some(token) = authorization.strip_prefix("DPoP ") else {
			return Err(refuse(
				StatusCode::UNAUTHORIZED,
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
						let nonce = state.lock().unwrap().nonce();
						refuse(
							StatusCode::UNAUTHORIZED,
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
			Some(bound) if *bound == jkt => Ok(()),
			Some(_) => Err(refuse(
				StatusCode::UNAUTHORIZED,
				"invalid_token",
				"bound to another key",
			)),
			None => Err(refuse(
				StatusCode::UNAUTHORIZED,
				"invalid_token",
				"the token has expired",
			)
			.with_header("www-authenticate", "DPoP error=\"invalid_token\"")),
		}
	}

	/// Check the client: a localhost public client, or a confidential one
	/// whose assertion verifies against its published key.
	fn client(
		state: &Arc<Mutex<Self>>,
		form: &HashMap<String, String>,
	) -> core::result::Result<SmolStr, Response> {
		let client_id = form.get("client_id").cloned().unwrap_or_default();
		if client_id.starts_with(OAuthPublic::ORIGIN) {
			return Ok(client_id.into());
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
		let url = state.lock().unwrap().url.clone();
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
		});
		let nonce = state.nonce();
		json(
			value!({ "request_uri": (request_uri.as_str()), "expires_in": 60 }),
		)
		.with_header(DpopNonce::HEADER, &nonce)
	}

	/// The person approves: answered as the redirect url itself.
	fn authorize(
		state: &Arc<Mutex<Self>>,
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
		let redirect = format!(
			"{}?{}",
			pushed.redirect_uri,
			serde_urlencoded::to_string([
				("code", code.as_str()),
				("state", pushed.state.as_str()),
				("iss", state.url.as_str()),
			])
			.unwrap()
		);
		state.codes.insert(code, pushed);
		Response::ok_text(redirect)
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
		let scope = match field("grant_type").as_str() {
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
				pushed.scope
			}
			"refresh_token" => {
				// single use: redeeming spends it
				match state.refresh.remove(field("refresh_token").as_str()) {
					Some(bound) if bound == jkt => {
						state.seen.refreshes += 1;
						AtprotoOAuth::SCOPE.into()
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
		state.access.insert(access.clone(), jkt.clone());
		state.refresh.insert(refresh.clone(), jkt);
		let nonce = state.nonce();
		json(value!({
			"access_token": (access.as_str()),
			"token_type": "DPoP",
			"expires_in": 3600,
			"refresh_token": (refresh.as_str()),
			"scope": (scope.as_str()),
			"sub": (state.did.as_str()),
		}))
		.with_header(DpopNonce::HEADER, &nonce)
	}

	/// The repo a call names: the public one, or the caller's own in a space.
	fn scope(
		state: &Arc<Mutex<Self>>,
		query: &HashMap<&str, SmolStr>,
		body: &Value,
	) -> core::result::Result<Pds, Response> {
		let read = |name: &str| {
			query
				.get(name)
				.map(ToString::to_string)
				.or_else(|| body[name].as_str().ok().map(ToString::to_string))
		};
		let state = state.lock().unwrap();
		let pds = Pds::new(state.repo.clone());
		let Some(space) = read("space") else {
			return Ok(pds);
		};
		let space = SpaceRef::parse(&space)
			.map_err(|err| bad_request("InvalidRequest", &err.to_string()))?;
		let repo = read("repo").map(|repo| Did::parse(&repo));
		match repo {
			Some(Ok(repo)) if repo != state.did => Err(refuse(
				StatusCode::FORBIDDEN,
				"Forbidden",
				"repo must be the caller's own",
			)),
			_ => pds
				.space(space)
				.map_err(|err| bad_request("InvalidRequest", &err.to_string())),
		}
	}

	/// Copy every pooled blob `record` references into the scope it is
	/// written to, as a reference makes an upload the repo's.
	async fn take_blobs(
		state: &Arc<Mutex<Self>>,
		pds: &Pds,
		record: &AtprotoValue,
	) -> Result {
		for blob in record.blob_refs() {
			let pooled = state.lock().unwrap().pool.get(&blob.cid).cloned();
			if let Some((bytes, mime)) = pooled {
				pds.upload_blob(bytes, mime).await?;
			}
		}
		OK
	}

	async fn xrpc(
		state: &Arc<Mutex<Self>>,
		xrpc: &str,
		query: &HashMap<&str, SmolStr>,
		body: Value,
	) -> Response {
		let pds = match Self::scope(state, query, &body) {
			Ok(pds) => pds,
			Err(refused) => return refused,
		};
		match Self::call(state, xrpc, &pds, query, body).await {
			Ok(response) => response,
			Err(err) => emulator_error(err),
		}
	}

	async fn call(
		state: &Arc<Mutex<Self>>,
		xrpc: &str,
		pds: &Pds,
		query: &HashMap<&str, SmolStr>,
		body: Value,
	) -> Result<Response> {
		let text = |name: &str| -> Result<SmolStr> {
			query
				.get(name)
				.cloned()
				.or_else(|| body[name].as_str().ok().map(SmolStr::new))
				.ok_or_else(|| bevyhow!("`{name}` is required"))
		};
		let collection = || Nsid::parse(&text("collection")?);
		let rkey = || Rkey::parse(&text("rkey")?);
		let record = || -> Result<Rkeyed<AtprotoValue>> {
			Rkeyed::new(
				rkey()?,
				AtprotoValue::from_wire(body["record"].clone())?,
			)
			.xok()
		};
		let written = |written: StrongRef| {
			json(
				value!({ "uri": (written.uri.to_string()), "cid": (written.cid.as_str()) }),
			)
		};
		match xrpc {
			"com.atproto.repo.getRecord" | "com.atproto.space.getRecord" => {
				match pds.get_record(&collection()?, &rkey()?).await? {
					Some(entry) => json(Value::from_serde(&entry)?),
					None => bad_request("RecordNotFound", "no record"),
				}
			}
			"com.atproto.repo.putRecord" => {
				let record = record()?;
				Self::take_blobs(state, pds, &record).await?;
				let precondition = match body.get("swapRecord") {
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
				Self::take_blobs(state, pds, &record).await?;
				let precondition = match xrpc.ends_with("createRecord") {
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
				if query.get("reverse").map(SmolStr::as_str) != Some("true") {
					records.reverse();
				}
				json(value!({ "records": (Value::from_serde(&records)?) }))
			}
			"com.atproto.space.listRecords" => {
				// descending by uri, cursored by the last uri answered
				let mut records = pds.list_records(&collection()?).await?;
				records.reverse();
				let limit = query
					.get("limit")
					.and_then(|limit| limit.parse::<usize>().ok())
					.unwrap_or(50);
				let start = match query.get("cursor") {
					Some(cursor) => records
						.iter()
						.position(|entry| {
							entry.uri.to_string() == cursor.as_str()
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
					.then(|| page.last().map(|entry| entry.uri.to_string()))
					.flatten();
				let records = page
					.into_iter()
					.map(|entry| {
						value!({
							"collection": (entry.uri.collection().as_str()),
							"rkey": (entry.rkey().as_str()),
							"cid": (entry.cid.as_str()),
							"value": (entry.value.into_wire()),
						})
					})
					.collect::<Vec<_>>();
				let mut answer = value!({ "records": (Value::List(records)) });
				if let Some(cursor) = cursor {
					answer.insert("cursor", cursor)?;
				}
				json(answer)
			}
			"com.atproto.sync.getBlob" | "com.atproto.space.getBlob" => {
				match pds.get_blob(&Cid::parse(&text("cid")?)?).await? {
					Some(bytes) => Response::ok().with_body(bytes),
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
				for write in body["writes"].as_list()? {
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
						Self::take_blobs(state, pds, record).await?;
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
				let did = state.lock().unwrap().did.clone();
				let space = SpaceRef::keyed(
					did.clone(),
					Nsid::parse(&text("spaceType")?)?,
					&text("skey")?,
				)?;
				let policy = SpacePolicy::new(AtprotoValue::from_wire(
					body["policy"].clone(),
				)?)?;
				let repo = state.lock().unwrap().repo.clone();
				let created = Pds::new(repo)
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
					"space": (text("space")?.as_str()),
					"policy": (policy.value().clone().into_wire()),
				})),
				None => bad_request("SpaceNotFound", "no such space"),
			},
			"com.atproto.space.updateSpace" => {
				pds.update_space(SpacePolicy::new(AtprotoValue::from_wire(
					body["policy"].clone(),
				)?)?)
				.await?;
				json(value!({}))
			}
			"com.atproto.space.deleteSpace" => {
				pds.delete_space().await?;
				json(value!({}))
			}
			"com.atproto.space.listSpaces" => {
				let r#type = Nsid::parse(&text("spaceType")?)?;
				let spaces = pds
					.list_spaces(&r#type)
					.await?
					.into_iter()
					.map(|space| value!({ "space": (space.to_string()) }))
					.collect::<Vec<_>>();
				json(value!({ "spaces": (Value::List(spaces)) }))
			}
			_ => bad_request("MethodNotImplemented", xrpc),
		}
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
				.get(&SecretRef::new("ATPROTO"))
				.await
				.unwrap()
				.unwrap(),
		)
		.unwrap();
		(kept.tokens().refresh_token() != Some(spent.as_str())).xpect_true();
		mock.refresh_is_live(kept.tokens().refresh_token().unwrap())
			.xpect_true();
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

	/// The credential an app password session is: a bearer token, which the
	/// public repo takes and a space refuses.
	struct LegacySession;

	impl RequestAuth for LegacySession {
		fn authorize(
			&self,
			request: Request,
		) -> SendBoxedFuture<Result<Request>> {
			Box::pin(
				async move { request.with_auth_bearer(LEGACY_TOKEN).xok() },
			)
		}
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
		let metadata = client.metadata("Beet", AtprotoOAuth::SCOPE).unwrap();
		mock.register_client(
			&client.client_id(),
			metadata["jwks"]["keys"][0].clone(),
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

	/// Another member's repo takes a credential this client does not hold.
	#[beet_core::test]
	async fn refuses_another_members_repo() {
		let mock = MockPds::spawn(did()).await;
		let (pds, _) = mock.pds(&mock.login().await);
		let other = Did::parse("did:plc:bbbbbbbbbbbbbbbbbbbbbbbb").unwrap();
		pds.scoped(RepoScope::space(
			SpaceRef::package(did(), "todos").unwrap(),
			other,
		))
		.unwrap_err()
		.to_string()
		.xpect_contains("space credential");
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
}
