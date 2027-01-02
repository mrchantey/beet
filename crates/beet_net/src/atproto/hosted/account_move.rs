//! [`AccountMove`]: an account carried from one host to another.
use crate::prelude::*;
use beet_core::prelude::*;
use bytes::Bytes;

/// An account's move from the host it is at to another, whoever wrote
/// either: the protocol's own calls in its own order, spaces and their files
/// among them, which the tools from before spaces leave behind.
///
/// Each step may be done again, and nothing the network sees changes before
/// [`switch`](Self::switch): one given up on until then leaves the account
/// where it was. Both sessions are the person's own, never an app's.
///
/// ```no_run
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// # async fn run(old: XrpcPds) -> Result {
/// let moving = AccountMove::begin(&old, "https://pds.example", &MoveArrival {
/// 	handle: "ada.pds.example".into(),
/// 	..default()
/// })
/// .await?;
/// moving.carry().await?;
/// // the old host sends the person a code, or its operator gives them one
/// moving.request_code().await?;
/// moving.switch("the-code").await?;
/// # OK
/// # }
/// ```
pub struct AccountMove {
	from: XrpcPds,
	to: XrpcPds,
}

/// What a host asks of an account arriving.
#[derive(Debug, Clone, Default)]
pub struct MoveArrival {
	/// The handle it takes there: one beneath the host's domains, or a name
	/// of the person's own that already resolves to them.
	pub handle: SmolStr,
	/// Where the host writes to the person, for one that asks.
	pub email: Option<SmolStr>,
	/// What they sign in there with, for one that keeps passwords, and what
	/// they did for one they left before.
	pub password: Option<SmolStr>,
	/// Their invitation, for one that asks.
	pub invite_code: Option<SmolStr>,
}

/// What a host holds of an account, as a move counts it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MoveCounts {
	/// The records of the public repo.
	pub records: u64,
	/// The root of the public repo's tree, the same for the same records.
	pub tree: Cid,
	/// The files of the public repo and of every space, each repo's own.
	pub files: Vec<(Option<SpaceRef>, Vec<Cid>)>,
	/// Every space the account keeps a repo in, with what its records digest
	/// to.
	pub spaces: Vec<(SpaceRef, [u8; 32])>,
	/// The files its records name that the host it leaves has lost, so neither
	/// holds them, each once.
	pub missing: Vec<Cid>,
}

impl MoveCounts {
	/// What to say of the `missing` files of an account that `host` had lost,
	/// each named, nothing where there are none.
	pub(super) fn describe_missing(missing: &[Cid], host: &str) -> String {
		if missing.is_empty() {
			return String::new();
		}
		let files = match missing.len() {
			1 => "1 file".to_string(),
			count => format!("{count} files"),
		};
		missing.iter().fold(
			format!(
				"\nlost            {files} your records name and {host} had not:"
			),
			|said, cid| format!("{said}\n                {cid}"),
		)
	}
}

impl AccountMove {
	const PAGE: &'static str = "100";

	/// Between two sessions of one account, `to` one it arrived with before.
	pub fn over(from: XrpcPds, to: XrpcPds) -> Self { Self { from, to } }

	/// Bring the account `from` signs in to the host at `url`, which takes
	/// it in on the word of the host it is leaving, closed to everyone else
	/// until it is [switched](Self::switch).
	pub async fn begin(
		from: &XrpcPds,
		url: &str,
		arrival: &MoveArrival,
	) -> Result<Self> {
		let did = PdsProvider::did(from).clone();
		let host = XrpcPds::host_did(url).await?;
		let token = Pds::new(from.clone())
			.service_token(
				host.as_str(),
				&nsid!("com.atproto.server.createAccount"),
			)
			.await?;
		Self {
			from: from.clone(),
			to: Self::arrive(&did, url, &token, arrival)
				.await?
				.with_resolver(from.resolver().clone()),
		}
		.xok()
	}

