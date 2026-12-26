//! [`SpaceMove`]: what a user keeps for a package that went to another
//! account, carried to its new address.
use crate::prelude::*;
use beet_core::prelude::*;

/// What a user keeps for a package that moved ([`MovedRecord`]), each part
/// keyed by the account the package was at: the permissions they authorized
/// it in their home ([`Authorizations`]), the upstream their space on this
/// device follows ([`UpstreamRecord`]), and their space for it in their
/// account. Carried once they agree ([`carry`](Self::carry)), since the new
/// account is another party.
///
/// What they already keep for the package at its new address stays as it is,
/// and nothing of the old address's is deleted but an authorization, which
/// would otherwise still let the old one in. A space carried names its new
/// address as its upstream, so it is offered once.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// # async_ext::block_on(async {
/// let home = TableStore::new(InMemoryTableStore::new());
/// let from = PackageAddress::parse("@did:web:ada.example/site")?;
/// let to = PackageAddress::parse("@did:web:garden.example/site")?;
/// let theme = Nsid::parse("com.example.theme")?;
/// let read = Permission::new(&theme, CollectionSource::Home, &[PermissionAction::Read])?;
/// Authorizations::new(home.clone()).authorize(&from, &[read]).await?;
///
/// let space_move = SpaceMove::new(vec![from.clone()], UpstreamRecord::new(to.clone()))
/// 	.with_home(home.clone());
/// space_move.is_empty().await?.xpect_false();
/// space_move.carry().await?;
/// Authorizations::new(home.clone()).get(&to).await?.xpect_some();
/// Authorizations::new(home).get(&from).await?.xpect_none();
/// space_move.is_empty().await?.xpect_true();
/// # Ok::<_, BevyError>(())
/// # })
/// # .unwrap();
/// ```
#[derive(Debug, Clone, SetWith)]
pub struct SpaceMove {
	/// Where the package was, each by account and name.
	#[set_with(skip)]
	from: Vec<PackageAddress>,
	/// The package as it is now.
	#[set_with(skip)]
	upstream: UpstreamRecord,
	/// The user's home.
	#[set_with(into)]
	home: Option<TableStore>,
	/// The user's space for the package on this device.
	#[set_with(into)]
	device: Option<TableStore>,
	/// The user's account.
	#[set_with(into)]
	account: Option<Pds>,
}

impl SpaceMove {
	/// What is kept for the package at each of `from`, now at `upstream`,
	/// nowhere yet.
	pub fn new(from: Vec<PackageAddress>, upstream: UpstreamRecord) -> Self {
		Self {
			from: from.into_iter().map(|address| address.unpinned()).collect(),
			upstream,
			home: None,
			device: None,
			account: None,
		}
	}

	/// Whether nothing is kept for the package where it was.
	///
	/// ## Errors
	/// Errors when the home or this device's space does not read.
	pub async fn is_empty(&self) -> Result<bool> {
		if let Some(home) = &self.home {
			let authorizations = Authorizations::new(home.clone());
			for from in &self.from {
				if authorizations.get(from).await?.is_some() {
					return false.xok();
				}
			}
		}
		if let Some(device) = &self.device
			&& self.follows_old(device).await?
		{
			return false.xok();
		}
		match self.account_spaces().await {
			Ok(spaces) => spaces.is_empty().xok(),
			// asked again at the next launch
			Err(err) => {
				warn!("what the account keeps did not read: {err}");
				true.xok()
			}
		}
	}

	/// Carry all of it to the package's new address.
	///
	/// ## Errors
	/// Errors when a store or the account does not read, or refuses a write;
	/// carrying again carries what is left.
	pub async fn carry(&self) -> Result {
		// the account first, the one part that crosses a network
		for old in self.account_spaces().await? {
			self.carry_space(&old).await?;
		}
		if let Some(device) = &self.device
			&& self.follows_old(device).await?
		{
			device
				.table::<Rkeyed<UpstreamRecord>>()
				.put(self.upstream_record())
				.await?;
		}
		if let Some(home) = &self.home {
			let authorizations = Authorizations::new(home.clone());
			let to = &self.upstream.package;
			for from in &self.from {
				let Some(old) = authorizations.get(from).await? else {
					continue;
				};
				// what they answered the package where it is now stands
				let held = authorizations
					.get(to)
					.await?
					.map(|held| held.permissions)
					.unwrap_or_default();
				let permissions = [old.permissions, held].concat();
				authorizations.authorize(to, &permissions).await?;
				authorizations.revoke(from, None).await?;
			}
		}
		OK
	}

