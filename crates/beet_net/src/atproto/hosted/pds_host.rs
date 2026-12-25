//! [`PdsHost`]: a PDS of many accounts.
use super::account_mail::AccountPerson;
use crate::prelude::*;
use alloc::sync::Arc;
use beet_core::prelude::*;
use sha2::Digest;
use std::sync::Mutex;

/// A PDS: accounts, each a partition of one [`TableStore`] with its files in
/// a [`BlobStore`], and beside them the host's own partition of who is here
/// and what the network was told ([`EventLog`]). It answers every
/// `com.atproto.*` call a client, a relay or another host makes of one
/// ([`answer`](Self::answer)), over whatever serves it (`<ServePds/>`).
///
/// **An account's partition is the truth of it.** Its keys, sign ins,
/// records and what it owes others are rows beside each other, so a write
/// and everything it causes land together. What the account then owes, an
/// event for the network or news of a space, is handed on by
/// [`settle`](Self::settle) and struck off once taken, each step safe to do
/// twice, so a host stopped anywhere carries on where it was.
///
/// **What a stranger hears is kept first.** Neither the network nor another
/// account is told of a write until its store holds it beyond this machine
/// ([`TableStore::kept`]).
#[derive(Clone)]
pub struct PdsHost {
	options: Arc<PdsHostOptions>,
	log: EventLog,
	pub(super) memory: Arc<HostMemory>,
}

/// What a [`PdsHost`] is made of.
pub struct PdsHostOptions {
	/// Its public address, ie `https://pds.example`.
	pub url: SmolStr,
	/// The domains it gives handles beneath, ie `pds.example`.
	pub handle_domains: Vec<SmolStr>,
	/// Where its rows are, each account a partition.
	pub rows: TableStore,
	/// Where its files are, each account's beneath its did.
	pub files: BlobStore,
	/// What seals its accounts' keys.
	pub secret: HostSecret,
	/// The key it changes its accounts' dids with.
	pub signer: PlcSigner,
	/// Where a did is resolved, and a `did:plc` changed.
	pub resolver: DidResolver,
	/// How a handle beneath no domain of its own is resolved.
	pub handles: HandleResolver,
	/// Where a lexicon's name is looked up, for the permissions an app asks
	/// for by one.
	pub dns: DohResolver,
	/// The kinds of space it keeps.
	pub policies: SpacePolicies,
	/// What an account given none of its own may use.
	pub limits: PdsLimits,
	/// Whether an account needs an invitation to begin here.
	pub invite_only: bool,
	/// The relays told there is something here to read.
	pub relays: Vec<SmolStr>,
	/// The service, a did and `#fragment`, that a call this host does not
	/// have is passed on to where it names none, ie an app's view of the
	/// network.
	pub proxy: Option<SmolStr>,
	/// The collections it keeps out of every public repo.
	pub private: PrivateCollections,
	/// How accounts are signed in to.
	pub logins: AccountLogins,
	/// What keeps a password chosen here, `None` for a host with none.
	pub passwords: Option<PasswordVerifier>,
	/// What carries the codes it sends, `None` for a host that sends none.
	pub mail: Option<MailSender>,
	/// How it hosts atmosphere groups, `None` where it does not.
	pub groups: Option<GroupHost>,
}

impl PdsHostOptions {
	/// A host at `url`, its rows and files in `rows` and `files`, sealing
	/// with `secret` and changing dids with `signer`, giving handles beneath
	/// its own name to anyone who asks.
	pub fn new(
		url: &str,
		rows: TableStore,
		files: BlobStore,
		secret: HostSecret,
		signer: PlcSigner,
	) -> Self {
		let domain = Url::parse(url)
			.ok()
			.and_then(|url| url.authority().map(str::to_string))
			.and_then(|name| name.split(':').next().map(SmolStr::new));
		Self {
			url: url.into(),
			handle_domains: domain.into_iter().collect(),
			rows,
			files,
			secret,
			signer,
			resolver: default(),
			handles: default(),
			dns: default(),
			policies: default(),
			limits: default(),
			invite_only: false,
			relays: Vec::new(),
			proxy: None,
			private: default(),
			logins: default(),
			passwords: None,
			mail: None,
			groups: None,
		}
	}

