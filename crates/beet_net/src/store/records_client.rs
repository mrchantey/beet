//! [`RecordsClient`]: a visitor's way to its package's records, through the
//! package's server.
use crate::prelude::*;
use alloc::sync::Arc;
use beet_core::prelude::*;
#[cfg(feature = "atproto")]
use bevy::platform::sync::Mutex;
use core::sync::atomic::AtomicBool;
use core::sync::atomic::Ordering;

/// A visitor's runtime's way to its package's records, the package's layer
/// of its [`Records`]: a runtime holding none of the package's runtime keys,
/// a browser tab or another account's runtime opening the package, holds no
/// credential for the package's tables, so it reads them through its
/// origin's records route and changes them by sending the verbs a change
/// makes ([`RecordOp`]) for the package's server to check against the
/// collection's grants and apply.
///
/// The protocol is five xrpc methods at the origin's `/xrpc`, so a
/// signed-in visitor's account calls them through its own PDS
/// ([`through`](Self::through)), which proxies each to the package's
/// records service, its did `did:web:<host>` and its `#fragment`
/// [`SERVICE`](Self::SERVICE):
///
/// | request | answer |
/// |---|---|
/// | `GET` [`GET_RECORD`](Self::GET_RECORD)`?collection=..&rkey=..` | a [`RecordReply`], its record absent where none is held |
/// | `GET` [`LIST_RECORDS`](Self::LIST_RECORDS)`?collection=..&cursor=..` | a page, `{ records, cursor }`, of the records after the cursor |
/// | `POST` [`SYNC_RECORDS`](Self::SYNC_RECORDS), a [`RuntimeSyncRequest`] | a [`RuntimeSyncReply`], the caller's own records where the runtime keeps them |
/// | `POST` [`MANAGE_RUNTIME`](Self::MANAGE_RUNTIME), a [`RuntimeOp`] | a [`RuntimeOpReply`], what the runtime is to the caller's records |
/// | `POST` [`CHANGE_RECORD`](Self::CHANGE_RECORD)`?collection=..&rkey=..`, a [`RecordChange`] | a [`RecordReply`] of the record made, absent once deleted or where the caller may not read it, or the island it names |
///
/// A refused read or change answers `403`, an xrpc error `GrantRefused`
/// carrying the [`GrantRefusal`] ([`refusal`](Self::refusal)), which the
/// client raises as the typed refusal. As a [`TableProvider`] it reads
/// alone: a row is a record with its `$type`, and every write is refused
/// naming the verbs.
#[derive(Clone)]
pub struct RecordsClient {
	/// The mount, its path the prefix every request's path is joined to.
	base: Url,
	/// What sends a request.
	send:
		Arc<dyn Fn(Request) -> SendBoxedFuture<Result<Response>> + Send + Sync>,
	/// Where requests go, for any error naming it.
	describe: SmolStr,
	/// The account the calls are proved as, `None` for an anonymous client.
	account: Option<Did>,
	/// The package named in a call about the account's own records
	/// ([`PACKAGE`](Self::PACKAGE)).
	package: Option<Rkey>,
	/// What the server answered beside the records it last answered.
	known: Arc<RwLock<KnownRecords>>,
	/// The name its runtime joined the server's changes under.
	client: Arc<RwLock<Option<SmolStr>>>,
	/// Whether its records are read as anyone reads them, its account having
	/// been asked for no reading of them.
	reads_as_anyone: bool,
	/// Whether its account is here no more ([`OriginRecords::forget`]).
	is_forgotten: Arc<AtomicBool>,
}

/// What a package's server answered beside its records, which a page asks
/// its collections' grants with ([`Records::user_holds`]).
#[derive(Debug, Default)]
struct KnownRecords {
	/// What the caller is in the package's space, as last answered for each
	/// collection.
	members: HashMap<Nsid, Option<MemberAccess>>,
	/// Each record's creator and labels, neither where none is held.
	records: HashMap<(Nsid, Rkey), (Option<Did>, Vec<LabelValue>)>,
}

/// What a package's server answered beside one of its records
/// ([`RecordsClient::known`]).
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct KnownRecord {
	/// The account that created it, `None` where the package did, none
	/// signed in or no record is held.
	pub author: Option<Did>,
	/// What the package's moderators label it ([`StoredRecord::labels`]).
	pub labels: Vec<LabelValue>,
	/// What the caller is in the package's space, `None` where the
	/// collection grants no member or role a verb.
	pub member: Option<MemberAccess>,
}

impl core::fmt::Debug for RecordsClient {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.debug_struct("RecordsClient")
			.field("describe", &self.describe)
			.finish_non_exhaustive()
	}
}

/// Marks the route a package serves its records at (`beet_router`'s
/// `<ServeRecords/>`), so a visitor's runtime reaches its package's records
/// through its origin only where its package serves them, and a runtime
/// knows its router does.
#[derive(Debug, Default, Clone, Copy, Component, Reflect)]
#[reflect(Component)]
pub struct RecordsRoute;

