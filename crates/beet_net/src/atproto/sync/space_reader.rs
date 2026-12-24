//! Reading another member's repo in a space, every answer authenticated.
use crate::prelude::*;
use alloc::sync::Arc;
use beet_core::prelude::*;

/// A read of `author`'s repo in a space through a [`SpaceAccess`]: what
/// `XrpcPds` answers for a scope whose author is not its account.
///
/// Each request presents the space credential to the author (the
/// audience), at the author's PDS found through its did document. A call
/// that answers a MAC (a commit, a record, the archive, the operation log)
/// asks for one with a fresh key share encapsulated to the author's
/// `#atproto_kem` key ([`SpaceKem`]), and the answer is refused unless the
/// MAC verifies and covers exactly what was answered ([`SpaceMac`]). A
/// credential the host refuses is replaced and the call sent once more; a
/// MAC that does not match refreshes the author's did document, its KEM
/// key having perhaps rotated, and sends once more.
///
/// A listing (`listRecords`, `listBlobs`) carries no MAC: it is the host's
/// word, each value checked against the cid listed beside it, and a copy is
/// trusted only once its set hash digests to a MAC'd commit
/// ([`SpaceSyncer`]).
#[derive(Debug, Clone)]
pub struct SpaceRepoReader {
	access: SpaceAccess,
	author: Did,
	/// The author's PDS, resolved on first use.
	endpoint: Arc<RwLock<Option<SmolStr>>>,
	/// The author's KEM key, resolved on first use and on a mismatch.
	kem: Arc<RwLock<Option<DidKey>>>,
}

/// The secret one request's MAC is keyed by, and the share that derives it.
struct MacKey {
	profile: MacProfile,
	share: DidKey,
	secret: [u8; 32],
}

impl SpaceRepoReader {
	/// The page size every listing asks for.
	const PAGE: &'static str = "100";

	/// `author`'s repo in the space `access` reaches.
	pub fn new(access: SpaceAccess, author: Did) -> Self {
		Self {
			access,
			author,
			endpoint: default(),
			kem: default(),
		}
	}

	/// The author whose repo this reads.
	pub fn author(&self) -> &Did { &self.author }

	/// The access this reads through.
	pub fn access(&self) -> &SpaceAccess { &self.access }

	fn scope(&self) -> RepoScope {
		RepoScope::space(self.access.space().clone(), self.author.clone())
	}

	fn uri(&self, collection: &Nsid, rkey: &Rkey) -> AtUri {
		AtUri::scoped(
			self.author.clone(),
			self.scope(),
			collection.clone(),
			rkey.clone(),
		)
	}

	async fn endpoint(&self) -> Result<SmolStr> {
		let held = self
			.endpoint
			.read()
			.unwrap_or_else(bevy::platform::sync::PoisonError::into_inner)
			.clone();
		if let Some(endpoint) = held {
			return Ok(endpoint);
		}
		let document = self.access.resolver().resolve(&self.author).await?;
		let endpoint = document.pds_endpoint()?;
		self.remember(&document)?;
		*self
			.endpoint
			.write()
			.unwrap_or_else(bevy::platform::sync::PoisonError::into_inner) =
			Some(endpoint.clone());
		endpoint.xok()
	}

	fn remember(&self, document: &DidDocument) -> Result {
		*self
			.kem
			.write()
			.unwrap_or_else(bevy::platform::sync::PoisonError::into_inner) =
			Some(document.kem_key()?);
		OK
	}

	/// The author's KEM key, its did document resolved afresh when
	/// `refresh`.
	async fn kem_key(&self, refresh: bool) -> Result<DidKey> {
		let held = self
			.kem
			.read()
			.unwrap_or_else(bevy::platform::sync::PoisonError::into_inner)
			.clone();
		match (held, refresh) {
			(Some(key), false) => key.xok(),
			_ => {
				let document =
					self.access.resolver().resolve(&self.author).await?;
				self.remember(&document)?;
				document.kem_key()
			}
		}
	}