	/// Sign people in by a password, kept by `verifier`.
	pub fn keep_passwords(&mut self, verifier: PasswordVerifier) {
		self.logins.add(PasswordLogin(verifier.clone()));
		self.passwords = Some(verifier);
	}
}

/// What a host holds in memory: caches, and what it refuses to see twice
/// within minutes. Nothing here is missed after a restart.
#[derive(Default)]
pub(super) struct HostMemory {
	/// Each account's keys, opened.
	pub keys: Mutex<HashMap<Did, Arc<AccountKeys>>>,
	/// Documents of dids hosted elsewhere, and when each was read.
	documents: Mutex<HashMap<Did, (DidDocument, Timestamp)>>,
	/// What each app says of itself, and when it was read.
	pub clients: Mutex<HashMap<SmolStr, (OAuthClientMetadata, Timestamp)>>,
	/// Each permission set read, and when it was.
	pub sets: Mutex<HashMap<SmolStr, (Value, Timestamp)>>,
	/// The ids of proofs and assertions seen.
	pub seen: Mutex<SeenIds>,
	/// The minute since the epoch, and what apps asked in it.
	pub asked: Mutex<(i64, u32)>,
	/// The addresses a new password was asked for by and not yet written to.
	pub resets: Mutex<Vec<MailAddress>>,
	/// The accounts written to since they were last settled.
	pub unsettled: Mutex<HashSet<Did>>,
	/// When each account written to lately was noted as [`HostedDue`].
	pub noted: Mutex<HashMap<Did, Timestamp>>,
	/// The groups being taken in just now, one try at a time.
	pub copying: Mutex<HashSet<Did>>,
	/// When the relays were last told of this host.
	pub crawled: Mutex<Option<Timestamp>>,
	/// How many windows ahead of the clock its nonces are.
	pub nonce_shift: core::sync::atomic::AtomicU64,
}

/// The two keys an account's host holds for it.
#[derive(Clone)]
pub struct AccountKeys {
	/// Its `#atproto` key, which signs its repo and speaks for it.
	pub signing: Es256Key,
	/// Its `#atproto_kem` key, which its spaces' readers encapsulate to.
	pub kem: p256::SecretKey,
}

impl AccountKeys {
	/// Two new keys.
	pub fn generate() -> Result<Self> {
		Self {
			signing: Es256Key::generate()?,
			kem: SpaceKem::generate()?,
		}
		.xok()
	}

	/// Both public halves as a did names them.
	pub fn verification_methods(
		&self,
	) -> alloc::collections::BTreeMap<SmolStr, SmolStr> {
		[
			(
				PlcOperation::SIGNING.into(),
				DidKey::of(&self.signing).to_string().into(),
			),
			(
				PlcOperation::KEM.into(),
				DidKey::new(self.kem.public_key()).to_string().into(),
			),
		]
		.into()
	}
}

/// An account's keys as its partition keeps them, sealed with the host's
/// secret.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
pub struct HostedKeys {
	signing: Value,
	kem: Value,
}

impl HostedKeys {
	/// The key of the one row.
	pub const KEY: &'static str = "self";

	pub(super) fn seal(
		secret: &HostSecret,
		did: &Did,
		keys: &AccountKeys,
	) -> Result<Self> {
		let seal = |key: &[u8]| -> Result<Value> {
			Value::Bytes(secret.seal(
				HostSecretUse::AccountKey,
				did.as_str(),
				key,
			)?)
			.xok()
		};
		Self {
			signing: seal(&Es256Key::decode(&keys.signing.secret())?)?,
			kem: seal(&keys.kem.to_bytes())?,
		}
		.xok()
	}

	fn open(&self, secret: &HostSecret, did: &Did) -> Result<AccountKeys> {
		let open = |sealed: &Value| {
			secret.open(
				HostSecretUse::AccountKey,
				did.as_str(),
				sealed.as_bytes()?,
			)
		};
		AccountKeys {
			signing: Es256Key::from_secret(&Es256Key::encode(&open(
				&self.signing,
			)?))?,
			kem: p256::SecretKey::from_slice(&open(&self.kem)?)?,
		}
		.xok()
	}
}