/// The package records a runtime reaches through its package's records
/// route rather than its tables, a visitor's: inserted by the store plugin
/// wherever the launch opened its package from an origin
/// ([`RecordsClient::origin`]), and read only by a runtime holding none of
/// its package's runtime keys ([`RuntimeKeyQuery::holds`]). It is held once
/// for its world since a layer's reads are keyed by its store's identity,
/// so every [`Records`] of the package layer shares this one store.
///
/// A visitor signed in to an account reaches them as that account, through
/// its PDS to the origin's records service ([`account`](Self::account)),
/// each account's store held once beside the anonymous one.
#[derive(Debug, Clone, Resource)]
pub struct OriginRecords {
	store: TableStore,
	client: RecordsClient,
	/// Whether the origin is its package's source launch, which commits a
	/// file its author writes ([`commits`](Self::commits)).
	source: bool,
	/// The origin's records service, its did and `#fragment`, `None` where
	/// the origin names no host.
	service: Option<SmolStr>,
	/// Each signed-in account's store and client, by its did.
	#[cfg(feature = "atproto")]
	accounts: Arc<Mutex<HashMap<Did, (TableStore, RecordsClient)>>>,
}

impl OriginRecords {
	/// The package records `client` reaches, anonymously.
	pub fn new(client: RecordsClient) -> Self {
		Self {
			store: TableStore::new(client.clone()),
			client,
			source: false,
			service: None,
			#[cfg(feature = "atproto")]
			accounts: default(),
		}
	}

	/// These records, served by their package's source launch, which
	/// commits a file its author writes ([`commits`](Self::commits)).
	pub fn with_source(mut self) -> Self {
		self.source = true;
		self
	}

	/// The client an author's commit of a file of the package goes through
	/// ([`RecordsClient::commit_file`]), where the origin is the package's
	/// source launch, `None` elsewhere.
	pub fn commits(&self) -> Option<&RecordsClient> {
		self.source.then_some(&self.client)
	}

	/// These records, a signed-in account reaching them through the
	/// records service `service`, a did and [`RecordsClient::SERVICE`].
	pub fn with_service(mut self, service: impl Into<SmolStr>) -> Self {
		self.service = Some(service.into());
		self
	}

	/// The records at this runtime's origin, its records service the
	/// origin's host's.
	///
	/// ## Errors
	/// Errors as [`RecordsClient::origin`] does, in a runtime served from
	/// no origin.
	pub fn origin() -> Result<Self> {
		let client = RecordsClient::origin()?;
		let service = client
			.base
			.authority()
			.map(|authority| RecordsClient::service(authority));
		// a page its package's source launch served commits through it
		#[cfg(feature = "std")]
		let source = BootstrapConfig::get().source_origin;
		#[cfg(not(feature = "std"))]
		let source = false;
		let origin = match source {
			true => Self::new(client).with_source(),
			false => Self::new(client),
		};
		match service {
			Some(service) => origin.with_service(service),
			None => origin,
		}
		.xok()
	}

	/// The package's tables, read through its records route anonymously.
	pub fn store(&self) -> &TableStore { &self.store }

	/// The origin these records are served at, `None` where they are answered
	/// in process.
	pub fn origin_url(&self) -> Option<Url> {
		let base = &self.client.base;
		base.authority().map(|authority| {
			Url::new(
				base.scheme().clone(),
				Some(authority.into()),
				default(),
				default(),
				None,
			)
		})
	}

	/// Read every record from here on as the `client` joined to the origin's
	/// changes, whichever account reads it.
	pub fn joined(&self, client: SmolStr) { self.client.joined(client); }

	/// Read no more as the client joined, what it was named to hear having
	/// been read by an account no longer here, answering whether it was
	/// named.
	pub fn leave(&self) -> bool { self.client.leave() }

	/// Whether records are read as a client joined to the origin's changes.
	pub fn is_joined(&self) -> bool { self.client.is_joined() }

	/// The client the package's verbs are sent through anonymously.
	pub fn client(&self) -> &RecordsClient { &self.client }

	/// Forget `account`'s store and client, its session over or another's, so
	/// the next call goes through the account as it is now. What still holds
	/// them lists no more, a list under way ending at the page it is on, while
	/// an edit on its way lands.
	#[cfg(feature = "atproto")]
	pub fn forget(&self, account: &Did) {
		if let Some((_, client)) = self
			.accounts
			.lock()
			.unwrap_or_else(|err| err.into_inner())
			.remove(account)
		{
			client.is_forgotten.store(true, Ordering::Relaxed);
		}
	}

	/// Observer: [`forget`](Self::forget) the account of a [`Pds`] that goes,
	/// or gives way to another.
	#[cfg(feature = "atproto")]
	pub(crate) fn account_gone(
		ev: On<Discard<Pds>>,
		accounts: Query<&Pds>,
		origin: Option<Res<Self>>,
	) -> Result {
		if let Some(origin) = origin {
			origin.forget(accounts.get(ev.entity)?.did());
		}
		OK
	}

	/// The records service the origin names, `None` where it names none.
	pub fn service(&self) -> Option<&SmolStr> { self.service.as_ref() }