	/// Bring `did` to the host at `url` on the word of `token`, its own
	/// service auth. One it left before still holds it closed, so is signed
	/// in to by the password it has there, and it keeps the handle it had.
	pub(super) async fn arrive(
		did: &Did,
		url: &str,
		token: &str,
		arrival: &MoveArrival,
	) -> Result<XrpcPds> {
		let url = url.trim_end_matches('/');
		let mut body = value!({
			"did": (did.as_str()),
			"handle": (arrival.handle.as_str()),
		});
		for (name, value) in [
			("email", &arrival.email),
			("password", &arrival.password),
			("inviteCode", &arrival.invite_code),
		] {
			if let Some(value) = value {
				body.insert(name, value.as_str())?;
			}
		}
		let begun = XrpcPds::new(did.clone())
			.with_endpoint(url)
			.call("com.atproto.server.createAccount", false, |url| {
				Request::post(url)
					.with_auth_bearer(token)
					.with_json_body(&body)
			})
			.await;
		match begun {
			Ok(response) => {
				response.json::<PdsSession>().await?.open(url).xok()
			}
			// hosts word this refusal each their own way, so it is tried
			Err(refused) => match Self::returning(did, url, arrival).await {
				Ok(Some(session)) => session.xok(),
				_ => Err(refused),
			},
		}
	}

	/// Whether the host at `url` has an account of `did`, open or closed.
	pub(super) async fn is_known(did: &Did, url: &str) -> Result<bool> {
		let status = XrpcPds::new(did.clone())
			.with_endpoint(url)
			.call("com.atproto.sync.getRepoStatus", false, |url| {
				Request::get(url).with_param("did", did.as_str()).xok()
			})
			.await;
		match status {
			Ok(status) => {
				let status = status.json::<Value>().await?;
				(status["status"].as_str().ok() != Some("deleted")).xok()
			}
			Err(err) if err.is::<XrpcError>() => Ok(false),
			Err(err) => Err(err),
		}
	}

	/// The account `did` left closed at `url`, `None` where it is open there
	/// or `arrival` holds no password to sign in with.
	pub(super) async fn returning(
		did: &Did,
		url: &str,
		arrival: &MoveArrival,
	) -> Result<Option<XrpcPds>> {
		Self::known_session(did, url, arrival)
			.await?
			.and_then(|(session, is_open)| (!is_open).then_some(session))
			.xok()
	}

	/// The account `did` has at `url` and whether it is open there, `None`
	/// where `arrival` holds no password to sign in with.
	pub(super) async fn known_session(
		did: &Did,
		url: &str,
		arrival: &MoveArrival,
	) -> Result<Option<(XrpcPds, bool)>> {
		let Some(password) = &arrival.password else {
			return Ok(None);
		};
		let session = PdsSession::sign_in(url, did.as_str(), password).await?;
		let status = session
			.call("com.atproto.server.checkAccountStatus", true, |url| {
				Request::get(url).xok()
			})
			.await?
			.json::<Value>()
			.await?;
		// one that does not say is taken as open, and left alone
		let is_open = status["activated"].as_bool().ok() != Some(false);
		(session, is_open).xsome().xok()
	}

	/// The account at the host it arrives at.
	pub fn arriving(&self) -> &XrpcPds { &self.to }

	/// Copy everything the old host holds that the new one does not: the
	/// public repo, each space created there, each repo in a space, every
	/// file they name and what its apps keep.
	pub async fn carry(&self) -> Result<MoveCounts> {
		let did = PdsProvider::did(&self.from).clone();
		Self::write(
			&self.to,
			"com.atproto.repo.importRepo",
			Self::repo(&self.from, &did).await?,
			MediaType::from_content_type(RepoCar::MEDIA_TYPE),
		)
		.await?;
		for space in Self::spaces(&self.from).await? {
			let name = space.to_string();
			if space.authority == did {
				Self::write(
					&self.to,
					"com.atproto.space.importSpaceMeta",
					Self::space_meta(&self.from, &name).await?,
					MediaType::Star,
				)
				.await?;
			}
			if let Some(archive) =
				Self::space_repo(&self.from, &name, &did).await?
			{
				Self::write(
					&self.to,
					"com.atproto.space.importRepo",
					archive,
					MediaType::Star,
				)
				.await?;
			}
		}
		let kept = Self::spaces(&self.from).await?;
		Self::clear_stale(&self.to, &kept).await?;
		self.carry_files(&did).await?;
		self.carry_preferences().await?;
		self.check().await
	}

	/// The archive of `did`'s public repo.
	pub(super) async fn repo(host: &XrpcPds, did: &Did) -> Result<Bytes> {
		Self::read(host, "com.atproto.sync.getRepo", &[("did", did.as_str())])
			.await
	}

	/// The archive of `space`, one of the account's own.
	pub(super) async fn space_meta(
		host: &XrpcPds,
		space: &str,
	) -> Result<Bytes> {
		Self::read(host, "com.atproto.space.exportSpaceMeta", &[(
			"space", space,
		)])
		.await
	}