impl TableStoreRow for HostedKeys {
	fn table_name() -> SmolStr { "pds_keys".into() }
	fn key(&self) -> TableKey { Self::KEY.into() }
}

impl core::fmt::Debug for PdsHost {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.debug_struct("PdsHost")
			.field("url", &self.options.url)
			.field("rows", &self.options.rows.describe())
			.finish_non_exhaustive()
	}
}

impl PdsHost {
	/// The partition the host keeps for itself.
	pub const PARTITION: &'static str = "host";
	/// How long another host's word on a did is taken without asking again.
	const DOCUMENT_AGE: Duration = Duration::from_mins(10);

	/// The host `options` describe.
	pub fn new(mut options: PdsHostOptions) -> Result<Self> {
		options.url = options.url.trim_end_matches('/').into();
		Self {
			log: EventLog::new(options.rows.partition(Self::PARTITION)?),
			options: Arc::new(options),
			memory: default(),
		}
		.xok()
	}

	/// Its public address.
	pub fn url(&self) -> &str { &self.options.url }

	/// What it is made of.
	pub fn options(&self) -> &PdsHostOptions { &self.options }

	/// Everything it tells the network.
	pub fn log(&self) -> &EventLog { &self.log }

	/// The host's own rows: its accounts, their handles and its events.
	pub fn rows(&self) -> &TableStore { self.log.rows() }

	/// The did it is as a service, `did:web:` and its address.
	pub fn did(&self) -> Result<Did> {
		let url = Url::parse(self.url())?;
		let Some(authority) = url.authority() else {
			bevybail!("a PDS at `{}` has no address", self.url());
		};
		Did::parse(&format!("did:web:{}", authority.replace(':', "%3A")))
	}

	pub(super) fn outbound(&self) -> Outbound { Outbound::of(self.url()) }

	pub(super) fn directory(&self) -> PlcDirectory {
		PlcDirectory::new(&self.options.resolver.plc_directory)
	}

	/// The account `did`, its keys opened.
	///
	/// ## Errors
	/// Errors with `RepoNotFound` where it was never one of this host's.
	pub async fn account(&self, did: &Did) -> Result<HostedPds> {
		let keys = self.keys(did).await?;
		self.with_keys(did, &keys)
	}

	/// The keys of the account `did`.
	pub async fn keys(&self, did: &Did) -> Result<Arc<AccountKeys>> {
		if let Some(keys) = lock(&self.memory.keys).get(did).cloned() {
			return Ok(keys);
		}
		// asked of the host's own rows first, so a did it never held opens
		// no partition
		self.listing(did).await?;
		let Some(sealed) = self
			.partition(did)?
			.table::<HostedKeys>()
			.get(HostedKeys::KEY)
			.await?
		else {
			return Err(Self::no_account(did));
		};
		let keys = Arc::new(sealed.open(&self.options.secret, did)?);
		lock(&self.memory.keys).insert(did.clone(), keys.clone());
		keys.xok()
	}

	/// Hold the keys of `did` no longer, its account deleted.
	pub(super) fn forget_keys(&self, did: &Did) {
		lock(&self.memory.keys).remove(did);
	}

	/// The listing of the account `did`, one of this host's.
	pub async fn listing(&self, did: &Did) -> Result<HostedListing> {
		self.rows()
			.table::<HostedListing>()
			.get(did.as_str())
			.await?
			.ok_or_else(|| Self::no_account(did))
	}

	/// The account `name` is, a did or a handle.
	pub async fn find(&self, name: &str) -> Result<Did> {
		if name.starts_with("did:") {
			let did = Did::parse(name)?;
			return self.listing(&did).await?.did.xok();
		}
		let handle = name.trim_start_matches('@').to_ascii_lowercase();
		self.rows()
			.table::<HostedHandle>()
			.get(handle.as_str())
			.await?
			.map(|row| row.did)
			.ok_or_else(|| {
				PdsRefusal::new(
					"RepoNotFound",
					format!("`{handle}` is no account of this host"),
				)
				.into()
			})
	}