	/// The store and client `account` reaches these records through, its
	/// calls sent through its PDS to the origin's records service, held
	/// once per account; the anonymous ones where the account's PDS
	/// proxies it no call or the origin names no service. A package sharing
	/// no records asks its user for no reading of them, so what it shows
	/// everyone is read as anyone does.
	#[cfg(feature = "atproto")]
	pub fn account(&self, account: &Pds) -> (TableStore, RecordsClient) {
		let Some(service) = self
			.service
			.as_ref()
			.filter(|service| account.proxies(service))
		else {
			return (self.store.clone(), self.client.clone());
		};
		self.accounts
			.lock()
			.unwrap_or_else(|err| err.into_inner())
			.entry(account.did().clone())
			.or_insert_with(|| {
				let reads = RecordsClient::LIST_RECORDS;
				let client = RecordsClient {
					client: self.client.client.clone(),
					reads_as_anyone: !account
						.proxies_call(service, reads.as_str()),
					..RecordsClient::through(account.clone(), service.clone())
				};
				let store = match client.reads_as_anyone {
					true => self.store.clone(),
					false => TableStore::new(client.clone()),
				};
				(store, client)
			})
			.clone()
	}
}

/// A file of a package its author commits from a page its source launch
/// served ([`RecordsClient::commit_file`]): a [`SeedDocument`] written at a
/// path of the package's files, as a commit in the launch itself writes it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FileCommit {
	/// The file, a `.json` path of the package's files.
	pub path: FwdPath,
	/// What it holds.
	pub document: SeedDocument,
	/// Whether it is a new file, refused where one is held, else a write
	/// into the file held, refused where none is.
	pub create: bool,
}

/// One page of a collection's records as the route answers it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RecordsPage {
	/// The records, in key order.
	pub records: Vec<StoredRecord>,
	/// The key after which the next page starts, `None` on the last.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub cursor: Option<Rkey>,
	/// What the caller is in the package's space, as a
	/// [`RecordReply::member`].
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub member: Option<MemberAccess>,
}

impl RecordsClient {
	/// Where a package serves its records' methods, below its origin.
	pub const PATH: &'static str = Nsid::XRPC;
	/// The method reading one record.
	pub const GET_RECORD: Nsid = nsid!("org.beet.records.getRecord");
	/// The method reading a page of a collection's records.
	pub const LIST_RECORDS: Nsid = nsid!("org.beet.records.listRecords");
	/// The method changing one record by the verbs a [`RecordChange`]
	/// sends.
	pub const CHANGE_RECORD: Nsid = nsid!("org.beet.records.changeRecord");
	/// The method bringing a device's copy of its account's records and the
	/// runtime's together ([`RuntimeRecords::sync`]), for collections
	/// `kept="runtime"`.
	pub const SYNC_RECORDS: Nsid = nsid!("org.beet.records.syncRecords");
	/// The method answering what the caller's account's runtime is to its
	/// records and moving them to another ([`RuntimeOp`]), called by POST.
	pub const MANAGE_RUNTIME: Nsid = nsid!("org.beet.records.manageRuntime");
	/// The parameter naming the package whose records those two are about.
	pub const PACKAGE: &'static str = "package";
	/// The parameter naming the client a read is for among those joined to
	/// the server's changes ([`JoinedChanges`]), which then hears of what it
	/// reads ([`ClientHears`]).
	pub const CLIENT: &'static str = "client";
	/// The method writing a file of the package as its author's commit
	/// ([`FileCommit`]), answered by its source launch alone.
	pub const COMMIT_FILE: Nsid = nsid!("org.beet.records.commitFile");
	/// The methods about the records a service keeps, which writing a file of
	/// its package is not.
	pub const KEPT: [Nsid; 5] = [
		Self::GET_RECORD,
		Self::LIST_RECORDS,
		Self::CHANGE_RECORD,
		Self::SYNC_RECORDS,
		Self::MANAGE_RUNTIME,
	];
	/// The `#fragment` naming a package's records service in its did
	/// document, and in the `aud` of a token calling it.
	pub const SERVICE: &'static str = "#beet_records";
	/// The xrpc error a refused read or change answers.
	pub const REFUSED: &'static str = "GrantRefused";
	/// The most records one page answers.
	pub const PAGE: usize = 100;

	/// The records served at `base`, ie `/xrpc` at the page's origin, sent
	/// as ordinary requests.
	///
	/// ## Errors
	/// Errors where `base` is no url.
	#[cfg(feature = "std")]
	pub fn http(base: impl AsRef<str>) -> Result<Self> {
		let base = Url::parse(base.as_ref())?;
		Self {
			describe: format!("records:{base}").into(),
			base,
			send: Arc::new(|request: Request| {
				Box::pin(async move { request.send().await })
					as SendBoxedFuture<Result<Response>>
			}),
			account: None,
			package: None,
			known: default(),
			client: default(),
			reads_as_anyone: false,
			is_forgotten: default(),
		}
		.xok()
	}

