//! [`CallbackGate`]: what a vendor posts to a package, and whose it is.
use crate::prelude::*;
use alloc::sync::Arc;
use beet_core::prelude::*;
use bytes::Bytes;
use serde::Deserialize;
use serde::Serialize;

/// How one vendor's callbacks are told from anyone else's and which of its
/// customers each is for, ie WhatsApp's signature over the body and the
/// number a message came to: the swappable half of a
/// [`PartitionAction::Callback`] route, beside it on its entity.
///
/// A vendor posts what it has for every customer of one application to one
/// address, so what arrives names a customer of the vendor's and never an
/// account of the package's. The account a name is of is the one that last
/// proved it holds it ([`CallbackProvider::prove`]), and no other is told.
#[derive(Clone, Component)]
pub struct CallbackGate(Arc<dyn CallbackProvider>);

/// One vendor, as a [`CallbackGate`] asks it.
pub trait CallbackProvider: 'static + Send + Sync {
	/// The vendor, ie `whatsapp`, what its names are the vendor's by and an
	/// account's token for it is kept under.
	fn id(&self) -> SmolStr;

	/// How long the vendor is kept waiting for what became of one post. It
	/// posts for every customer to one address and gives up on one that is
	/// slow, so whoever takes longer is told of the same again.
	fn patience(&self) -> Duration { Duration::from_secs(10) }

	/// Read what arrived at `arrived`, its `body` as it came.
	///
	/// ## Errors
	/// Errors with an [`HttpError`] of `401` where the vendor did not send it.
	fn read(
		&self,
		request: RequestParts,
		body: Bytes,
		arrived: Timestamp,
	) -> SendBoxedFuture<Result<CallbackRead>>;

	/// The application the package is at the vendor, ie its id there, which
	/// the vendor posts to this gate for.
	fn application(&self) -> SmolStr;

	/// What `token` is at the vendor, asked of the vendor.
	///
	/// ## Errors
	/// Errors where the vendor does not take the token.
	fn prove(
		&self,
		token: SecretValue,
	) -> SendBoxedFuture<Result<CallbackProof>>;
}

/// What a vendor says a token is.
#[derive(Debug, Clone, PartialEq)]
pub struct CallbackProof {
	/// The application it was issued to, as
	/// [`application`](CallbackProvider::application) names one.
	pub application: SmolStr,
	/// Every name it acts for there.
	pub names: Vec<SmolStr>,
}

/// What a vendor posted.
#[derive(Debug)]
pub enum CallbackRead {
	/// No more than a question of its own, ie whether anyone is there: answer
	/// this.
	Answer(Response),
	/// Something for each of these.
	Deliveries(Vec<CallbackDelivery>),
}

/// One thing a vendor tells one of its customers, the body its account's
/// action is called with.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CallbackDelivery {
	/// The vendor's id of it, the same however often it is sent.
	pub id: SmolStr,
	/// Which customer of the vendor's it is for, ie a phone number's id.
	pub name: SmolStr,
	/// What it says.
	pub body: Value,
}

/// Whose a name at a vendor is, one row of the package's own tables.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
pub struct CallbackClaim {
	/// The vendor.
	pub vendor: SmolStr,
	/// The vendor's name for its customer.
	pub name: SmolStr,
	/// The account that last proved it holds it.
	pub did: Did,
	/// When it did.
	pub proven: Timestamp,
}

impl TableStoreRow for CallbackClaim {
	fn table_name() -> SmolStr { "callback_claims".into() }
	fn key(&self) -> TableKey { Self::key_of(&self.vendor, &self.name) }
	fn indexes() -> Vec<TableIndex> {
		vec![TableIndex::new(Self::DID, ["did"])]
	}
}

impl CallbackClaim {
	const DID: &'static str = "did";

	/// A name is the vendor's to write, so it is no key as it is.
	fn key_of(vendor: &str, name: &str) -> TableKey {
		digest_ext::hex::<sha2::Sha256>(format!("{vendor}\0{name}").as_bytes())
			.as_str()
			.into()
	}

	/// The account holding `name` at `vendor`, as `tables` says, the
	/// package's own.
	pub async fn find(
		tables: &TableStore,
		vendor: &str,
		name: &str,
	) -> Result<Option<Self>> {
		tables.table::<Self>().get(Self::key_of(vendor, name)).await
	}