	fn no_account(did: &Did) -> BevyError {
		PdsRefusal::new(
			"RepoNotFound",
			format!("{did} is no account of this host"),
		)
		.into()
	}

	pub(super) fn partition(&self, did: &Did) -> Result<TableStore> {
		self.options.rows.partition(did.as_str())
	}

	fn with_keys(&self, did: &Did, keys: &AccountKeys) -> Result<HostedPds> {
		HostedPds::new(
			did.clone(),
			self.partition(did)?,
			self.options.files.clone(),
			keys.signing.clone(),
		)
		.with_policies(self.options.policies.clone())
		.with_limits(self.options.limits.clone())
		.with_private(self.options.private.clone())
		.xok()
	}

	/// The key `did` signs with: this host's own word on an account active
	/// here, its document's on any other. `fresh` asks for the document
	/// again.
	pub(super) async fn signing_key(
		&self,
		did: &Did,
		fresh: bool,
	) -> Result<AccountKey> {
		if self.is_open(did).await? {
			return AccountKey::P256(
				self.keys(did).await?.signing.public_key(),
			)
			.xok();
		}
		self.document(did, fresh).await?.signing_key()
	}

	/// The document `did` resolves to, one read within minutes taken again
	/// unless `fresh`.
	pub(super) async fn document(
		&self,
		did: &Did,
		fresh: bool,
	) -> Result<DidDocument> {
		let now = Timestamp::now();
		if !fresh
			&& let Some((document, read)) =
				lock(&self.memory.documents).get(did)
			&& now < *read + Self::DOCUMENT_AGE
		{
			return document.clone().xok();
		}
		let document = self.options.resolver.resolve(did).await?;
		self.know(document.clone(), now);
		document.xok()
	}

	/// Take `document` as read at `read`.
	pub(crate) fn know(&self, document: DidDocument, read: Timestamp) {
		let mut documents = lock(&self.memory.documents);
		if documents.len() >= HostMemory::MOST_READ {
			documents.clear();
		}
		documents.insert(document.id.clone(), (document, read));
	}

	/// Where `service`, a did and `#fragment`, answers.
	pub(super) async fn service_endpoint(
		&self,
		service: &str,
	) -> Result<SmolStr> {
		let Some((did, fragment)) = service.split_once('#') else {
			return Err(PdsRefusal::invalid(format!(
				"`{service}` names no service of its did"
			))
			.into());
		};
		self.document(&Did::parse(did)?, false)
			.await?
			.service
			.into_iter()
			.find(|service| service.id.rsplit('#').next() == Some(fragment))
			.map(|service| {
				service.service_endpoint.trim_end_matches('/').into()
			})
			.ok_or_else(|| {
				PdsRefusal::invalid(format!(
					"the document of {did} names no service `#{fragment}`"
				))
				.into()
			})
	}

	/// Begin an account: `handle` claimed and its did issued, its keys made
	/// here. `rotation_keys` are the person's own, each a `did:key`, ahead of
	/// this host's, so they can undo whatever it does to their did.
	///
	/// Its keys are kept before its did is told to the directory, so a host
	/// stopped partway finishes it later ([`finish`](Self::finish)) and never
	/// holds a did whose keys are lost.
	///
	/// ## Errors
	/// Errors where the handle is taken or no name this host gives.
	pub async fn create_account(
		&self,
		handle: &str,
		rotation_keys: Vec<SmolStr>,
	) -> Result<Did> {
		self.create_account_of(handle, rotation_keys, default())
			.await
	}

	/// [`create_account`](Self::create_account), `person` able to enter it
	/// from the first.
	pub(super) async fn create_account_of(
		&self,
		handle: &str,
		rotation_keys: Vec<SmolStr>,
		person: AccountPerson,
	) -> Result<Did> {
		let handle = self.check_handle(handle)?;
		for key in &rotation_keys {
			AccountKey::parse(key)?;
		}
		let keys = AccountKeys::generate()?;
		let signer = &self.options.signer;
		let genesis = PlcOperation {
			r#type: PlcOperation::TYPE.into(),
			rotation_keys: rotation_keys
				.into_iter()
				.chain([signer.did_key()])
				.collect(),
			verification_methods: keys.verification_methods(),
			also_known_as: vec![format!("at://{handle}").into()],
			services: self.services(),
			prev: None,
			sig: None,
		}
		.sign(signer)
		.await?;
		let did = genesis.genesis_did()?;
		let arrival = HostedArrival {
			genesis: Some(genesis),
			..self.arrival(&did, &keys)?
		};
		self.begin(&handle, arrival, person).await?;
		did.xok()
	}