	/// The records a visitor's runtime reaches at [`Self::PATH`] of the
	/// origin it opened its package from: a browser tab or its service
	/// worker the origin that served it, a native runtime the one its
	/// `--package` names, an http store.
	///
	/// ## Errors
	/// Errors in a runtime that opened its package from no origin, ie from
	/// its own sources or an account's repo.
	pub fn origin() -> Result<Self> {
		cfg_if! {
			if #[cfg(all(target_arch = "wasm32", feature = "std"))] {
				let Some(origin) = js_runtime::origin() else {
					bevybail!(
						"this runtime was served from no origin to reach its \
						 package's records through"
					);
				};
				Self::http(format!("{origin}{}", Self::PATH))
			} else if #[cfg(feature = "std")] {
				match &BootstrapConfig::get().package {
					// an origin-relative store is the canonical loopback
					// server's, as the transport resolves it
					Some(StoreUri::Http { origin, .. }) => Self::http(format!(
						"{}{}",
						origin.as_deref().unwrap_or_default(),
						Self::PATH
					)),
					_ => bevybail!(
						"this runtime opened its package from no http origin \
						 to reach its records through"
					),
				}
			} else {
				bevybail!(
					"only a runtime opening its package over http reaches its \
					 records through its origin"
				)
			}
		}
	}

	/// The records `send` answers in process, below [`Self::PATH`].
	pub fn new(
		describe: impl Into<SmolStr>,
		send: impl 'static
		+ Send
		+ Sync
		+ Fn(Request) -> SendBoxedFuture<Result<Response>>,
	) -> Self {
		Self {
			base: Url::parse(Self::PATH).expect("the records path parses"),
			send: Arc::new(send),
			describe: describe.into(),
			account: None,
			package: None,
			known: default(),
			client: default(),
			reads_as_anyone: false,
			is_forgotten: default(),
		}
	}

	/// The records the account `pds` reaches, each call sent through the
	/// account's PDS to the records service `aud` (a did and
	/// [`SERVICE`](Self::SERVICE)), which identifies the account by the
	/// token its PDS signs for the call.
	#[cfg(feature = "atproto")]
	pub fn through(pds: Pds, aud: impl Into<SmolStr>) -> Self {
		let aud = aud.into();
		Self {
			base: Url::parse(Self::PATH).expect("the records path parses"),
			describe: format!("records:{aud} as {}", pds.did()).into(),
			account: Some(pds.did().clone()),
			package: None,
			known: default(),
			client: default(),
			reads_as_anyone: false,
			is_forgotten: default(),
			send: Arc::new(move |request: Request| {
				let (pds, aud) = (pds.clone(), aud.clone());
				Box::pin(async move {
					let method = request.path().last().cloned();
					if !pds.proxies_call(&aud, &method.unwrap_or_default()) {
						return Err(ServiceUngranted(aud).into());
					}
					pds.proxy(&aud, request).await
				}) as SendBoxedFuture<Result<Response>>
			}),
		}
	}

	/// These records of `package`, named in each call about the account's own
	/// ([`PACKAGE`](Self::PACKAGE)), so a host serving another refuses it.
	///
	/// ## Errors
	/// Errors where `package` is named by no did.
	pub fn of_package(mut self, package: &PackageAddress) -> Result<Self> {
		self.package = Some(Self::package_key(package)?);
		self.xok()
	}

	/// What [`PACKAGE`](Self::PACKAGE) says for `package`: the key of an
	/// account's space for it ([`UpstreamRecord::space_key`]).
	///
	/// ## Errors
	/// Errors where it is named by no did.
	pub fn package_key(package: &PackageAddress) -> Result<Rkey> {
		UpstreamRecord::new(package.unpinned()).space_key()
	}

	/// The url of `method`, one about the account's own records.
	fn account_url(&self, method: &Nsid) -> Url {
		let url = self.url(method);
		match &self.package {
			Some(package) => url.with_param(Self::PACKAGE, package.as_str()),
			None => url,
		}
	}

	/// The records service of the package served at `host`, its did and
	/// [`SERVICE`](Self::SERVICE), ie
	/// `did:web:beetmania.beet.org#beet_records`.
	pub fn service(host: &str) -> SmolStr {
		format!("did:web:{}{}", host.replace(':', "%3A"), Self::SERVICE).into()
	}

	/// The records service at `host` as a person types it, ie
	/// `https://Todos.example/`.
	///
	/// ## Errors
	/// Errors where it is the address of no host.
	pub fn service_at(host: &str) -> Result<SmolStr> {
		let host = host
			.trim()
			.trim_start_matches("https://")
			.trim_end_matches('/')
			.to_lowercase();
		if !Self::is_host(&host) {
			bevybail!(
				"`{host}` is no address of a site: type one as \
				 `todos.example`"
			);
		}
		Self::service(&host).xok()
	}

	/// Whether `host` is one, a port with it or none.
	pub(crate) fn is_host(host: &str) -> bool {
		let (name, port) = host.split_once(':').unwrap_or((host, "443"));
		port.parse::<u16>().is_ok()
			&& name.split('.').all(|label| {
				!label.is_empty()
					&& !label.starts_with('-')
					&& !label.ends_with('-')
					&& label.chars().all(|letter| {
						letter.is_ascii_alphanumeric() || letter == '-'
					})
			})
	}

	/// The host whose records service `service` is, ie `beetmania.beet.org`,
	/// the inverse of [`service`](Self::service), `None` where it names none.
	pub fn host_of(service: &str) -> Option<SmolStr> {
		service
			.strip_suffix(Self::SERVICE)
			.and_then(|did| Did::parse(did).ok())?
			.web_host()
			.map(SmolStr::from)
	}

	/// The refusal a refused read or change answers, `403` with
	/// [`REFUSED`](Self::REFUSED) and the [`GrantRefusal`] beside its
	/// message.
	///
	/// ## Errors
	/// Errors where the refusal does not serialize.
	pub fn refusal(refusal: &GrantRefusal) -> Result<Response> {
		Response::with_json(&value!({
			"error": (Self::REFUSED),
			"message": (refusal.to_string()),
			"refusal": (Value::from_serde(refusal)?),
		}))?
		.with_status(StatusCode::FORBIDDEN)
		.xok()
	}

	/// The [`GrantRefusal`] a refusal's body holds ([`Self::refusal`]),
	/// `None` where `body` is no refusal.
	pub fn refusal_of(body: &str) -> Option<GrantRefusal> {
		Value::parse_json(body)
			.ok()
			.filter(|body| body["error"].as_str().ok() == Some(Self::REFUSED))
			.and_then(|body| body["refusal"].clone().into_serde().ok())
	}

	/// Name `client` in each read from here on ([`CLIENT`](Self::CLIENT)),
	/// this client's and every clone's.
	fn joined(&self, client: SmolStr) {
		*self
			.client
			.write()
			.unwrap_or_else(bevy::platform::sync::PoisonError::into_inner) =
			Some(client);
	}

	/// Name no client from here on, answering whether one was named.
	fn leave(&self) -> bool {
		self.client
			.write()
			.unwrap_or_else(bevy::platform::sync::PoisonError::into_inner)
			.take()
			.is_some()
	}

	/// Whether reads name a client.
	fn is_joined(&self) -> bool {
		self.client
			.read()
			.unwrap_or_else(bevy::platform::sync::PoisonError::into_inner)
			.is_some()
	}

	/// The url reading `collection` by `method`, for the client joined.
	fn read_url(&self, method: &Nsid, collection: &Nsid) -> Url {
		let url = self
			.url(method)
			.with_param("collection", collection.as_str());
		let client = self
			.client
			.read()
			.unwrap_or_else(bevy::platform::sync::PoisonError::into_inner);
		match client.as_ref() {
			Some(client) => url.with_param(Self::CLIENT, client.as_str()),
			None => url,
		}
	}

	/// The url of `method` below the mount.
	fn url(&self, method: &Nsid) -> Url {
		let mut path = self.base.path().clone();
		path.push(SmolStr::from(method.as_str()));
		Url::new(
			self.base.scheme().clone(),
			self.base.authority().map(SmolStr::from),
			path,
			default(),
			None,
		)
	}

	/// The answer to `request`, a refusal raised as the typed
	/// [`GrantRefusal`].
	async fn exchange(&self, request: Request) -> Result<Response> {
		let response = (self.send)(request).await.map_err(|err| {
			// a refusal the next sign in mends, told apart by its type
			match ServiceUngranted::of(&err).is_some() {
				true => err,
				false => bevyhow!(
					"the records at {} answered no request: {err}",
					self.describe
				),
			}
		})?;
		if response.status() == StatusCode::FORBIDDEN {
			let err = response.into_error().await;
			return match Self::refusal_of(&err.message) {
				Some(refusal) => Err(refusal.into()),
				None => Err(err.from_xrpc().into()),
			};
		}
		if response.status().is_ok() {
			return response.xok();
		}
		let err = response.into_error().await.from_xrpc();
		let why = match err.status_code == StatusCode::NOT_FOUND {
			true => {
				", so the package serves no such records there \
				 (`<ServeRecords/>`)"
			}
			false => "",
		};
		bevybail!(
			"the records at {} refused the request: {err}{why}",
			self.describe
		)
	}

	/// The record at `key` of `collection`, `None` where none is held.
	///
	/// ## Errors
	/// Errors with the [`GrantRefusal`] of a read the caller holds no grant
	/// for, and where the route answers no record.
	pub async fn get(
		&self,
		collection: &Nsid,
		key: &Rkey,
	) -> Result<Option<StoredRecord>> {
		let reply = self
			.exchange(
				Request::get(
					self.read_url(&Self::GET_RECORD, collection)
						.with_param("rkey", key.as_str()),
				)
				.with_accept(MediaType::Json),
			)
			.await?
			.json::<RecordReply>()
			.await?;
		self.learn(collection, reply.member, [(key, reply.record.as_ref())]);
		reply.record.xok()
	}

	/// The account this client's calls go through, `None` for anyone's.
	pub fn account(&self) -> Option<&Did> { self.account.as_ref() }

	/// Who the package's server knows this client's calls of `collection`
	/// by: the account it answered, else the one the calls go through.
	pub fn caller(&self, collection: &Nsid) -> Caller {
		self.known_records()
			.members
			.get(collection)
			.and_then(|member| member.as_ref())
			.map(|member| &member.did)
			.or(self.account.as_ref())
			.map(|account| Caller::Account(account.clone()))
			.unwrap_or(Caller::Anonymous)
	}

	/// Who the package's server knows a read of `collection` by: this client's
	/// [`caller`](Self::caller), or nobody where its account was asked for no
	/// reading of the package's records.
	pub fn reader(&self, collection: &Nsid) -> Caller {
		match self.reads_as_anyone {
			true => Caller::Anonymous,
			false => self.caller(collection),
		}
	}

	/// Check that the account read as is still here.
	///
	/// ## Errors
	/// Errors where it is not ([`OriginRecords::forget`]).
	fn check_here(&self) -> Result {
		if self.is_forgotten.load(Ordering::Relaxed) {
			bevybail!(
				"{} is asked for no more, the account gone from here",
				self.describe
			);
		}
		OK
	}

	fn known_records(
		&self,
	) -> bevy::platform::sync::RwLockWriteGuard<'_, KnownRecords> {
		self.known
			.write()
			.unwrap_or_else(bevy::platform::sync::PoisonError::into_inner)
	}

	/// What the server answered beside the record at `key` of `collection`
	/// as it was last read, listed or changed, or beside any of them where
	/// `None`, asked now where it has not been.
	///
	/// ## Errors
	/// Errors as [`get`](Self::get) and [`page`](Self::page) do, and where it
	/// would ask for an account that is here no more.
	pub async fn known(
		&self,
		collection: &Nsid,
		key: Option<&Rkey>,
	) -> Result<KnownRecord> {
		let known = || {
			let known = self.known_records();
			let member = known.members.get(collection)?.clone();
			let (author, labels) = match key {
				Some(key) => known
					.records
					.get(&(collection.clone(), key.clone()))?
					.clone(),
				None => default(),
			};
			KnownRecord {
				author,
				labels,
				member,
			}
			.xsome()
		};
		if let Some(known) = known() {
			return Ok(known);
		}
		self.check_here()?;
		match key {
			Some(key) => {
				self.get(collection, key).await?;
			}
			None => {
				self.page(collection, None).await?;
			}
		}
		known().unwrap_or_default().xok()
	}

	/// Keep what the server answered beside `records` of `collection`.
	fn learn<'a>(
		&self,
		collection: &Nsid,
		member: Option<MemberAccess>,
		records: impl IntoIterator<Item = (&'a Rkey, Option<&'a StoredRecord>)>,
	) {
		let mut known = self.known_records();
		known.members.insert(collection.clone(), member);
		for (key, record) in records {
			known.records.insert(
				(collection.clone(), key.clone()),
				record
					.map(|record| {
						(record.author.clone(), record.labels.clone())
					})
					.unwrap_or_default(),
			);
		}
	}

	/// The page of `collection`'s records after `cursor`.
	///
	/// ## Errors
	/// Errors as [`get`](Self::get) does.
	pub async fn page(
		&self,
		collection: &Nsid,
		cursor: Option<&Rkey>,
	) -> Result<RecordsPage> {
		let mut url = self.read_url(&Self::LIST_RECORDS, collection);
		if let Some(cursor) = cursor {
			url = url.with_param("cursor", cursor.as_str());
		}
		let page = self
			.exchange(Request::get(url).with_accept(MediaType::Json))
			.await?
			.json::<RecordsPage>()
			.await?;
		self.learn(
			collection,
			page.member.clone(),
			page.records
				.iter()
				.map(|record| (&record.key, Some(record))),
		);
		page.xok()
	}

	/// Send `ops` to the record at `key` of `collection` as one change,
	/// named by `token` so a retry changes it once, answering the record
	/// made, `None` once deleted or where the caller may not read it.
	///
	/// ## Errors
	/// Errors with the [`GrantRefusal`] of an op the caller holds no grant
	/// for, and where the server refuses the change.
	pub async fn change(
		&self,
		collection: &Nsid,
		key: &Rkey,
		ops: &[RecordOp],
		token: Option<Uuid>,
	) -> Result<Option<StoredRecord>> {
		let mut change = RecordChange::new(ops.to_vec());
		change.token = token;
		let reply = self
			.exchange(
				Request::post(
					self.url(&Self::CHANGE_RECORD)
						.with_param("collection", collection.as_str())
						.with_param("rkey", key.as_str()),
				)
				.with_body(MediaType::Json.serialize(&change)?)
				.with_content_type(MediaType::Json)
				.with_accept(MediaType::Json),
			)
			.await?
			.json::<RecordReply>()
			.await?;
		self.learn(collection, reply.member, [(key, reply.record.as_ref())]);
		reply.record.xok()
	}

	/// Tell the account's runtime what this device changed, answering what
	/// changed there since it last asked ([`RuntimeRecords::sync`]).
	///
	/// ## Errors
	/// Errors where the client is no account's, and where the runtime cannot
	/// be reached or refuses the call.
	pub async fn sync_records(
		&self,
		request: &RuntimeSyncRequest,
	) -> Result<RuntimeSyncReply> {
		self.exchange(
			Request::post(self.account_url(&Self::SYNC_RECORDS))
				.with_body(MediaType::Json.serialize(request)?)
				.with_content_type(MediaType::Json)
				.with_accept(MediaType::Json),
		)
		.await?
		.json::<RuntimeSyncReply>()
		.await
	}

	/// Ask the account's runtime what it is to the account's records, or to
	/// do its part of moving them ([`RuntimeRecords::manage`]).
	///
	/// ## Errors
	/// Errors where the client is no account's, and where the runtime cannot
	/// be reached or refuses the call.
	pub async fn manage_runtime(
		&self,
		verb: &RuntimeOp,
	) -> Result<RuntimeOpReply> {
		self.exchange(
			Request::post(self.account_url(&Self::MANAGE_RUNTIME))
				.with_body(MediaType::Json.serialize(verb)?)
				.with_content_type(MediaType::Json)
				.with_accept(MediaType::Json),
		)
		.await?
		.json::<RuntimeOpReply>()
		.await
	}

	/// Call `method`, one of the package's own xrpc methods beside the
	/// records', ie an account's action (`PartitionAction::Account`), with
	/// `body` as json.
	///
	/// ## Errors
	/// Errors where the package cannot be reached or refuses the call.
	pub async fn call(&self, method: &Nsid, body: &Value) -> Result<Response> {
		self.exchange(
			Request::post(self.url(method))
				.with_body(MediaType::Json.serialize(body)?)
				.with_content_type(MediaType::Json)
				.with_accept(MediaType::Json),
		)
		.await
	}

	/// Write `commit`'s document as a file of the package, its author's
	/// commit through the source launch serving these records.
	///
	/// ## Errors
	/// Errors where the records are served by no source launch, the caller
	/// is no author on its machine, or the launch refuses the file.
	pub async fn commit_file(&self, commit: &FileCommit) -> Result {
		self.exchange(
			Request::post(self.url(&Self::COMMIT_FILE))
				.with_body(MediaType::Json.serialize(commit)?)
				.with_content_type(MediaType::Json),
		)
		.await?;
		OK
	}

	/// The refusal of a write through the table interface.
	fn refuse_write(&self) -> BevyError {
		bevyhow!(
			"a visitor changes its package's records by verb, through \
			 `Records`, never by writing rows to {}",
			self.describe
		)
	}
}