	/// The archive of `did`'s repo in `space`, `None` for one never written
	/// to.
	pub(super) async fn space_repo(
		host: &XrpcPds,
		space: &str,
		did: &Did,
	) -> Result<Option<Bytes>> {
		match Self::read(host, "com.atproto.space.getRepo", &[
			("space", space),
			("repo", did.as_str()),
		])
		.await
		{
			Ok(archive) => archive.xsome().xok(),
			Err(err) if XrpcError::is(&err, "RepoNotFound") => Ok(None),
			Err(err) => Err(err),
		}
	}

	/// Remove from `host`, one the account was at before, whatever is not
	/// among the spaces it has `kept` since: a space of its own, and its repo
	/// in another's.
	pub(super) async fn clear_stale(
		host: &XrpcPds,
		kept: &[SpaceRef],
	) -> Result {
		let did = PdsProvider::did(host);
		for space in Self::spaces(host).await? {
			if kept.contains(&space) {
				continue;
			}
			let method = match space.authority == *did {
				true => "com.atproto.space.deleteSpace",
				false => "com.atproto.space.clearRecords",
			};
			host.call(method, true, |url| {
				Request::post(url).with_json_body(&value!({
					"space": (space.to_string()),
					"repo": (did.as_str()),
				}))
			})
			.await?;
		}
		OK
	}

	/// Copy each file a record names, listing every space's own, since a
	/// host asked what it is missing says nothing of a space's. One the old
	/// host has lost is left for [`check`](Self::check) to tell of.
	async fn carry_files(&self, did: &Did) -> Result {
		let mut seen = HashSet::<Cid>::default();
		for (space, files) in Self::files(&self.from).await? {
			let held = Self::files_of(&self.to, space.as_ref())
				.await?
				.into_iter()
				.collect::<HashSet<_>>();
			// what a host lists it may only have been told of, so each is
			// asked for where it lists the file already
			for cid in files {
				if !seen.insert(cid.clone())
					|| held.contains(&cid)
						&& Self::holds(&self.to, space.as_ref(), did, &cid)
							.await?
				{
					continue;
				}
				let file =
					Self::file_bytes(&self.from, space.as_ref(), did, &cid)
						.await?;
				let Some((bytes, media)) = file else {
					continue;
				};
				Self::write(
					&self.to,
					"com.atproto.repo.uploadBlob",
					bytes,
					media,
				)
				.await?;
			}
		}
		OK
	}

	/// The file `cid` and its media type, `None` where `host` has lost it.
	pub(super) async fn file_bytes(
		host: &XrpcPds,
		space: Option<&SpaceRef>,
		did: &Did,
		cid: &Cid,
	) -> Result<Option<(Bytes, MediaType)>> {
		let Some(response) = Self::kept_file(host, space, did, cid).await?
		else {
			return Ok(None);
		};
		let media = response
			.headers()
			.first_raw("content-type")
			.map(MediaType::from_content_type)
			.unwrap_or_default();
		(response.bytes().await?, media).xsome().xok()
	}

	/// Copy what the account's apps keep with its host, where both hosts
	/// keep it.
	async fn carry_preferences(&self) -> Result {
		match Self::preferences(&self.from).await? {
			Some(kept) => Self::put_preferences(&self.to, &kept).await,
			None => OK,
		}
	}

	/// What the account's apps keep with `host`, `None` where nothing is
	/// kept or it is a host that keeps none.
	///
	/// ## Errors
	/// Errors for any other refusal, which says nothing of what is kept.
	pub(super) async fn preferences(host: &XrpcPds) -> Result<Option<Value>> {
		let kept = match host
			.call("app.bsky.actor.getPreferences", true, |url| {
				Request::get(url).xok()
			})
			.await
		{
			Ok(response) => response.json::<Value>().await?,
			Err(err) if XrpcError::is_lacking(&err) => {
				return Ok(None);
			}
			Err(err) => return Err(err),
		};
		let empty = kept["preferences"].as_list().is_ok_and(Vec::is_empty);
		(!empty).then_some(kept).xok()
	}

	/// Keep `kept` with `host` for the account's apps.
	pub(super) async fn put_preferences(
		host: &XrpcPds,
		kept: &Value,
	) -> Result {
		host.call("app.bsky.actor.putPreferences", true, |url| {
			Request::post(url).with_json_body(kept)
		})
		.await?;
		OK
	}