	/// Call `method` with `params` beside the space and the repo, asking
	/// for `profile`'s MAC, and read the answer through `parse`. See the
	/// type docs for the two retries.
	async fn read<T>(
		&self,
		method: &str,
		params: &[(&str, &str)],
		profile: Option<MacProfile>,
		parse: impl Fn(&HeaderMap, &[u8], Option<&MacKey>) -> Result<T>,
	) -> Result<T> {
		let mut rekeyed = false;
		loop {
			let (response, mac) =
				self.send(method, params, profile, &mut rekeyed).await?;
			let headers = response.headers().clone();
			let bytes = response.bytes().await?;
			match parse(&headers, &bytes, mac.as_ref()) {
				Err(err) if InvalidSpaceMac::of(&err).is_some() && !rekeyed => {
					rekeyed = true;
				}
				answer => return answer,
			}
		}
	}

	/// The answer [`read`](Self::read) parses, its body unread, and the MAC
	/// asked of it: `rekeyed` is whether the author's KEM key was refreshed.
	async fn send(
		&self,
		method: &str,
		params: &[(&str, &str)],
		profile: Option<MacProfile>,
		rekeyed: &mut bool,
	) -> Result<(Response, Option<MacKey>)> {
		let url = format!("{}/xrpc/{method}", self.endpoint().await?);
		let space = self.access.space().to_string();
		let mut reauthorized = false;
		loop {
			let mac = match profile {
				Some(profile) => {
					let (share, secret) =
						SpaceKem::encapsulate(&self.kem_key(*rekeyed).await?)?;
					Some(MacKey {
						profile,
						share,
						secret,
					})
				}
				None => None,
			};
			let mut request = Request::get(url.as_str())
				.with_param("space", &space)
				.with_param("repo", self.author.as_str());
			for (key, value) in params {
				request = request.with_param(key, value);
			}
			if let Some(mac) = &mac {
				request = request.with_header_raw(
					"accept-signature",
					&SpaceMac::request(mac.profile, &mac.share)?,
				);
			}
			let response = self
				.access
				.sign(request, &self.author)
				.await?
				.send()
				.await?;
			if !response.status().is_ok() {
				let status = response.status();
				let error = XrpcError::read(method, response).await;
				if status == StatusCode::UNAUTHORIZED && !reauthorized {
					reauthorized = true;
					self.access.invalidate().await;
					continue;
				}
				if error.error == InvalidSpaceMac::NAME && !*rekeyed {
					*rekeyed = true;
					continue;
				}
				return Err(error.into());
			}
			return (response, mac).xok();
		}
	}

	/// The record at `rkey`, its MAC covering its uri and cid and its value
	/// hashing to that cid, `None` when there is none.
	pub async fn get_record(
		&self,
		collection: &Nsid,
		rkey: &Rkey,
	) -> Result<Option<RecordEntry>> {
		let uri = self.uri(collection, rkey);
		let read = self
			.read(
				"com.atproto.space.getRecord",
				&[("collection", collection.as_str()), ("rkey", rkey.as_str())],
				Some(MacProfile::Record),
				|headers, body, mac| {
					let entry = json_ext::from_slice::<RecordEntry>(body)?;
					let mac = mac.ok_or_else(|| {
						bevyhow!("a record read asks for a MAC")
					})?;
					if entry.uri != uri {
						bevybail!(
							"asked for {uri}, the host answered {}",
							entry.uri
						);
					}
					SpaceMac::verify_record(
						&uri,
						&entry.cid,
						&mac.share,
						&mac.secret,
						headers,
					)?;
					if entry.value.cid() != entry.cid {
						bevybail!(
							"{uri}'s value does not hash to the cid its MAC covers"
						);
					}
					entry.xok()
				},
			)
			.await;
		match read {
			Ok(entry) => Ok(Some(entry)),
			Err(err) if XrpcError::is(&err, "RecordNotFound") => Ok(None),
			Err(err) => Err(err),
		}
	}

