//! [`PartitionSecretStore`]: what a runtime acts for one account by, sealed in
//! that account's partition.
use crate::prelude::*;
use beet_core::prelude::*;
use serde::Deserialize;
use serde::Serialize;

/// A [`SecretStore`] over one partition, each value sealed with the secret of
/// the host keeping it ([`HostSecret`]) and opened there alone: where a
/// package's runtime keeps what it acts for an account by, ie a vendor's token
/// or its own session at the account's PDS, as a secret like any other, so an
/// [`AtprotoOAuth`] or a vendor's account reads one from here unchanged.
///
/// A sealed value names the partition and the secret it is of, so a row copied
/// to another account's opens nothing. None of them is part of what a runtime
/// hands to another ([`RuntimePart`]), of the copy at the account's PDS or of
/// an export: a runtime the user moves to asks for its own.
///
/// Each write lands as it is made, whatever becomes of the action making it,
/// since the other side of a token rolled on use has forgotten the last one.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// # async_ext::block_on(async {
/// let tables = TableStore::new(InMemoryTableStore::new());
/// let store = SecretStore::new(PartitionSecretStore::new(
/// 	tables.clone(),
/// 	"did:web:ada.example/notes",
/// 	HostSecret::generate()?,
/// ));
/// let token = SecretRef::new("vendor");
/// store.overwrite(&token, "hunter2", None, None).await?;
/// store.get(&token).await?.xpect_eq(Some("hunter2".into()));
/// // the rows hold nothing to read
/// for row in tables.scan_all(PartitionSecretStore::TABLE, default()).await? {
/// 	format!("{row:?}").xnot().xpect_contains("hunter2");
/// }
/// # Ok::<_, BevyError>(())
/// # })
/// # .unwrap();
/// ```
#[derive(Debug, Clone)]
pub struct PartitionSecretStore {
	/// The partition's own rows.
	tables: TableStore,
	/// Whose partition it is, wherever that is kept.
	owner: SmolStr,
	secret: HostSecret,
}

/// A sealed value this host's secret does not open: another host sealed it, or
/// this one with a secret it has no more.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error(
	"`{address}` was sealed by another secret than this host has: {reason}"
)]
pub struct SecretUnopened {
	address: SmolStr,
	reason: SmolStr,
}

/// One secret, sealed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, TypePath)]
struct SealedSecret {
	/// Its label.
	label: SmolStr,
	/// What [`HostSecret::seal`] made of its value.
	sealed: SmolStr,
	/// What it is for and how it rolls ([`SecretMeta::description`]).
	#[serde(default)]
	description: SmolStr,
	/// When it was last written.
	written: Timestamp,
}

impl TableStoreRow for SealedSecret {
	fn table_name() -> SmolStr { PartitionSecretStore::TABLE.into() }
	fn key(&self) -> TableKey { self.label.as_str().into() }
}

impl PartitionSecretStore {
	/// The provider id.
	pub const ID: &'static str = "partition";
	/// The table each is a row of.
	pub const TABLE: &'static str = "sealed_secrets";

	/// The secrets of the partition `tables` is, `owner`'s, sealed with
	/// `secret`.
	pub fn new(
		tables: TableStore,
		owner: impl Into<SmolStr>,
		secret: HostSecret,
	) -> Self {
		Self {
			tables,
			owner: owner.into(),
			secret,
		}
	}

	fn table(&self) -> Table<SealedSecret> { self.tables.table() }

	/// Whose secret `label` is, which sealing binds it to.
	fn named(&self, label: &str) -> String { format!("{}#{label}", self.owner) }

	fn sealed(
		&self,
		secret: &SecretRef,
		value: &str,
		meta: SecretMeta,
	) -> Result<SealedSecret> {
		let label = secret.label().clone();
		let sealed = self.secret.seal(
			HostSecretUse::AccountSecret,
			&self.named(&label),
			value.as_bytes(),
		)?;
		SealedSecret {
			label,
			sealed: Es256Key::encode(&sealed).into(),
			description: meta.description().into(),
			written: Timestamp::now(),
		}
		.xok()
	}

	/// The write keeping `value` as `secret`, to land beside others of the
	/// partition's.
	pub fn put_write(
		&self,
		secret: &SecretRef,
		value: &str,
		meta: SecretMeta,
	) -> Result<TableWrite> {
		self.table()
			.put_write(self.sealed(secret, value, meta)?, Precondition::Any)
	}

	/// The writes removing every one of them, to land beside others of the
	/// partition's.
	pub async fn clear_writes(&self) -> Result<Vec<TableWrite>> {
		let table = self.table();
		table
			.scan_all(default())
			.await?
			.into_iter()
			.map(|held| table.remove_write(held.key(), Precondition::Any))
			.collect::<Vec<_>>()
			.xok()
	}
}

