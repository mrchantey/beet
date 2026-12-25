//! [`AccountCopy`]: everything an account is, kept where its person says.
use super::account_move::AccountMove;
use crate::prelude::*;
use beet_core::prelude::*;
use bytes::Bytes;

/// A copy of an account in any [`BlobStore`] its person names, a folder or a
/// bucket of their own: its public repo, each space it keeps a repo in and
/// every file, as the network's own archives. With it and a key of their own
/// ([`OwnKey`]) they carry on elsewhere with their host gone.
///
/// Nothing is copied until they ask, and each time afterwards adds what is
/// new, the last one standing until the next is whole. A copy holds their private spaces as they are, sealed with nothing:
/// whoever reads the store reads them. It is the account as last taken, so a
/// store that keeps versions is what goes further back.
///
/// ```text
/// account.json        whose it is, when it was taken and what each below is
/// archives/<cid>.car  the public repo, the account's repo in each space, and
///                     who is in each space of its own and by what policy
/// files/<cid>         each file any of them names
/// ```
#[derive(Debug, Clone)]
pub struct AccountCopy(BlobStore);

/// What an [`AccountCopy`] holds, its `account.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CopiedAccount {
	/// Whose it is.
	pub did: Did,
	/// The handle it had.
	pub handle: Option<SmolStr>,
	/// The host it was taken from.
	pub host: SmolStr,
	/// When it was last taken whole.
	pub taken: Timestamp,
	/// The archive of its public repo.
	pub repo: Cid,
	/// How many records that has.
	pub records: u64,
	/// Each private space it keeps a repo in.
	pub spaces: Vec<CopiedSpace>,
	/// Each file, once for each repo naming it.
	pub files: Vec<CopiedFile>,
	/// Each file a record names that the host had lost.
	#[serde(default)]
	pub missing: Vec<Cid>,
	/// What its apps keep with its host.
	pub preferences: Value,
}

/// One space of a [`CopiedAccount`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CopiedSpace {
	/// The space.
	pub space: SmolStr,
	/// How many records the account has in it.
	pub records: u64,
	/// The archive of the space itself, for one of the account's own.
	pub meta: Option<Cid>,
	/// The archive of the account's repo in it, for one it ever wrote to.
	pub repo: Option<Cid>,
}

/// One file of a [`CopiedAccount`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CopiedFile {
	/// Its cid, which its bytes are held to.
	pub cid: Cid,
	/// Its media type.
	pub media: SmolStr,
	/// Its bytes.
	pub size: u64,
	/// The space it is private to.
	pub space: Option<SmolStr>,
}

impl CopiedAccount {
	/// How many records its private spaces have.
	pub fn private_records(&self) -> u64 {
		self.spaces.iter().map(|space| space.records).sum()
	}

	/// Every archive it names.
	fn archives(&self) -> impl Iterator<Item = &Cid> {
		core::iter::once(&self.repo).chain(
			self.spaces
				.iter()
				.flat_map(|space| space.meta.iter().chain(&space.repo)),
		)
	}

	/// What is held, a line each of records, private spaces and files.
	pub fn describe(&self) -> String {
		let count = |count: usize, one: &str| match count {
			1 => format!("1 {one}"),
			count => format!("{count} {one}s"),
		};
		let private = self
			.files
			.iter()
			.filter(|file| file.space.is_some())
			.count();
		format!(
			"public records  {}\nprivate spaces  {}, {} in them\nfiles           \
			 {} public, {private} private, {} bytes\ntaken           {} from {}",
			self.records,
			count(self.spaces.len(), "space"),
			count(self.private_records() as usize, "record"),
			self.files.len() - private,
			self.files.iter().map(|file| file.size).sum::<u64>(),
			self.taken.format_iso8601_mins(),
			self.host
		) + &match self.missing.len() {
			0 => String::new(),
			lost => format!(
				"\nlost            {} your records name and {} had not",
				count(lost, "file"),
				self.host
			),
		}
	}
}

/// An account carried on at another host from a copy.
#[derive(Debug, Clone)]
pub struct RestoredAccount {
	/// The account, signed in to there.
	pub account: XrpcPds,
	/// Whether that host had it before, as it was after the copy was taken,
	/// so kept what it had.
	pub is_later: bool,
}

/// What a did said before it named a key that speaks for its account, kept
/// beside the copy until it says so again.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct SpeakingKey {
	before: PlcOperation,
	spoken: PlcOperation,
}

