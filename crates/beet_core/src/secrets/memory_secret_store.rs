use crate::prelude::*;
use alloc::sync::Arc;
use core::fmt;

/// A [`SecretStore`] held in memory: writable, shared by every clone, and
/// gone with the process. A test's store, and the one a process keeps a
/// credential it rotates in when nothing durable is declared.
///
/// Unscoped like [`EnvSecretStore`]: [`for_scope`] is the same store.
/// [`Debug`] lists the labels, never a value.
///
/// [`for_scope`]: SecretStoreProvider::for_scope
///
/// ```
/// # use beet_core::prelude::*;
/// async_ext::block_on(async {
/// 	let store = SecretStore::new(MemorySecretStore::default());
/// 	let secret = SecretRef::new("token");
/// 	store.overwrite(&secret, "one", None, None).await?;
/// 	store.get(&secret).await?.xpect_eq(Some("one".into()));
/// 	Ok::<_, BevyError>(())
/// })
/// .unwrap();
/// ```
#[derive(Default, Clone)]
pub struct MemorySecretStore {
	values: Arc<RwLock<BTreeMap<SmolStr, (SmolStr, SecretMeta)>>>,
}

impl fmt::Debug for MemorySecretStore {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		f.debug_struct("MemorySecretStore")
			.field(
				"labels",
				&self
					.values
					.read()
					.unwrap_or_else(
						bevy::platform::sync::PoisonError::into_inner,
					)
					.keys()
					.collect::<Vec<_>>(),
			)
			.finish()
	}
}

impl MemorySecretStore {
	/// The provider id.
	pub const ID: &'static str = "memory";

	/// The same store holding `value` at `secret`, written at once: a store
	/// seeded where no await is to hand.
	pub fn with_value(self, secret: &SecretRef, value: &SecretValue) -> Self {
		self.write(secret, value.expose().into(), default());
		self
	}

	fn write(&self, secret: &SecretRef, value: SmolStr, meta: SecretMeta) {
		self.values
			.write()
			.unwrap_or_else(bevy::platform::sync::PoisonError::into_inner)
			.insert(secret.label().clone(), (value, meta));
	}

	fn contains(&self, secret: &SecretRef) -> bool {
		self.values
			.read()
			.unwrap_or_else(bevy::platform::sync::PoisonError::into_inner)
			.contains_key(secret.label())
	}
}

impl SecretStoreProvider for MemorySecretStore {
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
		_scope: &SecretScope,
	) -> Result<Box<dyn SecretStoreProvider>> {
		Ok(self.box_clone())
	}

	fn address(&self, secret: &SecretRef) -> SmolStr {
		format!("memory#{}", secret.label()).into()
	}

	fn get(
		&self,
		secret: SecretRef,
	) -> SendBoxedFuture<Result<Option<String>>> {
		let value = self
			.values
			.read()
			.unwrap_or_else(bevy::platform::sync::PoisonError::into_inner)
			.get(secret.label())
			.map(|(value, _)| value.to_string());
		Box::pin(async move { value.xok() })
	}

	fn create(
		&self,
		secret: SecretRef,
		value: SmolStr,
		meta: SecretMeta,
	) -> SendBoxedFuture<Result> {
		let result = match self.contains(&secret) {
			true => Err(SecretStoreError::AlreadyExists {
				address: self.address(&secret),
			}
			.into()),
			false => {
				self.write(&secret, value, meta);
				Ok(())
			}
		};
		Box::pin(async move { result })
	}

	fn overwrite(
		&self,
		secret: SecretRef,
		value: SmolStr,
		meta: SecretMeta,
	) -> SendBoxedFuture<Result> {
		self.write(&secret, value, meta);
		Box::pin(async { Ok(()) })
	}

	fn list(&self) -> SendBoxedFuture<Result<Vec<SecretEntry>>> {
		let entries = self
			.values
			.read()
			.unwrap_or_else(bevy::platform::sync::PoisonError::into_inner)
			.iter()
			.map(|(label, (_, meta))| {
				let secret = SecretRef::new(label.clone());
				SecretEntry {
					address: self.address(&secret),
					secret,
					note: meta.note.clone(),
					modified: None,
					roll: meta.roll.clone(),
				}
			})
			.collect::<Vec<_>>();
		Box::pin(async move { entries.xok() })
	}

	fn delete(
		&self,
		secrets: Vec<SecretRef>,
	) -> SendBoxedFuture<Result<Vec<SecretRef>>> {
		let mut values = self
			.values
			.write()
			.unwrap_or_else(bevy::platform::sync::PoisonError::into_inner);
		let deleted = secrets
			.into_iter()
			.filter(|secret| values.remove(secret.label()).is_some())
			.collect::<Vec<_>>();
		Box::pin(async move { deleted.xok() })
	}
}