impl SecretStoreProvider for PartitionSecretStore {
	fn box_clone(&self) -> Box<dyn SecretStoreProvider> {
		Box::new(self.clone())
	}

	fn id(&self) -> &'static str { Self::ID }

	fn scope(&self) -> &SecretScope {
		static ROOT: SecretScope = SecretScope::ROOT;
		&ROOT
	}

	fn for_scope(
		&self,
		scope: &SecretScope,
	) -> Result<Box<dyn SecretStoreProvider>> {
		bevybail!("the secrets of `{}` are of no scope `{scope}`", self.owner)
	}

	fn address(&self, secret: &SecretRef) -> SmolStr {
		format!("partition:{}", self.named(secret.label())).into()
	}

	fn get(
		&self,
		secret: SecretRef,
	) -> SendBoxedFuture<Result<Option<String>>> {
		let this = self.clone();
		Box::pin(async move {
			let label = secret.label();
			let Some(held) = this.table().get(label.as_str()).await? else {
				return None.xok();
			};
			Es256Key::decode(&held.sealed)
				.and_then(|sealed| {
					this.secret.open(
						HostSecretUse::AccountSecret,
						&this.named(label),
						&sealed,
					)
				})
				.and_then(|opened| String::from_utf8(opened)?.xok())
				.map(Some)
				.map_err(|err| {
					SecretUnopened {
						address: this.address(&secret),
						reason: err.to_string().into(),
					}
					.into()
				})
		})
	}

	fn create(
		&self,
		secret: SecretRef,
		value: SmolStr,
		meta: SecretMeta,
	) -> SendBoxedFuture<Result> {
		let this = self.clone();
		Box::pin(async move {
			let row = this.sealed(&secret, &value, meta)?;
			match this.table().put_if(row, Precondition::Absent).await {
				Err(err) if TableError::is_conflict(&err) => {
					Err(SecretStoreError::AlreadyExists {
						address: this.address(&secret),
					}
					.into())
				}
				written => written.map(|_| ()),
			}
		})
	}

	fn overwrite(
		&self,
		secret: SecretRef,
		value: SmolStr,
		meta: SecretMeta,
	) -> SendBoxedFuture<Result> {
		let this = self.clone();
		Box::pin(async move {
			let row = this.sealed(&secret, &value, meta)?;
			this.table().put(row).await?;
			OK
		})
	}

	fn list(&self) -> SendBoxedFuture<Result<Vec<SecretEntry>>> {
		let this = self.clone();
		Box::pin(async move {
			this.table()
				.scan_all(default())
				.await?
				.into_iter()
				.map(|held| {
					let secret = SecretRef::new(held.label);
					let meta = SecretMeta::parse_description(&held.description);
					SecretEntry {
						address: this.address(&secret),
						secret,
						note: meta.note,
						modified: Some(held.written),
						roll: meta.roll,
					}
				})
				.collect::<Vec<_>>()
				.xok()
		})
	}

	fn delete(
		&self,
		secrets: Vec<SecretRef>,
	) -> SendBoxedFuture<Result<Vec<SecretRef>>> {
		let this = self.clone();
		Box::pin(async move {
			let mut deleted = Vec::new();
			for secret in secrets {
				let label = secret.label().as_str();
				if this.table().get(label).await?.is_some() {
					this.table().remove(label).await?;
					deleted.push(secret);
				}
			}
			deleted.xok()
		})
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// A row carried to another account, or opened by another host, gives
	/// nothing up.
	#[beet_core::test]
	async fn opens_only_where_it_was_sealed() {
		let tables = TableStore::new(InMemoryTableStore::new());
		let host = HostSecret::generate().unwrap();
		let store = |owner: &str, host: &HostSecret| {
			SecretStore::new(PartitionSecretStore::new(
				tables.clone(),
				owner,
				host.clone(),
			))
		};
		let token = SecretRef::new("vendor");
		let ada = store("ada", &host);
		let roll = SecretRoll::manual("sign in again");
		ada.create(&token, "one", Some("a vendor's"), roll.clone())
			.await
			.unwrap();
		ada.create(&token, "two", None, roll.clone())
			.await
			.unwrap_err()
			.xmap(|err| SecretStoreError::is_already_exists(&err))
			.xpect_true();
		ada.get(&token).await.unwrap().xpect_eq(Some("one".into()));
		ada.meta(&token)
			.await
			.unwrap()
			.xpect_eq(Some(SecretMeta::new(Some("a vendor's"), Some(roll))));
		for other in [
			store("ben", &host),
			store("ada", &HostSecret::generate().unwrap()),
		] {
			other
				.get(&token)
				.await
				.unwrap_err()
				.downcast_ref::<SecretUnopened>()
				.is_some()
				.xpect_true();
		}
		ada.delete(&[token.clone(), SecretRef::new("none")])
			.await
			.unwrap()
			.len()
			.xpect_eq(1);
		ada.get(&token).await.unwrap().xpect_none();
	}
}