	/// Take in an account arriving from another host under the did it has:
	/// deactivated, so its owner alone fills it, until they name this host in
	/// their did and activate it.
	///
	/// ## Errors
	/// Errors where the handle is taken, or neither a name this host gives
	/// nor one resolving to `did`.
	pub(super) async fn adopt_account(
		&self,
		did: &Did,
		handle: &str,
		person: AccountPerson,
	) -> Result {
		let handle = self.check_handle_of(did, handle).await?;
		let arrival = self.arrival(did, &AccountKeys::generate()?)?;
		self.begin(&handle, arrival, person).await
	}

	/// The account `did` arriving here with a did of its own, under `keys`.
	pub(super) fn arrival(
		&self,
		did: &Did,
		keys: &AccountKeys,
	) -> Result<HostedArrival> {
		HostedArrival {
			did: did.clone(),
			keys: HostedKeys::seal(&self.options.secret, did, keys)?,
			genesis: None,
			group: None,
			replaces: false,
			login: None,
			email: None,
		}
		.xok()
	}

	/// Claim an account's did, handle and address, its keys and how it is
	/// entered beside the claim, then make it.
	///
	/// ## Errors
	/// Errors with [`PENDING`](Self::PENDING) where it is claimed and could
	/// not be made at once.
	pub(super) async fn begin(
		&self,
		handle: &str,
		arrival: HostedArrival,
		person: AccountPerson,
	) -> Result {
		let did = &arrival.did.clone();
		let rows = self.rows();
		let listings = rows.table::<HostedListing>();
		let held = listings.get_with_cid(did.as_str()).await?;
		if held.as_ref().is_some_and(|(listing, _)| {
			listing.status != AccountStatus::Deleted && !arrival.replaces
		}) {
			return Err(PdsRefusal::new(
				"AlreadyExists",
				format!(
					"{did} is an account of this host already, sign in to it"
				),
			)
			.into());
		}
		// one come back takes the name it had here
		let handles = rows.table::<HostedHandle>();
		let name = match handles.get_with_cid(handle).await? {
			Some((row, cid)) if row.did == *did => Precondition::Matches(cid),
			_ => Precondition::Absent,
		};
		let mut writes = vec![
			handles.put_write(
				HostedHandle {
					handle: handle.into(),
					did: did.clone(),
				},
				name,
			)?,
			rows.table::<HostedArrival>().put_write(
				HostedArrival {
					group: person.group,
					login: person.login,
					email: self.seal_email(did, &person.email)?.xsome(),
					..arrival
				},
				Precondition::Any,
			)?,
			listings.put_write(
				HostedListing {
					did: did.clone(),
					handle: Some(handle.into()),
					status: AccountStatus::Deactivated,
					created: Timestamp::now(),
					head: None,
					// what was told of it before it left is told still
					numbered: held.as_ref().and_then(|(old, _)| old.numbered),
				},
				match &held {
					Some((_, cid)) => Precondition::Matches(cid.clone()),
					None => Precondition::Absent,
				},
			)?,
		];
		if let Some(old) = held
			.and_then(|(listing, _)| listing.handle)
			.filter(|old| old != handle)
		{
			writes.push(handles.remove_write(old, Precondition::Any));
		}
		if let Some(address) = &person.email.address {
			writes.push(self.mailbox_write(
				did,
				address,
				Precondition::Absent,
			)?);
		}
		self.expects(did).await?;
		match rows.apply(writes).await {
			Err(err) if TableError::is_conflict(&err) => {
				return Err(match &person.email.address {
					Some(address)
						if self.find_mailbox(address).await?.is_some() =>
					{
						Self::mailbox_taken()
					}
					_ => Self::handle_taken(handle),
				});
			}
			other => other?,
		}
		self.finish_now(did).await
	}

