//! [`Authorizations`]: the permissions a user authorized packages, kept in
//! their home.
use crate::prelude::*;
use beet_core::prelude::*;

/// The permissions a user authorized packages, the [`AuthorizationRecord`]s
/// their home holds: what a permission prompt's Allow writes, and `beet
/// permissions/list` and `permissions/revoke` read and remove. The
/// runtime's own, reached by the user and never through a package's
/// [`Records`], which read an authorization and never write one.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// # async fn run() -> Result {
/// let authorizations = Authorizations::new(TableStore::new(InMemoryTableStore::new()));
/// let shop = PackageAddress::parse("@did:plc:beet/shop")?;
/// let profile = Nsid::parse("org.beet.profile")?;
/// let read = Permission::new(&profile, CollectionSource::Home, &[PermissionAction::Read])?;
/// authorizations.authorize(&shop, &[read]).await?;
/// authorizations.get(&shop).await?.unwrap()
/// 	.allows(&profile, CollectionSource::Home, PermissionAction::Read)
/// 	.xpect_true();
/// authorizations.revoke(&shop, Some(&profile)).await?.xpect_true();
/// authorizations.get(&shop).await?.xpect_none();
/// # Ok(())
/// # }
/// ```
#[derive(Debug, Clone)]
pub struct Authorizations(TableStore);

impl Authorizations {
	/// The authorizations the user's home `store` holds.
	pub fn new(store: TableStore) -> Self { Self(store) }

	/// The authorizations in the home designated nearest `subject`
	/// ([`HomeTableStore`]).
	///
	/// ## Errors
	/// Errors when nothing at or above `subject` designates the user's
	/// home, or the designation attached no table store.
	pub fn nearest(
		homes: &NearestTablesQuery<HomeTableStore>,
		subject: Entity,
	) -> Result<Self> {
		homes
			.designated(subject)
			.ok_or_else(|| {
				bevyhow!(
					"nothing here designates the user's home, which keeps \
					 their authorizations: the runtime declares one, ie \
					 `<LocalStorageStore store_name=\"home\" {{(JsonTableStore, HomeTableStore)}}/>`"
				)
			})??
			.xmap(Self::new)
			.xok()
	}

	/// The authorization of `package`, `None` where the user's home holds
	/// none.
	///
	/// ## Errors
	/// Errors when the home does not answer, or the authorization does not
	/// read.
	pub async fn get(
		&self,
		package: &PackageAddress,
	) -> Result<Option<AuthorizationRecord>> {
		self.read_over(&package.unpinned())
			.await
			.map(|(authorization, _)| authorization)
	}

	/// Every authorization, in key order.
	///
	/// ## Errors
	/// Errors when the home cannot be listed, or an authorization does not
	/// read.
	pub async fn list(&self) -> Result<Vec<AuthorizationRecord>> {
		let mut authorizations = Vec::new();
		let mut scan = Scan::default();
		loop {
			let page = self
				.0
				.scan(AuthorizationRecord::COLLECTION.as_str(), scan.clone())
				.await?;
			for row in page.rows {
				let (key, _, row) = row.into_parts();
				authorizations.push(Self::read(row).map_err(|err| {
					bevyhow!("the authorization `{key}` does not read: {err}")
				})?);
			}
			match page.cursor {
				Some(cursor) => scan.cursor = Some(cursor),
				None => return authorizations.xok(),
			}
		}
	}

	/// Authorize `package` for `permissions`, each replacing what it held
	/// for its collection, answering the authorization written.
	///
	/// ## Errors
	/// Errors when the address names a version or a branch, or the home
	/// refuses the write.
	pub async fn authorize(
		&self,
		package: &PackageAddress,
		permissions: &[Permission],
	) -> Result<AuthorizationRecord> {
		let package = package.unpinned();
		ConflictRetry::default()
			.run(|| async {
				let (held, over) = self.read_over(&package).await?;
				let mut authorization = match held {
					Some(authorization) => authorization,
					None => AuthorizationRecord::new(package.clone())?,
				};
				authorization.authorize(permissions);
				self.put(&authorization, over).await?;
				authorization.xok()
			})
			.await
	}

