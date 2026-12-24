//! A browser's IndexedDB as a secret store.
use crate::prelude::*;
use beet_core::prelude::*;
use send_wrapper::SendWrapper;

/// This browser's own secrets for this origin as a [`SecretStore`], what a
/// person's signed in session is kept in: an IndexedDB database every tab and
/// worker of the origin shares, a secret at its scope's path.
///
/// Its values are as private as the origin: any script the origin runs reads
/// them, so what is kept here is good for little on its own, ie a session
/// whose key the browser never shows ([`DpopKey`]).
///
/// [`lock`](SecretStoreProvider::lock) is a [`WebLock`], held against every
/// other tab and worker, so a refresh token good once is redeemed by one of
/// them. An insecure origin has none, and [`SecretLock::is_held`] says so.
#[derive(Debug, Default, Clone)]
pub struct BrowserSecretStore {
	scope: SecretScope,
}

/// One secret as the database holds it.
#[derive(Serialize, Deserialize)]
struct KeptSecret {
	value: SmolStr,
	/// The [`SecretMeta`] as its one string.
	description: String,
	modified: Timestamp,
}

impl KeptSecret {
	/// Read one back from the bytes a database holds.
	fn parse(bytes: &[u8]) -> Result<Self> {
		json_ext::from_str(core::str::from_utf8(bytes)?)
	}
}

impl BrowserSecretStore {
	/// The provider id.
	pub const ID: &'static str = "browser";
	/// The IndexedDB database every scope's secrets are in.
	const DB_NAME: &'static str = "beet:secrets";

	async fn write(key: &str, value: SmolStr, meta: SecretMeta) -> Result {
		let kept = json_ext::to_string(&KeptSecret {
			value,
			description: meta.description(),
			modified: Timestamp::now(),
		})?;
		IndexedDbStore::write(Self::DB_NAME, key, Some(kept.as_bytes())).await
	}

	/// The lock held over the secret at `key`, its writes' and its holders'.
	async fn hold(key: &str) -> Result<SecretLock> {
		if !WebLock::is_supported() {
			return SecretLock::none().xok();
		}
		WebLock::acquire(&format!("{}:{key}", Self::DB_NAME))
			.await?
			.xmap(|lock| SecretLock::new(SendWrapper::new(lock)))
			.xok()
	}
}

impl SecretStoreProvider for BrowserSecretStore {
	fn box_clone(&self) -> Box<dyn SecretStoreProvider> {
		Box::new(self.clone())
	}

	fn id(&self) -> &'static str { Self::ID }

	fn describe(&self) -> String {
		format!("this browser's secrets ({})", Self::DB_NAME)
	}

	fn scope(&self) -> &SecretScope { &self.scope }

	fn for_scope(
		&self,
		scope: &SecretScope,
	) -> Result<Box<dyn SecretStoreProvider>> {
		Ok(Box::new(Self {
			scope: scope.clone(),
		}))
	}

	fn address(&self, secret: &SecretRef) -> SmolStr {
		self.scope.path(secret).into()
	}

	fn get(
		&self,
		secret: SecretRef,
	) -> SendBoxedFuture<Result<Option<String>>> {
		let key = self.address(&secret);
		Box::pin(SendWrapper::new(async move {
			IndexedDbStore::read(Self::DB_NAME, &key)
				.await?
				.map(|bytes| KeptSecret::parse(&bytes))
				.transpose()?
				.map(|kept| kept.value.to_string())
				.xok()
		}))
	}

	fn create(
		&self,
		secret: SecretRef,
		value: SmolStr,
		meta: SecretMeta,
	) -> SendBoxedFuture<Result> {
		let key = self.address(&secret);
		Box::pin(SendWrapper::new(async move {
			// another name than a holder's, which may create as it holds
			let _lock = Self::hold(&format!("create:{key}")).await?;
			match IndexedDbStore::read(Self::DB_NAME, &key).await? {
				Some(_) => {
					Err(SecretStoreError::AlreadyExists { address: key }.into())
				}
				None => Self::write(&key, value, meta).await,
			}
		}))
	}

	fn overwrite(
		&self,
		secret: SecretRef,
		value: SmolStr,
		meta: SecretMeta,
	) -> SendBoxedFuture<Result> {
		let key = self.address(&secret);
		Box::pin(SendWrapper::new(async move {
			Self::write(&key, value, meta).await
		}))
	}

	fn list(&self) -> SendBoxedFuture<Result<Vec<SecretEntry>>> {
		let prefix = format!("{}/", self.scope.prefix());
		Box::pin(SendWrapper::new(async move {
			let mut entries = Vec::new();
			for key in IndexedDbStore::keys(Self::DB_NAME).await? {
				// a secret of this scope alone, never of one nested in it
				let Some(label) = key
					.strip_prefix(&prefix)
					.filter(|label| !label.contains('/'))
				else {
					continue;
				};
				// removed since the listing
				let Some(bytes) =
					IndexedDbStore::read(Self::DB_NAME, &key).await?
				else {
					continue;
				};
				let kept = KeptSecret::parse(&bytes)?;
				let meta = SecretMeta::parse_description(&kept.description);
				entries.push(SecretEntry {
					secret: SecretRef::new(label),
					address: key.into(),
					note: meta.note,
					modified: kept.modified.xsome(),
					roll: meta.roll,
				});
			}
			entries.xok()
		}))
	}

	fn delete(
		&self,
		secrets: Vec<SecretRef>,
	) -> SendBoxedFuture<Result<Vec<SecretRef>>> {
		let this = self.clone();
		Box::pin(SendWrapper::new(async move {
			let mut removed = Vec::new();
			for secret in secrets {
				let key = this.address(&secret);
				if IndexedDbStore::read(Self::DB_NAME, &key).await?.is_some() {
					IndexedDbStore::write(Self::DB_NAME, &key, None).await?;
					removed.push(secret);
				}
			}
			removed.xok()
		}))
	}

	fn lock(&self, secret: SecretRef) -> SendBoxedFuture<Result<SecretLock>> {
		let key = self.address(&secret);
		Box::pin(SendWrapper::new(async move { Self::hold(&key).await }))
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// A secret is written, listed with its note, refused a second creation
	/// and removed, another scope holding none of it.
	#[beet_core::test(browser)]
	async fn keeps_secrets_by_scope() {
		let store = SecretStore::new(BrowserSecretStore::default())
			.for_scope(&SecretScope::new(["beet-test", "one"]))
			.unwrap();
		let secret = SecretRef::new("session");
		store
			.create(&secret, "beets", Some("a note"), SecretRoll::Remint)
			.await
			.unwrap();
		store
			.create(&secret, "again", None, SecretRoll::Remint)
			.await
			.unwrap_err()
			.xmap(|err| SecretStoreError::is_already_exists(&err))
			.xpect_true();
		store
			.get(&secret)
			.await
			.unwrap()
			.unwrap()
			.expose()
			.xpect_eq("beets");
		let entries = store.list().await.unwrap();
		entries.len().xpect_eq(1);
		entries[0].secret.xpect_eq(secret.clone());
		entries[0].note.as_deref().xpect_eq(Some("a note"));
		store
			.for_scope(&SecretScope::new(["beet-test"]))
			.unwrap()
			.list()
			.await
			.unwrap()
			.xpect_empty();
		store.lock(&secret).await.unwrap().is_held().xpect_true();
		store
			.delete(&[secret.clone()])
			.await
			.unwrap()
			.len()
			.xpect_eq(1);
		store.get(&secret).await.unwrap().xpect_none();
	}
}
