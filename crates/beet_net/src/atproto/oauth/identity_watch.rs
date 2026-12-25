//! What finds an [`IdentityChange`]: a user's did as their device last saw it,
//! beside what the public directory says.
use crate::prelude::*;
use beet_core::prelude::*;

impl IdentityChange {
	/// How long a stronger key may undo a change.
	const UNDO: Duration = Duration::from_hours(72);

	/// Observer: remember the did as it is now, and say no more of it.
	pub(crate) fn accept(_: On<AcceptIdentityChange>, mut commands: Commands) {
		commands.queue_async_local(async move |world: AsyncWorld| -> Result {
			let sign_in = world
				.with(|world: &mut World| {
					world.global_mut().remove::<Self>();
					world.get_resource::<UserSignIn>().cloned()
				})
				.await;
			match sign_in {
				Some(sign_in) => sign_in.accept_identity().await,
				None => OK,
			}
		});
	}
}

/// What a device remembers of its user's did.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct SeenIdentity {
	did: Did,
	/// The operation the user has seen, by its cid.
	cid: SmolStr,
	/// The one last found, theirs to be told of where it is another.
	found: SmolStr,
	/// When that was made.
	changed: Timestamp,
	/// Whether more than one key may change the did.
	is_shared: bool,
	/// When the directory was last asked.
	checked: Timestamp,
}

impl SeenIdentity {
	/// `did` as `directory` has it.
	async fn read(directory: &str, did: &Did, now: Timestamp) -> Result<Self> {
		let log = Request::get(format!("{directory}/{did}/log/audit"))
			.send()
			.await?
			.into_result()
			.await?
			.json::<Value>()
			.await?;
		let last = log
			.as_list()?
			.iter()
			.rev()
			.find(|entry| !entry["nullified"].as_bool().unwrap_or_default())
			.ok_or_else(|| bevyhow!("the directory has nothing of {did}"))?;
		let cid = SmolStr::new(last["cid"].as_str()?);
		Self {
			did: did.clone(),
			found: cid.clone(),
			cid,
			changed: Timestamp::parse_rfc3339(last["createdAt"].as_str()?)
				.ok_or_else(|| bevyhow!("{did} was changed at no time"))?,
			is_shared: last["operation"]["rotationKeys"]
				.as_list()
				.is_ok_and(|keys| keys.len() > 1),
			checked: now,
		}
		.xok()
	}

	fn change(&self) -> Option<IdentityChange> {
		(self.is_shared && self.found != self.cid).then(|| IdentityChange {
			changed: self.changed,
			undone_until: self.changed + IdentityChange::UNDO,
		})
	}
}

impl UserSignIn {
	/// What this device remembers of its user's did.
	const IDENTITY: SecretRef = SecretRef::new_static("identity");
	/// How long what it last found is taken as it is.
	const IDENTITY_FRESH: Duration = Duration::from_hours(1);

	/// Land the [`IdentityChange`] of the user signed in, if there is one, on
	/// the global entity of `world`. A did first seen here is taken as it is.
	///
	/// ## Errors
	/// Errors where the directory does not answer.
	pub async fn watch_identity(&self, world: &AsyncWorld) -> Result {
		let did = world
			.with(|world: &mut World| {
				world
					.global_mut()
					.get::<UserAccount>()
					.and_then(|account| account.did.clone())
			})
			.await;
		// a `did:web` is its holder's own document, with no log
		let Some(did) = did.filter(|did| did.method() == DidMethod::Plc) else {
			return OK;
		};
		let now = self.now();
		let seen = self.seen_identity().await?.filter(|seen| seen.did == did);
		let seen = match seen {
			Some(seen) if seen.checked + Self::IDENTITY_FRESH > now => seen,
			seen => {
				let mut found =
					SeenIdentity::read(self.directory(), &did, now).await?;
				if let Some(seen) = seen {
					found.cid = seen.cid;
				}
				self.keep_identity(&found).await?;
				found
			}
		};
		let change = seen.change();
		world
			.with(move |world: &mut World| {
				let mut global = world.global_mut();
				match change {
					Some(change) => global.insert(change),
					None => global.remove::<IdentityChange>(),
				};
			})
			.await;
		OK
	}

	/// Take the did as this device last found it.
	pub async fn accept_identity(&self) -> Result {
		let Some(mut seen) = self.seen_identity().await? else {
			return OK;
		};
		seen.cid = seen.found.clone();
		self.keep_identity(&seen).await
	}

	async fn seen_identity(&self) -> Result<Option<SeenIdentity>> {
		self.store()
			.get(&Self::IDENTITY)
			.await?
			.and_then(|seen| json_ext::from_str(seen.expose()).ok())
			.xok()
	}

	async fn keep_identity(&self, seen: &SeenIdentity) -> Result {
		self.store()
			.overwrite(&Self::IDENTITY, &json_ext::to_string(seen)?, None, None)
			.await?;
		OK
	}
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

	/// A device says once who its user is was changed, whoever did it, until
	/// they say it was them.
	#[beet_core::test]
	async fn says_a_did_changed() {
		let world = crate::oauth::threaded_world();
		let host =
			TestPds::spawn(Did::parse(EmulatorPds::TEST_DID).unwrap()).await;
		let ada = host
			.host
			.create_account("ada.pds.example", Vec::new())
			.await
			.unwrap();
		let store = SecretStore::new(MemorySecretStore::default());
		let device = |hours: fn() -> Timestamp| {
			UserSignIn::new(store.clone(), "https://beetmania.beet.org")
				.with_resolver(host.resolver())
				.with_clock(hours)
		};
		let account = ada.clone();
		world
			.with(move |world: &mut World| {
				world.global_mut().insert(UserAccount {
					did: Some(account),
					..default()
				});
			})
			.await;
		let look = async |device: &UserSignIn| {
			device.watch_identity(&world).await.unwrap();
			world
				.with(|world: &mut World| {
					world.global_mut().get::<IdentityChange>().cloned()
				})
				.await
		};
		let own = OwnKey::generate().unwrap();
		let code = host
			.host
			.create_code(&ada, CodePurpose::Identity)
			.await
			.unwrap();
		host.host
			.add_own_key(&ada, &own.did_key(), &code)
			.await
			.unwrap();
		host.host.settle(&ada).await.unwrap();
		look(&device(Timestamp::now)).await.xpect_none();
		host.set_handle(&ada, "eve.pds.example").await;
		// asked of the directory no more than once an hour
		look(&device(Timestamp::now)).await.xpect_none();
		let later =
			device(|| Timestamp::now() + Duration::from_hours(2));
		look(&later).await.xpect_some();
		look(&later).await.xpect_some();
		later.accept_identity().await.unwrap();
		look(&later).await.xpect_none();
	}
}