	/// Compare what both hosts hold, answering it and each file the old one
	/// has lost.
	///
	/// ## Errors
	/// Errors naming the first thing the new host does not hold as the old
	/// one does.
	pub async fn check(&self) -> Result<MoveCounts> {
		let old = Self::counts(&self.from).await?;
		let mut new = Self::counts(&self.to).await?;
		if old.tree != new.tree {
			bevybail!(
				"the public repo differs: {} records at {} and {} at {}",
				old.records,
				self.from.describe(),
				new.records,
				self.to.describe()
			);
		}
		for (space, digest) in &old.spaces {
			if !new.spaces.contains(&(space.clone(), *digest)) {
				bevybail!("the account's repo in `{space}` differs");
			}
		}
		let did = PdsProvider::did(&self.from);
		for (space, files) in &old.files {
			for cid in files {
				let space = space.as_ref();
				if Self::holds(&self.to, space, did, cid).await? {
					continue;
				}
				if Self::kept_file(&self.from, space, did, cid)
					.await?
					.is_some()
				{
					bevybail!(
						"the file {cid} of {} is missing",
						space.map_or_else(
							|| "the public repo".to_string(),
							|space| format!("`{space}`")
						)
					);
				}
				if !new.missing.contains(cid) {
					new.missing.push(cid.clone());
				}
			}
		}
		new.xok()
	}

	/// Ask the old host for the code its [`switch`](Self::switch) needs,
	/// answering whether it sends one itself: one sending no mail says how
	/// its operator gives it.
	pub async fn request_code(&self) -> Result {
		Self::ask_code(&self.from).await
	}

	/// Ask `host` for the code it changes the account's did for.
	pub(super) async fn ask_code(host: &XrpcPds) -> Result {
		host.call(
			"com.atproto.identity.requestPlcOperationSignature",
			true,
			|url| Request::post(url).xok(),
		)
		.await?;
		OK
	}

	/// Name the new host in the account's did, signed by the old one for the
	/// `code` it gave the person, and open the account there. A rotation key
	/// of the person's own stays, ahead of the new host's.
	///
	/// The old host is closed first, so nothing it takes meanwhile is left
	/// behind, and the two are never open at once. One interrupted is done
	/// again: with the did changed only the opening remains, and no code is
	/// asked.
	///
	/// ## Errors
	/// Errors, the did unchanged and the old host open again, where the new
	/// host is missing anything written since it was [carried](Self::carry).
	/// Where neither can be told, the directory not answering, the old host
	/// is left closed and the error says so.
	pub async fn switch(&self, code: &str) -> Result {
		if !self.has_switched().await? {
			Self::close(&self.from).await?;
			if let Err(err) = self.rename(code).await {
				let closed = |why: BevyError| {
					bevyhow!(
						"{err}\n\nthe account is closed at {} until this is \
						 done again: {why}",
						self.from.describe()
					)
				};
				// one that failed only in answering has changed it
				if !self.has_switched().await.map_err(closed)? {
					Self::activate(&self.from).await.map_err(closed)?;
					return Err(err);
				}
			}
		}
		self.open().await?;
		// done already but for one stopped amid
		Self::close(&self.from).await
	}

	/// Whether the account's did names the new host.
	async fn has_switched(&self) -> Result<bool> {
		let did = PdsProvider::did(&self.from);
		// one answer missed is no reason to leave an account closed
		let held = Backoff::default()
			.with_max_attempts(5)
			.with_min(Duration::from_millis(100))
			.with_max(Duration::from_secs(5))
			.retry_async(|_| self.from.resolver().resolve(did))
			.await?
			.pds_endpoint()?;
		(held == self.to.endpoint().await?.trim_end_matches('/')).xok()
	}

	/// Name the new host in the account's did.
	async fn rename(&self, code: &str) -> Result {
		self.check().await?;
		let mut asked = self.credentials().await?;
		asked.insert("token", code)?;
		let mut keys = self.own_keys().await?;
		keys.extend(
			asked["rotationKeys"].clone().into_serde::<Vec<SmolStr>>()?,
		);
		asked.insert("rotationKeys", Value::from_serde(&keys)?)?;
		let signed = Self::sign_change(&self.from, &asked).await?;
		Self::submit_change(&self.to, &signed).await
	}

	/// The change `asked` of the account's did, signed by `host` for the code
	/// in it.
	pub(super) async fn sign_change(
		host: &XrpcPds,
		asked: &Value,
	) -> Result<Value> {
		host.call("com.atproto.identity.signPlcOperation", true, |url| {
			Request::post(url).with_json_body(asked)
		})
		.await?
		.json::<Value>()
		.await
	}

