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
/// new. A copy holds their private spaces as they are, sealed with nothing:
/// whoever reads the store reads them. It is the account as last taken, so a
/// store that keeps versions is what goes further back.
///
/// ```text
/// account.json        whose it is, when it was taken and what it holds
/// repo.car            the public repo
/// spaces/<id>/repo.car    the account's repo in a space
/// spaces/<id>/space.car   a space of its own: who is in it, and its policy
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
	/// How many records its public repo has.
	pub records: u64,
	/// Each private space it keeps a repo in.
	pub spaces: Vec<CopiedSpace>,
	/// Each file, once for each repo naming it.
	pub files: Vec<CopiedFile>,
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
	/// Whether the space itself is the account's, so is held too.
	pub own: bool,
	/// Whether the account ever wrote to it.
	pub written: bool,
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
		)
	}
}

impl AccountCopy {
	const ACCOUNT: FwdPath = fwd_path!("account.json");
	const REPO: &'static str = "repo.car";
	const PUBLIC: FwdPath = fwd_path!("repo.car");
	const SPACE: &'static str = "space.car";

	/// The copy kept in `store`, which holds one account and nothing else.
	pub fn new(store: BlobStore) -> Self { Self(store) }

	fn space_path(space: &str, name: &str) -> Result<FwdPath> {
		// a space's name is longer than some stores let a file's be
		FwdPath::new(format!("spaces/{}/{name}", Cid::raw(space.as_bytes())))
	}