impl SpeakingKey {
	/// Have `did` say what it said before, answering the operation.
	async fn end(
		&self,
		directory: &PlcDirectory,
		key: &OwnKey,
		did: &Did,
	) -> Result<PlcOperation> {
		let end = async || {
			let back = self
				.before
				.clone()
				.after(&self.spoken)?
				.sign(&key.signer())
				.await?;
			directory.submit(did, &back).await?;
			back.xok()
		};
		end().await.map_err(|err: BevyError| {
			bevyhow!(
				"{did} names a key nobody holds until this is done again: {err}"
			)
		})
	}
}

impl AccountCopy {
	const ACCOUNT: FwdPath = fwd_path!("account.json");
	const SPEAKING: FwdPath = fwd_path!("restoring.json");

	/// The copy kept in `store`, which holds one account and nothing else.
	pub fn new(store: BlobStore) -> Self { Self(store) }

	fn archive_path(cid: &Cid) -> Result<FwdPath> {
		FwdPath::new(format!("archives/{cid}.car"))
	}

	fn file_path(cid: &Cid) -> Result<FwdPath> {
		FwdPath::new(format!("files/{cid}"))
	}

	/// Keep `archive`, answering what it is read by.
	async fn keep(&self, archive: Bytes) -> Result<Cid> {
		let cid = Cid::raw(&archive);
		self.0.insert(&Self::archive_path(&cid)?, archive).await?;
		cid.xok()
	}

	/// The bytes at `path`, those kept as `cid`.
	async fn read(&self, path: FwdPath, cid: &Cid) -> Result<Bytes> {
		let bytes = self.0.get(&path).await?;
		if Cid::raw(&bytes) != *cid {
			bevybail!("`{path}` of the copy was altered since it was taken");
		}
		bytes.xok()
	}

	async fn read_archive(&self, cid: &Cid) -> Result<Bytes> {
		self.read(Self::archive_path(cid)?, cid).await
	}

	/// What it holds, `None` where nothing was copied yet.
	pub async fn held(&self) -> Result<Option<CopiedAccount>> {
		match self.0.exists(&Self::ACCOUNT).await? {
			true => json_ext::from_slice(&self.0.get(&Self::ACCOUNT).await?)?,
			false => None,
		}
		.xok()
	}

	/// Copy whatever `account`, signed in to by its person, has that this
	/// does not hold. One interrupted is taken up again, the last copy
	/// standing until then.
	///
	/// ## Errors
	/// Errors where the store holds another account's.
	pub async fn take(&self, account: &XrpcPds) -> Result<CopiedAccount> {
		let did = PdsProvider::did(account).clone();
		if let Some(held) = self.held().await?
			&& held.did != did
		{
			bevybail!(
				"{} holds a copy of {}, so name another store for {did}",
				self.0.describe(),
				held.did
			);
		}
		// the files after what names them, so none named is left out
		let mut named = Vec::new();
		let mut name_files =
			|space: Option<&SpaceRef>, records: &[ArchiveRecord]| {
				named.extend(
					records
						.iter()
						.flat_map(|record| record.value.blob_refs())
						.map(|file| (space.cloned(), file.cid)),
				);
				records.len() as u64
			};
		let repo = AccountMove::repo(account, &did).await?;
		let records = name_files(None, &RepoCar::read(&repo)?.records);
		let repo = self.keep(repo).await?;
		let mut spaces = Vec::new();
		for space in AccountMove::spaces(account).await? {
			let name = SmolStr::from(space.to_string());
			let meta = match space.authority == did {
				true => {
					let meta = AccountMove::space_meta(account, &name).await?;
					Some(self.keep(meta).await?)
				}
				false => None,
			};
			let (repo, records) =
				match AccountMove::space_repo(account, &name, &did).await? {
					Some(archive) => {
						let (_, records) =
							RepoArchive::read(&archive, &did, &space)?;
						let records = name_files(Some(&space), &records);
						(Some(self.keep(archive).await?), records)
					}
					None => (None, 0),
				};
			spaces.push(CopiedSpace {
				space: name,
				records,
				meta,
				repo,
			});
		}
		let (files, missing) = self.take_files(account, &did, named).await?;
		let held = CopiedAccount {
			handle: account
				.resolver()
				.resolve(&did)
				.await?
				.handle()
				.map(SmolStr::new),
			did,
			host: account.endpoint().await?,
			taken: Timestamp::now(),
			repo,
			records,
			spaces,
			files,
			missing,
			preferences: AccountMove::preferences(account)
				.await?
				.unwrap_or_default(),
		};
		// another taken at the same time may have cleared what this one kept,
		// and a copy never names what it has lost
		self.check_kept(&held).await?;
		self.0
			.insert(
				&Self::ACCOUNT,
				Bytes::from(json_ext::to_vec_pretty(&held)?),
			)
			.await?;
		// what the one before it named alone is read by nothing now
		let named = held
			.archives()
			.map(Self::archive_path)
			.collect::<Result<HashSet<_>>>()?;
		for path in self.0.list().await? {
			if path.starts_with("archives/") && !named.contains(&path) {
				self.0.remove(&path).await?;
			}
		}
		held.xok()
	}