	/// Give each of `names` at `vendor` to `did`, which just proved it holds
	/// them, and then take back any other it held there: no moment has one it
	/// keeps be nobody's.
	pub async fn give(
		tables: &TableStore,
		vendor: &str,
		names: &[SmolStr],
		did: &Did,
	) -> Result {
		for name in names {
			tables
				.table()
				.put(Self {
					vendor: vendor.into(),
					name: name.clone(),
					did: did.clone(),
					proven: Timestamp::now(),
				})
				.await?;
		}
		Self::forget_but(tables, Some(vendor), did, names).await
	}

	/// Forget every name `did` holds, at `vendor` alone where one is given.
	pub async fn forget(
		tables: &TableStore,
		vendor: Option<&str>,
		did: &Did,
	) -> Result {
		Self::forget_but(tables, vendor, did, &[]).await
	}

	async fn forget_but(
		tables: &TableStore,
		vendor: Option<&str>,
		did: &Did,
		kept: &[SmolStr],
	) -> Result {
		let claims = tables.table::<Self>();
		let scan = IndexScan::default().eq([Value::from(did.as_str())]);
		let mut cursor = None;
		loop {
			let page = claims
				.scan_index(Self::DID, scan.clone().with_cursor(cursor))
				.await?;
			for claim in page.rows {
				if vendor.is_none_or(|vendor| claim.vendor == vendor)
					&& !kept.contains(&claim.name)
				{
					Self::take_back(tables, &claim).await?;
				}
			}
			cursor = page.cursor;
			if cursor.is_none() {
				return tables.kept().await;
			}
		}
	}

	/// Remove `claim`, unless another account proved since that it holds it.
	async fn take_back(tables: &TableStore, claim: &Self) -> Result {
		let claims = tables.table::<Self>();
		let Some((held, cid)) = claims.get_with_cid(claim.key()).await? else {
			return OK;
		};
		if held.did != claim.did {
			return OK;
		}
		let write =
			claims.remove_write(claim.key(), Precondition::Matches(cid));
		match tables.apply(vec![write]).await {
			Err(err) if TableError::is_conflict(&err) => OK,
			removed => removed,
		}
	}
}

/// A delivery an account's action failed to answer, one row of the package's
/// own tables from the first time it did.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
pub struct CallbackFailure {
	/// What the delivery is known by ([`CallbackGate::once_id`]), digested.
	id: SmolStr,
	/// When it first failed.
	began: Timestamp,
}

impl TableStoreRow for CallbackFailure {
	fn table_name() -> SmolStr { "callback_failures".into() }
	fn key(&self) -> TableKey { self.id.as_str().into() }
	fn indexes() -> Vec<TableIndex> { vec![Redelivery::index()] }
}

/// What may be sent again, told by a digest of what it is known by from when it
/// `began`, for as long as anything sends the same.
pub(super) struct Redelivery;

impl Redelivery {
	const BEGAN: &'static str = "began";
	/// How long one is remembered, past which nobody sends the same again.
	const KEPT: Duration = Duration::from_hours(30 * 24);
	/// The most forgotten at a time.
	const FORGOTTEN: usize = 32;

	/// What `id` is kept by.
	pub fn digest(id: &str) -> SmolStr {
		digest_ext::hex::<sha2::Sha256>(id.as_bytes()).into()
	}

	/// The index of a table of them, over each row's `began`.
	pub fn index() -> TableIndex { TableIndex::new(Self::BEGAN, [Self::BEGAN]) }

	/// Forget some of the rows of `tables` that began too long before `now` to
	/// come again.
	pub async fn forget_old<T: TableStoreRow>(
		tables: &TableStore,
		now: Timestamp,
	) -> Result {
		let table = tables.table::<T>();
		let old = table
			.scan_index(
				Self::BEGAN,
				IndexScan::default()
					.through([Value::from_serde(&(now - Self::KEPT))?])
					.limit(Self::FORGOTTEN),
			)
			.await?
			.rows
			.iter()
			.map(TableStoreRow::key)
			.collect::<Vec<_>>();
		match old.is_empty() {
			true => OK,
			false => tables.expire(table.spec().clone(), old).await,
		}
	}
}

impl CallbackFailure {
	/// How long a delivery is asked for again. A vendor posts for every
	/// account to one address and gives up on an address that keeps failing,
	/// so one account's fault may not stand between it and the others.
	pub const MOST: Duration = Duration::from_hours(1);