	/// Every record of `collection`, in rkey order, each value checked
	/// against the cid listed beside it.
	pub async fn list_records(
		&self,
		collection: &Nsid,
	) -> Result<Vec<RecordEntry>> {
		let mut records = Vec::new();
		let mut cursor: Option<SmolStr> = None;
		loop {
			let mut params = vec![
				("collection", collection.as_str()),
				("limit", Self::PAGE),
			];
			if let Some(cursor) = &cursor {
				params.push(("cursor", cursor.as_str()));
			}
			let page = self
				.read(
					"com.atproto.space.listRecords",
					&params,
					None,
					|_, body, _| Value::parse_json(core::str::from_utf8(body)?),
				)
				.await?;
			let listed = page["records"].as_list()?;
			for record in listed {
				let entry = RecordEntry {
					uri: self.uri(
						&Nsid::parse(record["collection"].as_str()?)?,
						&Rkey::parse(record["rkey"].as_str()?)?,
					),
					cid: Cid::parse(record["cid"].as_str()?)?,
					value: AtprotoValue::from_wire(record["value"].clone())?,
				};
				if entry.value.cid() != entry.cid {
					bevybail!(
						"{}'s value does not hash to its listed cid",
						entry.uri
					);
				}
				records.push(entry);
			}
			cursor = page["cursor"].as_str().ok().map(SmolStr::new);
			if cursor.is_none() || listed.is_empty() {
				records.sort_by(|left, right| left.rkey().cmp(right.rkey()));
				return records.xok();
			}
		}
	}

	/// Every record of the repo, its address and cid alone, in path order.
	pub async fn list_refs(&self) -> Result<Vec<StrongRef>> {
		let mut refs = Vec::new();
		let mut cursor: Option<SmolStr> = None;
		loop {
			let mut params =
				vec![("excludeValues", "true"), ("limit", Self::PAGE)];
			if let Some(cursor) = &cursor {
				params.push(("cursor", cursor.as_str()));
			}
			let page = self
				.read(
					"com.atproto.space.listRecords",
					&params,
					None,
					|_, body, _| Value::parse_json(core::str::from_utf8(body)?),
				)
				.await?;
			let listed = page["records"].as_list()?;
			for record in listed {
				refs.push(StrongRef::new(
					self.uri(
						&Nsid::parse(record["collection"].as_str()?)?,
						&Rkey::parse(record["rkey"].as_str()?)?,
					),
					Cid::parse(record["cid"].as_str()?)?,
				));
			}
			cursor = page["cursor"].as_str().ok().map(SmolStr::new);
			if cursor.is_none() || listed.is_empty() {
				refs.sort_by_key(|reference| {
					RepoArchive::path(
						reference.uri.collection(),
						reference.uri.rkey(),
					)
				});
				return refs.xok();
			}
		}
	}

	/// The blob `cid` as it arrives, unchecked, `None` when the repo holds
	/// none.
	pub async fn open_blob(&self, cid: &Cid) -> Result<Option<Response>> {
		match self
			.send(
				"com.atproto.space.getBlob",
				&[("cid", cid.as_str())],
				None,
				&mut false,
			)
			.await
		{
			Ok((response, _)) => Ok(Some(response)),
			Err(err) if XrpcError::is(&err, "BlobNotFound") => Ok(None),
			Err(err) => Err(err),
		}
	}

	/// The cid of every blob the repo holds, in cid order.
	pub async fn list_blobs(&self) -> Result<Vec<Cid>> {
		let mut cids = Vec::new();
		let mut cursor: Option<SmolStr> = None;
		loop {
			let mut params = vec![("limit", Self::PAGE)];
			if let Some(cursor) = &cursor {
				params.push(("cursor", cursor.as_str()));
			}
			let page = self
				.read(
					"com.atproto.space.listBlobs",
					&params,
					None,
					|_, body, _| Value::parse_json(core::str::from_utf8(body)?),
				)
				.await?;
			let listed = page["cids"]
				.as_list()?
				.iter()
				.map(|cid| Cid::parse(cid.as_str()?))
				.collect::<Result<Vec<_>>>()?;
			let done = listed.is_empty();
			cids.extend(listed);
			cursor = page["cursor"].as_str().ok().map(SmolStr::new);
			if cursor.is_none() || done {
				cids.sort();
				return cids.xok();
			}
		}
	}