	/// Copy each file the host lists, and each `named` by a record in the
	/// space beside it, answering those it had and those it did not.
	async fn take_files(
		&self,
		account: &XrpcPds,
		did: &Did,
		named: Vec<(Option<SpaceRef>, Cid)>,
	) -> Result<(Vec<CopiedFile>, Vec<Cid>)> {
		let last = self
			.held()
			.await?
			.map(|held| held.files)
			.unwrap_or_default()
			.into_iter()
			.map(|file| (file.cid.clone(), file))
			.collect::<HashMap<_, _>>();
		let listed = AccountMove::files(account).await?.into_iter().flat_map(
			|(space, cids)| {
				cids.into_iter().map(move |cid| (space.clone(), cid))
			},
		);
		let mut seen = <HashSet<(Option<SmolStr>, Cid)>>::default();
		let (mut files, mut missing) = (Vec::new(), Vec::new());
		for (space, cid) in listed.chain(named).collect::<Vec<_>>() {
			let name =
				space.as_ref().map(|space| SmolStr::from(space.to_string()));
			if !seen.insert((name.clone(), cid.clone())) {
				continue;
			}
			let path = Self::file_path(&cid)?;
			if let Some(file) = last.get(&cid)
				&& self.0.exists(&path).await?
			{
				files.push(CopiedFile {
					space: name,
					..file.clone()
				});
				continue;
			}
			let (bytes, media) = match AccountMove::file_bytes(
				account,
				space.as_ref(),
				did,
				&cid,
			)
			.await
			{
				Ok(file) => file,
				Err(err) if Self::is_lost(&err) => {
					missing.push(cid);
					continue;
				}
				Err(err) => return Err(err),
			};
			if Cid::raw(&bytes) != cid {
				bevybail!("the host answered another file as {cid}");
			}
			let size = bytes.len() as u64;
			self.0.insert(&path, bytes).await?;
			files.push(CopiedFile {
				cid,
				media: media.to_string().into(),
				size,
				space: name,
			});
		}
		(files, missing).xok()
	}

	/// Whether `err` is a host saying it has no such file, rather than that
	/// it could not answer.
	fn is_lost(err: &BevyError) -> bool {
		err.downcast_ref::<XrpcError>().is_some_and(|err| {
			[StatusCode::BAD_REQUEST, StatusCode::NOT_FOUND]
				.contains(&err.status)
		})
	}

	/// What it holds, every archive and file it names being here.
	async fn whole(&self) -> Result<CopiedAccount> {
		let held = self.held().await?.ok_or_else(|| {
			bevyhow!("{} holds no copy of an account", self.0.describe())
		})?;
		self.check_kept(&held).await?;
		held.xok()
	}

	/// Refuse where an archive or a file `held` names is not here.
	async fn check_kept(&self, held: &CopiedAccount) -> Result {
		let paths = held
			.archives()
			.map(Self::archive_path)
			.chain(held.files.iter().map(|file| Self::file_path(&file.cid)))
			.collect::<Result<Vec<_>>>()?;
		for path in paths {
			if !self.0.exists(&path).await? {
				bevybail!("{} has lost `{path}`", self.0.describe());
			}
		}
		OK
	}