	/// Enter the change `signed` in the directory, by `host`.
	pub(super) async fn submit_change(
		host: &XrpcPds,
		signed: &Value,
	) -> Result {
		host.call("com.atproto.identity.submitPlcOperation", true, |url| {
			Request::post(url).with_json_body(signed)
		})
		.await?;
		OK
	}

	/// Close the account at `host`, which keeps all it has.
	pub(super) async fn close(host: &XrpcPds) -> Result {
		host.call("com.atproto.server.deactivateAccount", true, |url| {
			Request::post(url).with_json_body(&value!({}))
		})
		.await?;
		OK
	}

	/// The rotation keys of the account's did that are not the old host's,
	/// so the person's.
	async fn own_keys(&self) -> Result<Vec<SmolStr>> {
		let did = PdsProvider::did(&self.from);
		let hosts = Self::recommended(&self.from).await?["rotationKeys"]
			.clone()
			.into_serde::<Vec<SmolStr>>()?;
		PlcDirectory::new(&self.from.resolver().plc_directory)
			.latest(did)
			.await?
			.ok_or_else(|| {
				bevyhow!("the directory of dids knows nothing of {did}")
			})?
			.rotation_keys
			.into_iter()
			.map(|key| SmolStr::from(key.to_string()))
			.filter(|key| !hosts.contains(key))
			.collect::<Vec<_>>()
			.xok()
	}

	/// What the new host asks the account's did to say, ie for a person
	/// signing it with a key of their own.
	pub async fn credentials(&self) -> Result<Value> {
		Self::recommended(&self.to).await
	}

	/// What `host` asks the did of the account to say.
	pub(super) async fn recommended(host: &XrpcPds) -> Result<Value> {
		host.call(
			"com.atproto.identity.getRecommendedDidCredentials",
			true,
			|url| Request::get(url).xok(),
		)
		.await?
		.json::<Value>()
		.await
	}

	/// Open the account at the new host, its did naming it.
	pub async fn open(&self) -> Result { Self::activate(&self.to).await }

	/// Open the account at `host`.
	pub(super) async fn activate(host: &XrpcPds) -> Result {
		host.call("com.atproto.server.activateAccount", true, |url| {
			// it takes no input, and Bluesky's server refuses one given
			Request::post(url).xok()
		})
		.await?;
		OK
	}

	/// What `host` holds of the account.
	pub(super) async fn counts(host: &XrpcPds) -> Result<MoveCounts> {
		let did = PdsProvider::did(host).clone();
		let repo = Self::read(host, "com.atproto.sync.getRepo", &[(
			"did",
			did.as_str(),
		)])
		.await?
		.xmap(|archive| RepoCar::read(&archive))?;
		MoveCounts {
			records: repo.records.len() as u64,
			tree: repo.commit.data,
			files: Self::files(host).await?,
			spaces: Self::space_commits(host)
				.await?
				.into_iter()
				.map(|commit| (commit.space, commit.data))
				.collect(),
			missing: Vec::new(),
		}
		.xok()
	}

	/// The latest commit of the account's repo in each space it keeps one in.
	pub(super) async fn space_commits(
		host: &XrpcPds,
	) -> Result<Vec<SpaceCommit>> {
		let did = PdsProvider::did(host);
		let mut commits = Vec::new();
		for space in Self::spaces(host).await? {
			let name = space.to_string();
			match host
				.call("com.atproto.space.getLatestCommit", true, |url| {
					Request::get(url)
						.with_param("space", &name)
						.with_param("repo", did.as_str())
						.xok()
				})
				.await
			{
				Ok(response) => commits.push(SpaceCommit::from_value(
					&response.json::<Value>().await?["commit"],
				)?),
				Err(err) if XrpcError::is(&err, "RepoNotFound") => {}
				Err(err) => return Err(err),
			}
		}
		commits.xok()
	}

	/// Every space the account created or keeps a repo in.
	pub(super) async fn spaces(host: &XrpcPds) -> Result<Vec<SpaceRef>> {
		Self::pages(host, "com.atproto.space.listSpaces", &[], "spaces")
			.await?
			.iter()
			.map(|view| SpaceRef::parse(view["space"].as_str()?))
			.collect()
	}

	/// The files of the public repo and of each space.
	pub(super) async fn files(
		host: &XrpcPds,
	) -> Result<Vec<(Option<SpaceRef>, Vec<Cid>)>> {
		let mut files = vec![(None, Self::files_of(host, None).await?)];
		for space in Self::spaces(host).await? {
			let cids = Self::files_of(host, Some(&space)).await?;
			files.push((Some(space), cids));
		}
		files.retain(|(_, cids)| !cids.is_empty());
		files.xok()
	}