	fn file_path(cid: &Cid) -> Result<FwdPath> {
		FwdPath::new(format!("files/{cid}"))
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
		// the files first, so an archive never names one that is not here
		let files = self.take_files(account, &did).await?;
		let repo = AccountMove::repo(account, &did).await?;
		let records = RepoCar::read(&repo)?.records.len() as u64;
		self.0.insert(&Self::PUBLIC, repo).await?;
		let mut spaces = Vec::new();
		for space in AccountMove::spaces(account).await? {
			let name = SmolStr::from(space.to_string());
			let own = space.authority == did;
			if own {
				let meta = AccountMove::space_meta(account, &name).await?;
				self.0
					.insert(&Self::space_path(&name, Self::SPACE)?, meta)
					.await?;
			}
			let archive = AccountMove::space_repo(account, &name, &did).await?;
			let written = archive.is_some();
			let records = match archive {
				Some(archive) => {
					let (_, records) =
						RepoArchive::read(&archive, &did, &space)?;
					self.0
						.insert(&Self::space_path(&name, Self::REPO)?, archive)
						.await?;
					records.len() as u64
				}
				None => 0,
			};
			spaces.push(CopiedSpace {
				space: name,
				records,
				own,
				written,
			});
		}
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
			records,
			spaces,
			files,
			preferences: AccountMove::preferences(account)
				.await?
				.unwrap_or_default(),
		};
		self.0
			.insert(
				&Self::ACCOUNT,
				Bytes::from(json_ext::to_vec_pretty(&held)?),
			)
			.await?;
		held.xok()
	}

	async fn take_files(
		&self,
		account: &XrpcPds,
		did: &Did,
	) -> Result<Vec<CopiedFile>> {
		let last = self
			.held()
			.await?
			.map(|held| held.files)
			.unwrap_or_default()
			.into_iter()
			.map(|file| (file.cid.clone(), file))
			.collect::<HashMap<_, _>>();
		let mut files = Vec::new();
		for (space, cids) in AccountMove::files(account).await? {
			let name = space.as_ref().map(|space| space.to_string().into());
			for cid in cids {
				let path = Self::file_path(&cid)?;
				let file = match last.get(&cid) {
					Some(file) if self.0.exists(&path).await? => CopiedFile {
						space: name.clone(),
						..file.clone()
					},
					_ => {
						let (bytes, media) = AccountMove::file_bytes(
							account,
							space.as_ref(),
							did,
							&cid,
						)
						.await?;
						if Cid::raw(&bytes) != cid {
							bevybail!(
								"the host answered another file as {cid}"
							);
						}
						let size = bytes.len() as u64;
						self.0.insert(&path, bytes).await?;
						CopiedFile {
							cid,
							media: media.to_string().into(),
							size,
							space: name.clone(),
						}
					}
				};
				files.push(file);
			}
		}
		files.xok()
	}

	/// Write everything held into `account`, one arrived at another host and
	/// not yet open there.
	pub async fn write_to(&self, account: &XrpcPds) -> Result<CopiedAccount> {
		let held = self.held().await?.ok_or_else(|| {
			bevyhow!("{} holds no copy of an account", self.0.describe())
		})?;
		let read = async |path: FwdPath| self.0.get(&path).await;
		AccountMove::write(
			account,
			"com.atproto.repo.importRepo",
			read(Self::PUBLIC).await?,
			MediaType::from_content_type(RepoCar::MEDIA_TYPE),
		)
		.await?;
		for space in &held.spaces {
			for (holds, name, method) in [
				(space.own, Self::SPACE, "com.atproto.space.importSpaceMeta"),
				(space.written, Self::REPO, "com.atproto.space.importRepo"),
			] {
				if holds {
					let archive =
						read(Self::space_path(&space.space, name)?).await?;
					AccountMove::write(
						account,
						method,
						archive,
						MediaType::Star,
					)
					.await?;
				}
			}
		}
		let mut written = <HashSet<Cid>>::default();
		for file in &held.files {
			if written.insert(file.cid.clone()) {
				AccountMove::write(
					account,
					"com.atproto.repo.uploadBlob",
					read(Self::file_path(&file.cid)?).await?,
					MediaType::from_content_type(&file.media),
				)
				.await?;
			}
		}
		if !held.preferences.is_null() {
			AccountMove::put_preferences(account, &held.preferences).await?;
		}
		held.xok()
	}

	/// Carry on at the host at `url` from this copy, `key` saying who they
	/// are now the host they had does not: their did names the new host, and
	/// the key stays first in its list, any other but the new host's gone from
	/// it. Nothing the network sees changes
	/// but at the end, and one interrupted is done again.
	pub async fn restore(
		&self,
		resolver: &DidResolver,
		key: &OwnKey,
		url: &str,
		arrival: &MoveArrival,
	) -> Result<XrpcPds> {
		let held = self.held().await?.ok_or_else(|| {
			bevyhow!("{} holds no copy of an account", self.0.describe())
		})?;
		let did = held.did;
		let directory = PlcDirectory::new(&resolver.plc_directory);
		let sign =
			async |change: &(dyn Sync + Fn(&mut PlcOperation) -> Result)| {
				let last = directory.latest(&did).await?.ok_or_else(|| {
					bevyhow!("the directory of dids knows nothing of {did}")
				})?;
				if !last
					.rotation_keys
					.iter()
					.any(|held| *held == key.did_key().to_string())
				{
					bevybail!("{did} does not name this key as one of its own");
				}
				let mut next = last.clone();
				change(&mut next)?;
				let next = next.after(&last)?.sign(&key.signer()).await?;
				directory.submit(&did, &next).await
			};
		// the key names one more, which speaks for the account until it is in
		let speaking = Es256Key::generate()?;
		sign(&|operation| {
			operation.verification_methods.insert(
				PlcOperation::SIGNING.into(),
				DidKey::of(&speaking).to_string().into(),
			);
			OK
		})
		.await?;
		let host = AccountMove::describe_host(&did, url).await?;
		let token = ServiceAuth::new(
			did.clone(),
			host.as_str(),
			nsid!("com.atproto.server.createAccount"),
			Timestamp::now(),
		)
		.sign(&speaking)?;
		let arrived = AccountMove::arrive(
			&did,
			url,
			token.trim_start_matches("Bearer "),
			arrival,
		)
		.await?
		.with_resolver(resolver.clone());
		self.write_to(&arrived).await?;
		let moving = AccountMove::over(arrived.clone(), arrived.clone());
		let asked = moving.credentials().await?;
		sign(&|operation| {
			let read = |name: &str| asked[name].clone();
			operation.also_known_as = read("alsoKnownAs").into_serde()?;
			operation.verification_methods =
				read("verificationMethods").into_serde()?;
			operation.services = read("services").into_serde()?;
			// any other is left off, a person's looking as the lost host's do
			operation.rotation_keys =
				core::iter::once(SmolStr::from(key.did_key().to_string()))
					.chain(read("rotationKeys").into_serde::<Vec<SmolStr>>()?)
					.collect();
			OK
		})
		.await?;
		moving.open().await?;
		arrived.xok()
	}
}