impl StoreBackend for RecordsClient {
	fn id(&self) -> &'static str { "records" }
	fn describe(&self) -> String { self.describe.to_string() }
	fn region(&self) -> Option<String> { None }
	fn store_exists(&self) -> SendBoxedFuture<Result<bool>> {
		Box::pin(async { Ok(true) })
	}
	fn store_create(&self) -> SendBoxedFuture<Result> { Box::pin(async { OK }) }
	fn store_remove(&self) -> SendBoxedFuture<Result> {
		let refusal = self.refuse_write();
		Box::pin(async move { Err(refusal) })
	}
}

impl TableProvider for RecordsClient {
	fn box_clone_table(&self) -> Box<dyn TableProvider> {
		Box::new(self.clone())
	}

	fn partition(&self, id: &PartitionId) -> Result<Box<dyn TableProvider>> {
		bevybail!("the records at {} keep no partition `{id}`", self.describe)
	}

	fn supports(&self, _capability: Capability) -> bool { false }

	fn get_row(
		&self,
		table: &TableSpec,
		key: &TableKey,
	) -> SendBoxedFuture<Result<Option<StoredRow>>> {
		let (this, table, key) = (self.clone(), table.clone(), key.clone());
		Box::pin(async move {
			let collection = Nsid::parse(&table.name)?;
			this.get(&collection, &Rkey::parse(key.as_str())?)
				.await?
				.map(|record| record.into_row(&collection))
				.transpose()
		})
	}