	/// [`finish`](Self::finish) `did` for someone waiting on it.
	///
	/// ## Errors
	/// Errors with `AccountPending` where the directory does not answer.
	pub(super) async fn finish_now(&self, did: &Did) -> Result {
		self.finish(did).await.map_err(|err| {
			error!("{did} is claimed and not yet made: {err}");
			PdsRefusal::new(
				Self::PENDING,
				format!(
					"the directory of accounts did not answer, so {did} is \
					 finished as soon as it does: sign in in a few minutes"
				),
			)
			.with_status(StatusCode::SERVICE_UNAVAILABLE)
			.into()
		})
	}

	/// The refusal of an account that is begun all the same.
	const PENDING: &'static str = "AccountPending";

	/// Whether `err` says an account was refused and nothing kept of it.
	pub(super) fn is_refused_whole(err: &BevyError) -> bool {
		PdsRefusal::of(err).is_some_and(|refusal| refusal.name != Self::PENDING)
	}

	/// Make the account `did` claimed here, and where its did is new tell
	/// the directory of it and open it. Each step is safe to do twice, and
	/// the claim is struck off last.
	pub async fn finish(&self, did: &Did) -> Result {
		let table = self.rows().table::<HostedArrival>();
		let Some(arrival) = table.get(did.as_str()).await? else {
			return OK;
		};
		// a did is told to no one before its keys would outlive this machine
		self.rows().kept().await?;
		let keys = arrival.keys.open(&self.options.secret, did)?;
		let account = self.with_keys(did, &keys)?;
		if account.account().await?.is_some_and(|account| {
			account.status == AccountStatus::Deleted || arrival.replaces
		}) {
			// deleted since the claim was read, it stays so
			if !table.exists(did.as_str()).await? {
				return OK;
			}
			// one deleted here and come back starts from nothing
			account.forget().await?;
		}
		account
			.rows()
			.table::<HostedKeys>()
			.put(arrival.keys)
			.await?;
		account
			.create_account(AccountStatus::Deactivated, Vec::new())
			.await?;
		lock(&self.memory.keys).insert(did.clone(), Arc::new(keys));
		// one changed since this was first tried stands
		let first = |put: Result<_>| match put {
			Err(err) if !TableError::is_conflict(&err) => Err(err),
			_ => OK,
		};
		let rows = account.rows();
		if let Some(login) = arrival.login {
			first(rows.table().put_if(login, Precondition::Absent).await)?;
		}
		if let Some(email) = arrival.email {
			first(rows.table().put_if(email, Precondition::Absent).await)?;
		}
		if let Some(genesis) = &arrival.genesis {
			let directory = self.directory();
			if directory.latest(did).await?.is_none() {
				directory.submit(did, genesis).await?;
			}
			// one closed meanwhile stays closed
			let handle = self.listing(did).await?.handle;
			account
				.activate_from(handle.as_deref(), |status| {
					status == AccountStatus::Deactivated
				})
				.await?;
		}
		if let Some(group) = &arrival.group {
			group.found(self.account(did).await?).await?;
		}
		account.rows().kept().await?;
		table.remove(did.as_str()).await
	}

	/// Open the account `did` to the network, `false` for one already open.
	pub async fn activate(&self, did: &Did) -> Result<bool> {
		let handle = self.listing(did).await?.handle;
		self.expects(did).await?;
		self.account(did).await?.activate(handle.as_deref()).await
	}