	/// Whether `account`, one left closed, was written to after this was
	/// taken: everything `held` is there, or was removed there since.
	async fn is_outrun(
		&self,
		account: &XrpcPds,
		held: &CopiedAccount,
	) -> Result<bool> {
		let there =
			RepoCar::read(&AccountMove::repo(account, &held.did).await?)?;
		let copied = RepoCar::read(&self.read_archive(&held.repo).await?)?;
		// a repo just begun is later than the copy and holds nothing, and one
		// the copy was written into is as it
		if !there.records.is_empty()
			&& there.commit.rev > copied.commit.rev
			&& there.commit.data != copied.commit.data
		{
			return Ok(true);
		}
		for commit in AccountMove::space_commits(account).await? {
			let name = SmolStr::from(commit.space.to_string());
			let repo = held
				.spaces
				.iter()
				.find(|space| space.space == name)
				.and_then(|space| space.repo.as_ref());
			let is_later = match repo {
				Some(repo) => {
					let archive = self.read_archive(repo).await?;
					let (copied, _) =
						RepoArchive::read(&archive, &held.did, &commit.space)?;
					commit.rev > copied.rev && commit.data != copied.data
				}
				None => commit.rev.timestamp() > held.taken,
			};
			if is_later {
				return Ok(true);
			}
		}
		Ok(false)
	}

	/// Make `account`, one arrived at another host and not yet open there,
	/// everything held and nothing else, then compare the two.
	pub async fn write_to(&self, account: &XrpcPds) -> Result<CopiedAccount> {
		let held = self.whole().await?;
		let repo = self.read_archive(&held.repo).await?;
		let tree = RepoCar::read(&repo)?.commit.data;
		AccountMove::write(
			account,
			"com.atproto.repo.importRepo",
			repo,
			MediaType::from_content_type(RepoCar::MEDIA_TYPE),
		)
		.await?;
		let mut kept = Vec::new();
		let mut digests = Vec::new();
		for space in &held.spaces {
			let name = SpaceRef::parse(&space.space)?;
			if let Some(meta) = &space.meta {
				AccountMove::write(
					account,
					"com.atproto.space.importSpaceMeta",
					self.read_archive(meta).await?,
					MediaType::Star,
				)
				.await?;
			}
			if let Some(repo) = &space.repo {
				let archive = self.read_archive(repo).await?;
				let (commit, _) =
					RepoArchive::read(&archive, &held.did, &name)?;
				AccountMove::write(
					account,
					"com.atproto.space.importRepo",
					archive,
					MediaType::Star,
				)
				.await?;
				digests.push((name.clone(), commit.data));
			}
			kept.push(name);
		}
		AccountMove::clear_stale(account, &kept).await?;
		let mut written = <HashSet<Cid>>::default();
		for file in &held.files {
			if written.insert(file.cid.clone()) {
				AccountMove::write(
					account,
					"com.atproto.repo.uploadBlob",
					self.read(Self::file_path(&file.cid)?, &file.cid).await?,
					MediaType::from_content_type(&file.media),
				)
				.await?;
			}
		}
		if !held.preferences.is_null() {
			AccountMove::put_preferences(account, &held.preferences).await?;
		}
		let counts = AccountMove::counts(account).await?;
		if counts.tree != tree
			|| digests.iter().any(|space| !counts.spaces.contains(space))
		{
			bevybail!(
				"{} did not take every record of the copy",
				account.describe()
			);
		}
		for file in &held.files {
			let space =
				file.space.as_deref().map(SpaceRef::parse).transpose()?;
			if !AccountMove::holds(
				account,
				space.as_ref(),
				&held.did,
				&file.cid,
			)
			.await?
			{
				bevybail!(
					"{} did not take the file {}",
					account.describe(),
					file.cid
				);
			}
		}
		held.xok()
	}

