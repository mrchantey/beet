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

	/// Every name `token` acts for at the vendor, asked of the vendor.
	///
	/// ## Errors
	/// Errors where the vendor does not take the token.
	fn prove(
		&self,
		token: SecretValue,
	) -> SendBoxedFuture<Result<Vec<SmolStr>>>;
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
		tables
			.table::<Self>()
			.get(Self::key_of(vendor, name))
			.await
	}

	/// Give each of `names` at `vendor` to `did`, which just proved it holds
	/// them.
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
		tables.kept().await
	}

	/// Forget every name `did` holds, at `vendor` alone where one is given.
	pub async fn forget(
		tables: &TableStore,
		vendor: Option<&str>,
		did: &Did,
	) -> Result {
		let claims = tables.table::<Self>();
		let scan = IndexScan::default().eq([Value::from(did.as_str())]);
		let mut cursor = None;
		loop {
			let page = claims
				.scan_index(Self::DID, scan.clone().with_cursor(cursor))
				.await?;
			for claim in page.rows {
				if vendor.is_none_or(|vendor| claim.vendor == vendor) {
					claims.remove(claim.key()).await?;
				}
			}
			cursor = page.cursor;
			if cursor.is_none() {
				return OK;
			}
		}
	}
}

impl core::fmt::Debug for CallbackGate {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		write!(f, "CallbackGate({})", self.0.id())
	}
}

impl CallbackGate {
	/// The most a vendor may post at once.
	pub const MAX_BODY: usize = 1 << 20;

	/// The gate `provider` keeps.
	pub fn new(provider: impl CallbackProvider) -> Self {
		Self(Arc::new(provider))
	}

	/// The vendor.
	pub fn provider(&self) -> &Arc<dyn CallbackProvider> { &self.0 }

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