	/// Name `handle` as `did`'s here and, where this host may, in its did.
	pub async fn set_handle(&self, did: &Did, handle: &str) -> Result {
		let handle = self.check_handle_of(did, handle).await?;
		let rows = self.rows();
		self.expects(did).await?;
		ConflictRetry::default()
			.run(|| async {
				let listings = rows.table::<HostedListing>();
				let handles = rows.table::<HostedHandle>();
				let Some((mut listing, cid)) =
					listings.get_with_cid(did.as_str()).await?
				else {
					return Err(Self::no_account(did));
				};
				if listing.handle.as_deref() == Some(handle.as_str()) {
					return OK;
				}
				if handles.exists(handle.as_str()).await? {
					return Err(Self::handle_taken(&handle));
				}
				let mut writes = vec![handles.put_write(
					HostedHandle {
						handle: handle.clone(),
						did: did.clone(),
					},
					Precondition::Absent,
				)?];
				if let Some(old) = listing.handle.replace(handle.clone()) {
					writes.push(handles.remove_write(old, Precondition::Any));
				}
				writes.push(
					listings.put_write(listing, Precondition::Matches(cid))?,
				);
				rows.apply(writes).await
			})
			.await?;
		if did.method() == DidMethod::Plc {
			let name = SmolStr::from(format!("at://{handle}"));
			self.change_did(did, |operation| {
				operation.also_known_as = core::iter::once(name.clone())
					.chain(
						operation
							.also_known_as
							.drain(..)
							.filter(|old| !old.starts_with("at://")),
					)
					.collect();
			})
			.await?;
		}
		// told whether or not anything changed just now, since a call stopped
		// partway is made again
		self.account(did)
			.await?
			.owe(RepoEvent::identity(did, Some(&handle))?)
			.await
	}

	/// Submit `did`'s next operation, `change` made to its last, signed by
	/// this host; nothing where nothing changes.
	pub(super) async fn change_did(
		&self,
		did: &Did,
		change: impl FnOnce(&mut PlcOperation),
	) -> Result {
		let directory = self.directory();
		let last = directory
			.latest(did)
			.await?
			.ok_or_else(|| bevyhow!("the directory knows no {did}"))?;
		let mut next = last.clone();
		change(&mut next);
		if next == last {
			return OK;
		}
		let next = next.after(&last)?.sign(&self.options.signer).await?;
		directory.submit(did, &next).await
	}

	/// The services a did hosted here names.
	pub(super) fn services(
		&self,
	) -> alloc::collections::BTreeMap<SmolStr, PlcService> {
		[(PlcOperation::PDS.into(), PlcService {
			r#type: PlcOperation::PDS_TYPE.into(),
			endpoint: self.url().into(),
		})]
		.into()
	}

	/// Names this host gives no one, since a page or a service at one would
	/// pass for the host's.
	const RESERVED: [&'static str; 12] = [
		"about", "admin", "api", "app", "auth", "blog", "help", "mail", "pds",
		"security", "support", "www",
	];

	/// `handle` as this host keeps it, one it gives: a label beneath one of
	/// its domains.
	fn check_handle(&self, handle: &str) -> Result<SmolStr> {
		let handle = HandleResolver::normal(handle)?;
		let refusal = |message: String| {
			BevyError::from(PdsRefusal::new("InvalidHandle", message))
		};
		let Some(label) = self.label_of(&handle) else {
			return Err(PdsRefusal::new(
				"UnsupportedDomain",
				format!(
					"this host gives handles beneath {} and `{handle}` is not \
					 one",
					self.options
						.handle_domains
						.iter()
						.map(|domain| format!("`.{domain}`"))
						.collect::<Vec<_>>()
						.join(", ")
				),
			)
			.into());
		};
		if label.contains('.') || !(3..=30).contains(&label.len()) {
			return Err(refusal(format!(
				"`{label}` is no name of 3 to 30 letters, digits and hyphens"
			)));
		}
		if Self::RESERVED.contains(&label) {
			return Err(refusal(format!("`{handle}` is not available")));
		}
		handle.xok()
	}

	/// [`check_handle`](Self::check_handle), or a name of the person's own
	/// that already resolves to `did`.
	pub(super) async fn check_handle_of(
		&self,
		did: &Did,
		handle: &str,
	) -> Result<SmolStr> {
		let normal = HandleResolver::normal(handle)?;
		if self.label_of(&normal).is_some() {
			return self.check_handle(&normal);
		}
		match self.options.handles.resolve(&normal).await {
			Ok(found) if &found == did => normal.xok(),
			_ => Err(PdsRefusal::new(
				"InvalidHandle",
				format!("`{normal}` does not resolve to {did}"),
			)
			.into()),
		}
	}