	/// The upstream as the space that follows it keeps it.
	fn upstream_record(&self) -> Rkeyed<UpstreamRecord> {
		Rkeyed::new(UpstreamRecord::rkey(), self.upstream.clone())
	}

	/// Whether `upstream` is where the package was.
	fn is_old(&self, upstream: &UpstreamRecord) -> bool {
		self.from.contains(&upstream.package.unpinned())
	}

	/// Whether the user's space in `store` follows the package where it was.
	async fn follows_old(&self, store: &TableStore) -> Result<bool> {
		store
			.table::<Rkeyed<UpstreamRecord>>()
			.get(UpstreamRecord::rkey())
			.await?
			.is_some_and(|upstream| self.is_old(&upstream))
			.xok()
	}

	/// Each space of the account's that follows the package where it was. One
	/// the session may not read stays where it is, saying so: signed in to
	/// since the package moved, its permission is for the new address alone.
	///
	/// ## Errors
	/// Errors where the account's host is out of reach, so nothing is taken
	/// for carried that was only not read.
	async fn account_spaces(&self) -> Result<Vec<Pds>> {
		let Some(account) = &self.account else {
			return Vec::new().xok();
		};
		let mut spaces = Vec::new();
		for from in &self.from {
			let space = UpstreamRecord::new(from.clone())
				.space_of(account.did().clone())?;
			match self.follows_old_space(account.space(space)?).await {
				Ok(space) => spaces.extend(space),
				Err(err) if Pds::is_refused(&err) => warn!(
					"what {} keeps for `{from}` is not this session's to \
					 read, so it stays there: {err}",
					account.did()
				),
				Err(err) => return Err(err),
			}
		}
		spaces.xok()
	}

	/// `space` where it is there and follows the package where it was.
	async fn follows_old_space(&self, space: Pds) -> Result<Option<Pds>> {
		if space.get_space().await?.is_none() {
			return Ok(None);
		}
		space
			.get::<UpstreamRecord>(&UpstreamRecord::rkey())
			.await?
			.filter(|upstream| self.is_old(&upstream.value))
			.map(|_| space)
			.xok()
	}

	/// What a space holds of itself, and so never goes with a package.
	const STAYS: [Nsid; 3] = [
		UpstreamRecord::COLLECTION,
		ActiveRuntimeRecord::COLLECTION,
		RuntimeCopyRecord::COLLECTION,
	];