	/// Revoke `package`'s permissions for `collection`, or every one where
	/// none is named, answering whether any was authorized: an
	/// authorization left with none is removed.
	///
	/// ## Errors
	/// Errors when the home does not answer or refuses the write.
	pub async fn revoke(
		&self,
		package: &PackageAddress,
		collection: Option<&Nsid>,
	) -> Result<bool> {
		let package = package.unpinned();
		ConflictRetry::default()
			.run(|| async {
				let (held, over) = self.read_over(&package).await?;
				let Some(mut authorization) = held else {
					return Ok(false);
				};
				let revoked = match collection {
					Some(collection) => authorization.revoke(collection),
					None => {
						authorization.permissions.clear();
						true
					}
				};
				match authorization.permissions.is_empty() {
					true => {
						self.0
							.apply(vec![TableWrite::Remove {
								table: AuthorizationRecord::COLLECTION
									.as_str()
									.into(),
								key: authorization.rkey().into(),
								precondition: over,
							}])
							.await?
					}
					false => self.put(&authorization, over).await?,
				}
				revoked.xok()
			})
			.await
	}

	/// The authorization of `package`, and what a write made from it lands
	/// over, since another device's may arrive meanwhile.
	async fn read_over(
		&self,
		package: &PackageAddress,
	) -> Result<(Option<AuthorizationRecord>, Precondition)> {
		let row = self
			.0
			.get(
				AuthorizationRecord::COLLECTION.as_str(),
				AuthorizationRecord::rkey_of(package),
			)
			.await?;
		let over = Precondition::over(row.as_ref().map(StoredRow::cid));
		let held = row.map(|row| Self::read(row.into_row())).transpose()?;
		(held, over).xok()
	}

	/// Write `authorization` at its key, over what `precondition` holds of.
	async fn put(
		&self,
		authorization: &AuthorizationRecord,
		precondition: Precondition,
	) -> Result {
		let row = AtprotoValue::try_from(Value::from_serde(authorization)?)?
			.into_record(&AuthorizationRecord::COLLECTION)?
			.into_wire()
			.xmap(Row::from_value)?;
		self.0
			.apply(vec![TableWrite::Put {
				table: AuthorizationRecord::COLLECTION.as_str().into(),
				row: StoredRow::new(authorization.rkey(), row)?,
				precondition,
			}])
			.await
	}

	/// The authorization a row holds.
	fn read(row: Row) -> Result<AuthorizationRecord> {
		let mut value = AtprotoValue::from_wire(row.into_json_form())?.decode();
		if let Value::Map(map) = &mut value {
			map.remove("$type");
		}
		value.into_serde()
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// A revocation arriving from another device as a package is authorized
	/// for more stays one.
	#[beet_core::test]
	async fn a_revocation_arriving_meanwhile_stays() {
		let home = FaultyTableStore::new(InMemoryTableStore::new()).yielding();
		let authorizations = Authorizations::new(TableStore::new(home));
		let shop = PackageAddress::parse("@did:plc:beet/shop").unwrap();
		let (profile, diary) =
			(nsid!("org.beet.profile"), nsid!("org.beet.diary"));
		let read = |collection: &Nsid| {
			Permission::new(collection, CollectionSource::Home, &[
				PermissionAction::Read,
			])
			.unwrap()
		};
		authorizations
			.authorize(&shop, &[read(&profile)])
			.await
			.unwrap();
		let (authorized, revoked) = futures_lite::future::zip(
			authorizations.authorize(&shop, &[read(&diary)]),
			authorizations.revoke(&shop, Some(&profile)),
		)
		.await;
		authorized.unwrap();
		revoked.unwrap().xpect_true();
		authorizations
			.get(&shop)
			.await
			.unwrap()
			.unwrap()
			.permissions
			.xpect_eq(vec![read(&diary)]);
	}
}