	pub(super) fn label_of<'a>(&self, handle: &'a str) -> Option<&'a str> {
		self.options.handle_domains.iter().find_map(|domain| {
			handle.strip_suffix(domain.as_str())?.strip_suffix('.')
		})
	}

	fn handle_taken(handle: &str) -> BevyError {
		PdsRefusal::new("HandleNotAvailable", format!("`{handle}` is taken"))
			.into()
	}
}

impl HostMemory {
	/// How many of anything are held at once.
	pub const MOST: usize = 10_000;

	/// How many documents of others are.
	pub const MOST_READ: usize = 2_000;
	/// How many requests of apps are kept a minute, whoever they are from:
	/// each is a row until it lapses, and nothing says who sent it.
	const MOST_ASKED: u32 = 600;

	/// Whether `id` is seen for the first time, held against another use
	/// until `expiry`.
	pub fn first_use(&self, id: &str, expiry: Timestamp) -> bool {
		lock(&self.seen).first_use(id, expiry, Timestamp::now())
	}

	/// Count one more request of an app's.
	///
	/// ## Errors
	/// Errors where this minute has had its fill.
	pub fn ask(&self) -> Result {
		let minute = SeenIds::minute(Timestamp::now());
		let mut asked = lock(&self.asked);
		if asked.0 != minute {
			*asked = (minute, 0);
		}
		if asked.1 >= Self::MOST_ASKED {
			return Err(PdsRefusal::new(
				"temporarily_unavailable",
				"too many apps are asking at once, try again in a minute",
			)
			.with_status(StatusCode::TOO_MANY_REQUESTS)
			.with_header("retry-after", "60")
			.into());
		}
		asked.1 += 1;
		OK
	}
}

/// Ids seen lately, each forgotten once its minute has passed.
#[derive(Default)]
pub(super) struct SeenIds {
	/// The digests seen, by the minute each is forgotten after.
	minutes: std::collections::BTreeMap<i64, HashSet<[u8; 16]>>,
}

impl SeenIds {
	/// How many are held, about 50 MB: past it the soonest forgotten go
	/// early, since a proof is short lived without this.
	const MOST: usize = 1_000_000;

	fn minute(time: Timestamp) -> i64 { (SpaceToken::secs(time) / 60) as i64 }

	fn first_use(
		&mut self,
		id: &str,
		expiry: Timestamp,
		now: Timestamp,
	) -> bool {
		self.minutes = self.minutes.split_off(&Self::minute(now));
		let mut digest = [0; 16];
		digest.copy_from_slice(&sha2::Sha256::digest(id.as_bytes())[..16]);
		if self.minutes.values().any(|ids| ids.contains(&digest)) {
			return false;
		}
		if self.minutes.values().map(HashSet::len).sum::<usize>() >= Self::MOST
		{
			self.minutes.pop_first();
		}
		self.minutes
			.entry(Self::minute(expiry))
			.or_default()
			.insert(digest);
		true
	}
}

/// The value `mutex` guards, whatever became of its last holder: nothing
/// here is left half made.
pub(super) fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
	mutex.lock().unwrap_or_else(|err| err.into_inner())
}

#[cfg(test)]
mod test {
	use super::*;

	/// An id is taken once until it lapses, and what is remembered is
	/// bounded by dropping what lapses soonest.
	#[beet_core::test]
	fn sees_an_id_once() {
		let mut seen = SeenIds::default();
		let now = Timestamp::from_secs(6000);
		let soon = now + Duration::from_mins(1);
		let late = now + Duration::from_mins(5);
		seen.first_use("a", soon, now).xpect_true();
		seen.first_use("a", late, now).xpect_false();
		seen.first_use("b", late, now).xpect_true();
		let after = now + Duration::from_mins(2);
		seen.first_use("b", late, after).xpect_false();
		// lapsed, its proof is refused for its age alone
		seen.first_use("a", late, after).xpect_true();
		seen.minutes.len().xpect_eq(1);
	}

	/// Apps unknown to the host may ask only so much of it a minute.
	#[beet_core::test]
	fn strangers_ask_so_often() {
		let memory = HostMemory::default();
		for _ in 0..HostMemory::MOST_ASKED {
			memory.ask().unwrap();
		}
		let err = memory.ask().unwrap_err();
		PdsRefusal::is(&err, "temporarily_unavailable").xpect_true();
	}
}