	/// The commit `body` holds under `commit`, checked to be this repo's and
	/// the one `headers`' MAC covers.
	fn commit(
		&self,
		headers: &HeaderMap,
		body: &Value,
		mac: Option<&MacKey>,
	) -> Result<SpaceCommit> {
		let commit = SpaceCommit::from_value(&body["commit"])?;
		commit.check(&self.author, self.access.space())?;
		let mac =
			mac.ok_or_else(|| bevyhow!("a commit read asks for a MAC"))?;
		SpaceMac::verify_commit(&commit, &mac.share, &mac.secret, headers)?;
		commit.xok()
	}

	/// The repo's latest commit, MAC verified, `None` for a repo never
	/// written.
	pub async fn latest_commit(&self) -> Result<Option<SpaceCommit>> {
		match self
			.read(
				"com.atproto.space.getLatestCommit",
				&[],
				Some(MacProfile::Commit),
				|headers, body, mac| {
					self.commit(
						headers,
						&Value::parse_json(core::str::from_utf8(body)?)?,
						mac,
					)
				},
			)
			.await
		{
			Ok(commit) => Ok(Some(commit)),
			Err(err) if XrpcError::is(&err, "RepoNotFound") => Ok(None),
			Err(err) => Err(err),
		}
	}

	/// The operation log after `since`, every page's commit MAC verified and
	/// every inlined value checked against its op's cid; the commit answered
	/// is the last page's.
	pub async fn list_repo_ops(&self, since: Option<Tid>) -> Result<RepoOps> {
		let since = since.map(|since| since.to_string());
		let mut ops = Vec::new();
		let mut cursor: Option<SmolStr> = None;
		loop {
			let mut params = vec![("limit", Self::PAGE)];
			if let Some(since) = &since {
				params.push(("since", since.as_str()));
			}
			if let Some(cursor) = &cursor {
				params.push(("cursor", cursor.as_str()));
			}
			let (page, commit) = self
				.read(
					"com.atproto.space.listRepoOps",
					&params,
					Some(MacProfile::Commit),
					|headers, body, mac| {
						let page =
							Value::parse_json(core::str::from_utf8(body)?)?;
						let commit = self.commit(headers, &page, mac)?;
						(page, commit).xok()
					},
				)
				.await?;
			let listed = page["ops"]
				.as_list()?
				.iter()
				.map(|op| {
					let op = op.clone().into_serde::<RepoOp>()?;
					if let (Some(value), Some(cid)) = (&op.value, &op.cid)
						&& &value.cid() != cid
					{
						bevybail!(
							"the op at {} inlines a value that does not hash to its cid",
							self.uri(&op.collection, &op.rkey)
						);
					}
					op.xok()
				})
				.collect::<Result<Vec<_>>>()?;
			let done = listed.is_empty();
			ops.extend(listed);
			cursor = page["cursor"].as_str().ok().map(SmolStr::new);
			if cursor.is_none() || done {
				return RepoOps { ops, commit }.xok();
			}
		}
	}

	/// The repo whole, its archive verified against its commit and the
	/// commit against the MAC its answer carries, `None` for a repo never
	/// written.
	pub async fn get_repo(
		&self,
	) -> Result<Option<(SpaceCommit, Vec<ArchiveRecord>)>> {
		match self
			.read(
				"com.atproto.space.getRepo",
				&[],
				Some(MacProfile::Commit),
				|headers, body, mac| {
					let (commit, records) = RepoArchive::read(
						body,
						&self.author,
						self.access.space(),
					)?;
					let mac = mac.ok_or_else(|| {
						bevyhow!("an archive read asks for a MAC")
					})?;
					SpaceMac::verify_commit(
						&commit,
						&mac.share,
						&mac.secret,
						headers,
					)?;
					(commit, records).xok()
				},
			)
			.await
		{
			Ok(repo) => Ok(Some(repo)),
			Err(err) if XrpcError::is(&err, "RepoNotFound") => Ok(None),
			Err(err) => Err(err),
		}
	}
}