	async fn files_of(
		host: &XrpcPds,
		space: Option<&SpaceRef>,
	) -> Result<Vec<Cid>> {
		let did = PdsProvider::did(host).to_string();
		let listed = match space {
			None => {
				Self::pages(
					host,
					"com.atproto.sync.listBlobs",
					&[("did", &did)],
					"cids",
				)
				.await
			}
			Some(space) => {
				Self::pages(
					host,
					"com.atproto.space.listBlobs",
					&[("space", &space.to_string()), ("repo", &did)],
					"cids",
				)
				.await
			}
		};
		match listed {
			Ok(cids) => {
				cids.iter().map(|cid| Cid::parse(cid.as_str()?)).collect()
			}
			Err(err) if XrpcError::is(&err, "RepoNotFound") => Vec::new().xok(),
			Err(err) => Err(err),
		}
	}

	/// Whether `host` serves the file `cid` to its owner.
	///
	/// ## Errors
	/// Errors where it cannot say, which says nothing of the file.
	pub(super) async fn holds(
		host: &XrpcPds,
		space: Option<&SpaceRef>,
		did: &Did,
		cid: &Cid,
	) -> Result<bool> {
		match Self::file(host, space, did, cid).await {
			Ok(response) => (Cid::raw(&response.bytes().await?) == *cid).xok(),
			Err(err)
				if err
					.downcast_ref::<XrpcError>()
					.is_some_and(|err| !err.status.is_server_error()) =>
			{
				Ok(false)
			}
			Err(err) => Err(err),
		}
	}

	/// The file `cid` as it arrives, `None` where `host` has lost it.
	async fn kept_file(
		host: &XrpcPds,
		space: Option<&SpaceRef>,
		did: &Did,
		cid: &Cid,
	) -> Result<Option<Response>> {
		match Self::file(host, space, did, cid).await {
			Ok(file) => Some(file).xok(),
			Err(err)
				if err
					.downcast_ref::<XrpcError>()
					.is_some_and(XrpcError::is_of_lost_file) =>
			{
				Ok(None)
			}
			Err(err) => Err(err),
		}
	}

	async fn file(
		host: &XrpcPds,
		space: Option<&SpaceRef>,
		did: &Did,
		cid: &Cid,
	) -> Result<Response> {
		let (method, params) = match space {
			None => ("com.atproto.sync.getBlob", vec![
				("did", did.to_string()),
				("cid", cid.to_string()),
			]),
			Some(space) => ("com.atproto.space.getBlob", vec![
				("space", space.to_string()),
				("repo", did.to_string()),
				("cid", cid.to_string()),
			]),
		};
		host.call(method, true, |url| {
			params
				.iter()
				.fold(Request::get(url), |request, (key, value)| {
					request.with_param(*key, value)
				})
				.xok()
		})
		.await
	}

	/// The bytes `method` answers the account itself.
	async fn read(
		host: &XrpcPds,
		method: &str,
		params: &[(&str, &str)],
	) -> Result<Bytes> {
		host.call(method, true, |url| {
			params
				.iter()
				.fold(Request::get(url), |request, (key, value)| {
					request.with_param(*key, *value)
				})
				.xok()
		})
		.await?
		.bytes()
		.await
	}

	/// Every item of the listing `method`, `name` the list in each page.
	async fn pages(
		host: &XrpcPds,
		method: &str,
		params: &[(&str, &str)],
		name: &str,
	) -> Result<Vec<Value>> {
		XrpcPds::every_page(|cursor| async move {
			let mut params = params.to_vec();
			params.push(("limit", Self::PAGE));
			if let Some(cursor) = &cursor {
				params.push(("cursor", cursor));
			}
			let page = Self::read(host, method, &params)
				.await?
				.xmap(|page| Value::parse_json(core::str::from_utf8(&page)?))?;
			(
				page[name].as_list()?.to_vec(),
				page["cursor"].as_str().ok().map(SmolStr::new),
			)
				.xok()
		})
		.await
	}

	/// Give `host` `body`.
	pub(super) async fn write(
		host: &XrpcPds,
		method: &str,
		body: Bytes,
		media: MediaType,
	) -> Result {
		host.call(method, true, |url| {
			Request::post(url)
				.with_body(body.clone())
				.with_content_type(media.clone())
				.xok()
		})
		.await?;
		OK
	}
}