	/// Copy every record of the space `old` into the one following the
	/// package now, but those it already holds, each with its blobs.
	async fn carry_space(&self, old: &Pds) -> Result {
		let space = self.upstream.space_of(old.did().clone())?;
		let new = old.space(space)?;
		new.create_space().await?;
		let mut report = ConvergeReport::default();
		for named in old.list_refs().await? {
			let (collection, rkey) = (named.uri.collection(), named.uri.rkey());
			// which runtime kept its records was the package's as it was named,
			// and each device tells the runtime of the one it is now
			if Self::STAYS.contains(collection)
				|| new.get_record(collection, rkey).await?.is_some()
			{
				continue;
			}
			if let Some(entry) = old.get_record(collection, rkey).await? {
				new.converge_copy(
					old,
					collection,
					entry.into_rkeyed(),
					&mut report,
				)
				.await?;
			}
		}
		new.put(&self.upstream_record()).await?;
		// whole there, so it is offered no more
		old.put(&self.upstream_record()).await?;
		OK
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	const OLD: &str = "@did:web:ada.example/site";
	const NEW: &str = "@did:web:garden.example/site";

	fn address(address: &str) -> PackageAddress {
		PackageAddress::parse(address).unwrap()
	}

	fn space_move() -> SpaceMove {
		SpaceMove::new(vec![address(OLD)], UpstreamRecord::new(address(NEW)))
	}

	/// The space on this device follows the package where it is now, and one
	/// following another package is left alone.
	#[beet_core::test]
	async fn follows_on_the_device() {
		let store = TableStore::new(InMemoryTableStore::new());
		let upstreams = store.table::<Rkeyed<UpstreamRecord>>();
		let follow = async |address: PackageAddress| {
			upstreams
				.put(Rkeyed::new(
					UpstreamRecord::rkey(),
					UpstreamRecord::new(address),
				))
				.await
				.unwrap();
		};
		let space_move = space_move().with_device(store.clone());
		space_move.is_empty().await.unwrap().xpect_true();
		follow(address("@did:web:ada.example/other")).await;
		space_move.is_empty().await.unwrap().xpect_true();
		follow(address(&format!("{OLD}@1.2"))).await;
		space_move.is_empty().await.unwrap().xpect_false();
		space_move.carry().await.unwrap();
		upstreams
			.get(UpstreamRecord::rkey())
			.await
			.unwrap()
			.unwrap()
			.package
			.xpect_eq(address(NEW));
		space_move.is_empty().await.unwrap().xpect_true();
	}

	/// An account out of reach carries nothing, so the device still follows
	/// the package where it was and the user is asked again.
	#[cfg(all(
		feature = "ureq",
		feature = "atproto",
		not(target_arch = "wasm32")
	))]
	#[beet_core::test]
	async fn an_account_out_of_reach_is_asked_again() {
		let store = TableStore::new(InMemoryTableStore::new());
		store
			.table::<Rkeyed<UpstreamRecord>>()
			.put(Rkeyed::new(
				UpstreamRecord::rkey(),
				UpstreamRecord::new(address(OLD)),
			))
			.await
			.unwrap();
		// nothing listens at the discard port
		let account = Pds::new(
			XrpcPds::new(Did::parse("did:web:bob.example").unwrap())
				.with_endpoint("http://127.0.0.1:9")
				.with_auth(Some(NoAuth)),
		);
		let space_move = space_move()
			.with_device(store.clone())
			.with_account(account);
		space_move.carry().await.unwrap_err();
		space_move.is_empty().await.unwrap().xpect_false();
	}

	/// Everything the account keeps for the package goes, its files too, a
	/// record already kept at the new address winning, and is offered once.
	#[beet_core::test]
	async fn carries_the_accounts_space() {
		let account = Pds::temp();
		let space = |upstream: &str| {
			let space = UpstreamRecord::new(address(upstream))
				.space_of(account.did().clone())
				.unwrap();
			account.space(space).unwrap()
		};
		let note = nsid!("com.example.note");
		let write = async |space: &Pds, rkey: &str, value: Value| {
			space
				.put_record(
					&note,
					Rkeyed::new(
						Rkey::parse(rkey).unwrap(),
						AtprotoValue::try_from(value).unwrap(),
					),
				)
				.await
				.unwrap();
		};
		let (old, new) = (space(OLD), space(NEW));
		old.create_space().await.unwrap();
		new.create_space().await.unwrap();
		let picture = old.upload_blob("png", MediaType::Png).await.unwrap();
		write(
			&old,
			"one",
			value!({
				"$type": "com.example.note",
				"image": (Value::from_serde(&picture).unwrap()),
			}),
		)
		.await;
		let text = |text: &str| value!({ "$type": "com.example.note", "text": (text) });
		write(&old, "two", text("old")).await;
		write(&new, "two", text("new")).await;
		let space_move = space_move().with_account(account.clone());
		// a space following nothing is not known to be the package's
		space_move.is_empty().await.unwrap().xpect_true();
		old.put(&Rkeyed::new(
			UpstreamRecord::rkey(),
			UpstreamRecord::new(address(OLD)),
		))
		.await
		.unwrap();
		space_move.is_empty().await.unwrap().xpect_false();

		space_move.carry().await.unwrap();
		new.get_blob(&picture.cid)
			.await
			.unwrap()
			.unwrap()
			.xpect_eq("png");
		new.list_records(&note)
			.await
			.unwrap()
			.into_iter()
			.map(|entry| Value::from(entry.value)["text"].clone())
			.collect::<Vec<_>>()
			.xpect_eq(vec![Value::Null, Value::str("new")]);
		space_move.is_empty().await.unwrap().xpect_true();
		// where it was it stays, and readable
		old.list_records(&note).await.unwrap().len().xpect_eq(2);
	}
}