	fn put_row(
		&self,
		_table: &TableSpec,
		_row: StoredRow,
		_precondition: Precondition,
	) -> SendBoxedFuture<Result> {
		let refusal = self.refuse_write();
		Box::pin(async move { Err(refusal) })
	}

	fn remove_row(
		&self,
		_table: &TableSpec,
		_key: &TableKey,
		_precondition: Precondition,
	) -> SendBoxedFuture<Result> {
		let refusal = self.refuse_write();
		Box::pin(async move { Err(refusal) })
	}

	fn apply(&self, _writes: Vec<TableWrite>) -> SendBoxedFuture<Result> {
		let refusal = self.refuse_write();
		Box::pin(async move { Err(refusal) })
	}

	fn tables(&self) -> SendBoxedFuture<Result<Vec<SmolStr>>> {
		let describe = self.describe.clone();
		Box::pin(async move {
			bevybail!("the records at {describe} list no tables")
		})
	}

	/// A forward scan of a collection, a page of the route's at a time,
	/// its bounds and limit applied here.
	fn scan_rows(
		&self,
		table: &TableSpec,
		scan: Scan,
	) -> SendBoxedFuture<Result<ScanPage>> {
		let (this, table) = (self.clone(), table.clone());
		Box::pin(async move {
			if scan.reverse {
				bevybail!(
					"the records at {} scan forward alone",
					this.describe
				);
			}
			let collection = Nsid::parse(&table.name)?;
			let scan = scan.after_key_cursor();
			// start after a bound the route cannot be told
			let mut cursor = match &scan.start {
				core::ops::Bound::Excluded(key) => {
					Some(Rkey::parse(key.as_str())?)
				}
				_ => None,
			};
			let mut rows = Vec::new();
			loop {
				// its account may go between one page and the next
				this.check_here()?;
				let page = this.page(&collection, cursor.as_ref()).await?;
				for record in page.records {
					let key = TableKey::from(record.key.as_str());
					if !scan.contains(&key) {
						continue;
					}
					if scan.limit.is_some_and(|limit| rows.len() >= limit) {
						let cursor = rows.last().map(|row: &StoredRow| {
							ScanCursor::new(row.key().as_str())
						});
						return ScanPage { rows, cursor }.xok();
					}
					rows.push(record.into_row(&collection)?);
				}
				match page.cursor {
					Some(next) => cursor = Some(next),
					None => return ScanPage { rows, cursor: None }.xok(),
				}
			}
		})
	}