	/// Carry on at the host at `url` from this copy, `key` saying who they
	/// are now the host they had does not: their did names the new host, and
	/// the key stays first in its list, any other but the new host's gone from
	/// it.
	///
	/// The did names the new host only once everything is there. A host that
	/// never had the account takes it on the word of a key the did names for
	/// that one call, and one that did by the password they have there, closed
	/// first where it never learned they had left. Where
	/// that one was written to since the copy was taken it keeps what it has,
	/// which is the later.
	///
	/// ## Errors
	/// Errors, the did saying what it did, where the copy or the new host is
	/// missing anything. Done again it carries on from there.
	pub async fn restore(
		&self,
		resolver: &DidResolver,
		key: &OwnKey,
		url: &str,
		arrival: &MoveArrival,
	) -> Result<RestoredAccount> {
		let held = self.whole().await?;
		let did = held.did.clone();
		let url = url.trim_end_matches('/');
		let directory = PlcDirectory::new(&resolver.plc_directory);
		let mut before = directory.latest(&did).await?.ok_or_else(|| {
			bevyhow!("the directory of dids knows nothing of {did}")
		})?;
		let own = SmolStr::from(key.did_key().to_string());
		if !before.rotation_keys.contains(&own) {
			bevybail!("{did} does not name this key as one of its own");
		}
		// one stopped as it spoke for the account left the did naming a key
		// nobody holds
		if let Some(speaking) = self.speaking().await?
			&& speaking.spoken == before
		{
			before = speaking.end(&directory, key, &did).await?;
		}
		let host = AccountMove::describe_host(&did, url).await?;
		if AccountMove::is_known(&did, url).await? {
			let is_named = before.is_at(url);
			let arrived =
				match AccountMove::known_session(&did, url, arrival).await? {
					Some((arrived, false)) => arrived,
					// left for another while it was out of reach, so it never
					// learned that it closed
					Some((arrived, true)) if !is_named => {
						AccountMove::close(&arrived).await?;
						arrived
					}
					Some(_) => {
						bevybail!("{did} is at {url} already: sign in there")
					}
					None => bevybail!(
						"{url} has {did} already: give the password it has there"
					),
				}
				.with_resolver(resolver.clone());
			let is_later = !is_named && self.is_outrun(&arrived, &held).await?;
			if !is_named {
				if !is_later {
					self.write_to(&arrived).await?;
				}
				Self::settle(&directory, key, &before, &arrived).await?;
			}
			AccountMove::activate(&arrived).await?;
			return RestoredAccount {
				account: arrived,
				is_later,
			}
			.xok();
		}
		// the key names one more, which speaks for the account for one call
		let speaking = Es256Key::generate()?;
		let mut spoken = before.clone();
		spoken.verification_methods.insert(
			PlcOperation::SIGNING.into(),
			DidKey::of(&speaking).to_string().into(),
		);
		let spoken = SpeakingKey {
			spoken: spoken.after(&before)?.sign(&key.signer()).await?,
			before,
		};
		self.0
			.insert(
				&Self::SPEAKING,
				Bytes::from(json_ext::to_vec_pretty(&spoken)?),
			)
			.await?;
		directory.submit(&did, &spoken.spoken).await?;
		let arrive = async || {
			let token = ServiceAuth::new(
				did.clone(),
				host.as_str(),
				nsid!("com.atproto.server.createAccount"),
				Timestamp::now(),
			)
			.sign(&speaking)?;
			AccountMove::arrive(
				&did,
				url,
				token.trim_start_matches("Bearer "),
				arrival,
			)
			.await
		};
		let arrived = arrive().await;
		let last = match (spoken.end(&directory, key, &did).await, &arrived) {
			(Ok(last), _) => last,
			(Err(lost), Ok(_)) => return Err(lost),
			(Err(lost), Err(err)) => bevybail!("{err}\n\n{lost}"),
		};
		self.0.remove(&Self::SPEAKING).await?;
		let arrived = arrived?.with_resolver(resolver.clone());
		self.write_to(&arrived).await?;
		Self::settle(&directory, key, &last, &arrived).await?;
		AccountMove::activate(&arrived).await?;
		RestoredAccount {
			account: arrived,
			is_later: false,
		}
		.xok()
	}

	/// The key a restore stopped partway left a did naming, `None` where none
	/// was.
	async fn speaking(&self) -> Result<Option<SpeakingKey>> {
		match self.0.exists(&Self::SPEAKING).await? {
			true => json_ext::from_slice(&self.0.get(&Self::SPEAKING).await?)?,
			false => None,
		}
		.xok()
	}

	/// Have the did of `arrived`, which says `last`, name its host.
	async fn settle(
		directory: &PlcDirectory,
		key: &OwnKey,
		last: &PlcOperation,
		arrived: &XrpcPds,
	) -> Result {
		let asked = AccountMove::recommended(arrived).await?;
		let read = |name: &str| asked[name].clone();
		let next = PlcOperation {
			also_known_as: read("alsoKnownAs").into_serde()?,
			verification_methods: read("verificationMethods").into_serde()?,
			services: read("services").into_serde()?,
			// any other is left off, a person's looking as the lost host's do
			rotation_keys: core::iter::once(SmolStr::from(
				key.did_key().to_string(),
			))
			.chain(read("rotationKeys").into_serde::<Vec<SmolStr>>()?)
			.collect(),
			..last.clone()
		}
		.after(last)?
		.sign(&key.signer())
		.await?;
		directory.submit(PdsProvider::did(arrived), &next).await
	}
}