	/// Note that the delivery known by `once_id` failed at `now` in `tables`,
	/// the package's own, its account's partition being what may not answer:
	/// whether it is to be asked for again.
	pub async fn note(
		tables: &TableStore,
		once_id: &str,
		now: Timestamp,
	) -> Result<bool> {
		let failures = tables.table::<Self>();
		let failure = Self {
			id: Redelivery::digest(once_id),
			began: now,
		};
		if let Some(held) = failures.get(failure.key()).await? {
			return (now < held.began + Self::MOST).xok();
		}
		Redelivery::forget_old::<Self>(tables, now).await?;
		failures.put(failure).await?;
		true.xok()
	}
}

impl core::fmt::Debug for CallbackGate {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		write!(f, "CallbackGate({})", self.0.id())
	}
}

impl CallbackGate {
	/// The most a vendor may post at once.
	pub const MAX_BODY: usize = 4 << 20;

	/// The gate `provider` keeps.
	pub fn new(provider: impl CallbackProvider) -> Self {
		Self(Arc::new(provider))
	}

	/// The vendor.
	pub fn provider(&self) -> &Arc<dyn CallbackProvider> { &self.0 }

	/// Every name `token` acts for at the vendor, a token its customer gave
	/// this package's own application.
	///
	/// ## Errors
	/// Errors where the vendor does not take it, or says it was issued to
	/// another application: whoever else a customer once let in holds such a
	/// one, and would be told what is meant for that customer.
	pub async fn prove(&self, token: SecretValue) -> Result<Vec<SmolStr>> {
		let CallbackProof { application, names } = self.0.prove(token).await?;
		if application != self.0.application() {
			return Err(HttpError::bad_request(format!(
				"that token lets another application answer for you at `{}`: \
				 let this one in there, and give the token it has then",
				self.0.id()
			))
			.into());
		}
		names.xok()
	}

	/// The secret an account's token for `vendor` is
	/// ([`BackgroundAccount::secret`]).
	pub fn token_label(vendor: &str) -> SmolStr {
		format!("callback-{vendor}").into()
	}

	/// What `delivery` of `vendor` is known by, one id of a vendor's being
	/// another's too.
	pub fn once_id(vendor: &str, delivery: &CallbackDelivery) -> String {
		format!("callback\0{vendor}\0{}\0{}", delivery.name, delivery.id)
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// A name is whoever last proved it holds it, given up by nobody else, and
	/// one an account proves again is never nobody's between.
	#[beet_core::test]
	async fn a_claim_is_its_holders_alone() {
		let tables = TableStore::new(InMemoryTableStore::new());
		let [ada, ben] = ["did:web:ada.example", "did:web:ben.example"]
			.map(|did| Did::parse(did).unwrap());
		let names = |names: &[&'static str]| {
			names
				.iter()
				.map(|name| SmolStr::new_static(name))
				.collect::<Vec<_>>()
		};
		let holder = async |name: &str| {
			CallbackClaim::find(&tables, "vendor", name)
				.await
				.unwrap()
				.map(|claim| claim.did)
		};
		let give = async |held: &[&'static str], did: &Did| {
			CallbackClaim::give(&tables, "vendor", &names(held), did)
				.await
				.unwrap()
		};
		give(&["100", "200"], &ada).await;
		let read = CallbackClaim::find(&tables, "vendor", "100")
			.await
			.unwrap()
			.unwrap();
		give(&["100"], &ben).await;
		// ada's as it was read before ben proved it
		CallbackClaim::take_back(&tables, &read).await.unwrap();
		CallbackClaim::forget(&tables, None, &ada).await.unwrap();
		holder("100").await.xpect_eq(Some(ben.clone()));
		holder("200").await.xpect_none();
		// a token acting for others now holds those alone
		give(&["100", "300"], &ben).await;
		give(&["300"], &ben).await;
		holder("100").await.xpect_none();
		holder("300").await.xpect_eq(Some(ben));
	}

	/// A delivery is asked for again for an hour and no longer.
	#[beet_core::test]
	async fn a_failing_delivery_is_given_up() {
		let tables = TableStore::new(InMemoryTableStore::new());
		let began = Timestamp::from_secs(1_700_000_000);
		let note = async |id: &str, since: Duration| {
			CallbackFailure::note(&tables, id, began + since)
				.await
				.unwrap()
		};
		note("m1", Duration::ZERO).await.xpect_true();
		note("m1", Duration::from_mins(59)).await.xpect_true();
		note("m1", CallbackFailure::MOST).await.xpect_false();
		note("m2", CallbackFailure::MOST).await.xpect_true();
		// and is forgotten once none comes again
		note("m3", Redelivery::KEPT).await.xpect_true();
		tables
			.table::<CallbackFailure>()
			.get_all()
			.await
			.unwrap()
			.len()
			.xpect_eq(2);
	}
}