	fn scan_index(
		&self,
		_table: &TableSpec,
		index: &TableIndex,
		_scan: IndexScan,
	) -> SendBoxedFuture<Result<ScanPage>> {
		let refusal = TableError::unsupported(self, Capability::Indexes);
		let _ = index;
		Box::pin(async move { Err(refusal.into()) })
	}
}

/// A records service the account's sign in did not say this package may call
/// as it, ie one the user moved their records to on another device: asked for
/// by the next sign in.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("sign in again to let this package reach `{0}` for you")]
pub struct ServiceUngranted(
	/// The service, its did and `#fragment`.
	pub SmolStr,
);

impl ServiceUngranted {
	/// The refusal `err` is, `None` for any other error.
	pub fn of(err: &BevyError) -> Option<&Self> { err.downcast_ref() }
}

#[cfg(all(
	test,
	feature = "pds_host",
	feature = "server",
	feature = "ureq",
	not(target_arch = "wasm32")
))]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	fn did() -> Did { Did::parse("did:plc:hosthosthosthosthosthost").unwrap() }

	/// A signed-in visitor's client calls through its PDS, which proxies
	/// the call to the package's records service under a token its
	/// account's key signed, so the service knows the account calling.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn calls_through_the_account_pds() {
		let host = TestPds::spawn(did()).await;
		let service = RecordsClient::service("beetmania.beet.org");
		// the package's records service, answering the account it verified
		let resolver = host.resolver();
		let verifies = service.clone();
		let endpoint = HttpServer::spawn_test(exchange_ext::handler_async(
			move |request: Request| {
				let (resolver, service) = (resolver.clone(), verifies.clone());
				async move {
					let lxm = Nsid::parse(request.url().path().last().unwrap())
						.unwrap();
					let token = request
						.headers()
						.first_raw("authorization")
						.and_then(|value| value.strip_prefix("Bearer "))
						.unwrap_or_default()
						.to_string();
					let auth = ServiceAuth::verify(
						&token,
						&service,
						&lxm,
						&resolver,
						Timestamp::now(),
					)
					.await
					.unwrap();
					Response::with_json(&RecordReply {
						record: Some(StoredRecord {
							key: Rkey::SELF,
							value: value!({ "text": "hi" }),
							author: Some(auth.iss),
							labels: Vec::new(),
						}),
						member: None,
					})
					.unwrap()
				}
			},
		))
		.await;
		host.add_service(&service, &endpoint);
		let (pds, _) = host.pds(&host.login().await);
		pds.proxies(&service).xpect_true();
		RecordsClient::through(pds, service)
			.get(&nsid!("org.beet.beetmania.message"), &Rkey::SELF)
			.await
			.unwrap()
			.unwrap()
			.author
			.xpect_eq(Some(did()));
	}

	/// What a package shows everyone is read as anyone does where its user
	/// was asked for no reading of its records, their own calls still theirs.
	///
	/// REGRESSION: a page of a package keeping its users' records with its
	/// runtime, and sharing none, read its package's patches as its user, which
	/// their PDS refused to send.
	#[beet_core::test(timeout_ms = 30_000)]
	async fn reads_as_anyone_what_it_may_not_as_itself() {
		let host = TestPds::spawn(did()).await;
		let session = host.login().await;
		let service = RecordsClient::service("beetmania.beet.org");
		let origin = OriginRecords::new(
			RecordsClient::http("http://localhost:1/xrpc").unwrap(),
		)
		.with_service(service.clone());
		for (method, reads) in [
			(RecordsClient::SYNC_RECORDS, false),
			(RecordsClient::LIST_RECORDS, true),
		] {
			let scope = AtprotoOAuth::rpc_scope(&method, &service);
			let account = Pds::new(host.xrpc(&session).with_granted(scope));
			let (store, client) = origin.account(&account);
			client.account().xpect_eq(Some(&did()));
			store.same(origin.store()).xpect_eq(!reads);
			client.reads_as_anyone.xpect_eq(!reads);
			origin.forget(&did());
		}
	}

	/// An account its package's server refuses holds nothing there, which is
	/// its answer and no failure.
	#[beet_core::test]
	async fn an_account_refused_holds_nothing() {
		let tasks = nsid!("org.beet.beetmania.task");
		let refusal = GrantRefusal {
			collection: tasks.clone(),
			key: Rkey::SELF,
			verb: RecordVerb::Read,
			field: None,
			caller: Caller::Account(did()),
			kind: GrantRefusalKind::NotHeld {
				holders: vec![Grantee::Members],
			},
		};
		let client = RecordsClient {
			account: Some(did()),
			..RecordsClient::new("records:test", move |_| {
				let refusal = RecordsClient::refusal(&refusal);
				Box::pin(async move { refusal })
			})
		};
		let mut decl = CollectionDecl::table(
			tasks.clone(),
			RecordKeyKind::Tid,
			ValueSchema::Any,
		)
		.with_grant(RecordVerb::Read, [Grantee::Members])
		.with_grant(RecordVerb::Create, [Grantee::Members]);
		decl.owner = Owner::Package;
		Records::user(TableStore::new(InMemoryTableStore::new()))
			.with_package(TableStore::new(client.clone()))
			.with_package_client(client)
			.with_collections(&Collections(vec![decl]))
			.user_holds(&tasks, None, RecordVerb::Create, None)
			.await
			.unwrap()
			.xpect_false();
	}
}
