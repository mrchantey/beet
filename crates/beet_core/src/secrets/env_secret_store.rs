//! The launch's environment as a secret store.

use crate::prelude::*;
use alloc::boxed::Box;
use alloc::collections::BTreeMap;
use alloc::format;
use alloc::string::String;
use alloc::sync::Arc;
use alloc::vec::Vec;

/// The launch's environment as a [`SecretStore`]: a secret's label is its
/// variable, so a record of the entry's secrets document is read by the name
/// the launch loaded it under (`BEET_SSH_HOST_KEY`). The local meaning of a
/// secret a deployed process reads from its stack's store; a deployed
/// process never reads a record from its environment.
///
/// Read-only but for one write: a variable a document load set (its
/// [`EnvSource`], [`loaded_from`](Self::loaded_from)) takes an
/// [`overwrite`](SecretStore::overwrite), rolled into its record there and
/// read back from this process thereafter, so a credential that rotates
/// itself (an atproto OAuth session) outlives the run that rotated it. The
/// environment itself is never mutated after startup.
///
/// Unscoped, since the environment is flat: [`for_scope`] is the same
/// store. Every other write and the listing refuse, naming the verb that
/// sets a record, since the environment is the launch's and holds far more
/// than secrets.
///
/// [`for_scope`]: SecretStoreProvider::for_scope
#[derive(Debug, Default, Clone, Copy)]
pub struct EnvSecretStore;

/// Where the launch loaded a variable from, ie a secrets document, so a
/// rotated value is written back to it.
pub trait EnvSource: 'static + Send + Sync {
	/// How a message names it, ie the document's path.
	fn describe(&self) -> String;
	/// Replace the value of the record `name` with `value`.
	fn roll(&self, name: SmolStr, value: SmolStr) -> SendBoxedFuture<Result>;
}

/// One variable a document load set.
struct Loaded {
	source: Arc<dyn EnvSource>,
	/// The value an overwrite rolled in, read in place of the environment's.
	rolled: Option<SmolStr>,
}

impl EnvSecretStore {
	/// The provider id.
	pub const ID: &'static str = "env";

	/// Record that a load set `names` out of `source`, so an overwrite of
	/// one rolls it there. A load calls this with exactly the variables it
	/// set, never one the process environment already held.
	pub fn loaded_from(
		names: impl IntoIterator<Item = SmolStr>,
		source: Arc<dyn EnvSource>,
	) {
		let mut loaded = Self::loaded()
			.write()
			.unwrap_or_else(|err| err.into_inner());
		for name in names {
			loaded.insert(name, Loaded {
				source: source.clone(),
				rolled: None,
			});
		}
	}

	fn loaded() -> &'static RwLock<BTreeMap<SmolStr, Loaded>> {
		static LOADED: RwLock<BTreeMap<SmolStr, Loaded>> =
			RwLock::new(BTreeMap::new());
		&LOADED
	}

	/// The source `label` was loaded from.
	fn source_of(label: &str) -> Option<Arc<dyn EnvSource>> {
		Self::loaded()
			.read()
			.unwrap_or_else(|err| err.into_inner())
			.get(label)
			.map(|loaded| loaded.source.clone())
	}

	/// The refusal every other write and the listing answer with.
	fn read_only<T>(verb: &str) -> SendBoxedFuture<Result<T>> {
		let err = bevyhow!(
			"the launch's environment is a read-only secret store and cannot \
			{verb}: a record is set in the entry's secrets document \
			(`beet secrets/set NAME --role=env_var`), which the launch loads"
		);
		Box::pin(async move { Err(err) })
	}
}

impl SecretStoreProvider for EnvSecretStore {
	fn box_clone(&self) -> Box<dyn SecretStoreProvider> { Box::new(*self) }

	fn id(&self) -> &'static str { Self::ID }

	fn scope(&self) -> &SecretScope {
		static ROOT: SecretScope = SecretScope::ROOT;
		&ROOT
	}

	/// A variable is its value alone.
	fn keeps_meta(&self) -> bool { false }

	/// The environment is flat, so every scope is this one.
	fn for_scope(
		&self,
		_scope: &SecretScope,
	) -> Result<Box<dyn SecretStoreProvider>> {
		Ok(self.box_clone())
	}

	/// The variable, ie `$BEET_SSH_HOST_KEY`.
	fn address(&self, secret: &SecretRef) -> SmolStr {
		format!("${}", secret.label()).into()
	}

	fn get(
		&self,
		secret: SecretRef,
	) -> SendBoxedFuture<Result<Option<String>>> {
		let value = Self::loaded()
			.read()
			.unwrap_or_else(|err| err.into_inner())
			.get(secret.label())
			.and_then(|loaded| loaded.rolled.clone())
			.map(String::from)
			.or_else(|| env_ext::var(secret.label()).ok().map(String::from));
		Box::pin(async move { value.xok() })
	}

	fn create(
		&self,
		_secret: SecretRef,
		_value: SmolStr,
		_meta: SecretMeta,
	) -> SendBoxedFuture<Result> {
		Self::read_only("create a secret")
	}

	/// Roll a variable a document load set into its record there; any
	/// other refuses.
	fn overwrite(
		&self,
		secret: SecretRef,
		value: SmolStr,
		_meta: SecretMeta,
	) -> SendBoxedFuture<Result> {
		let Some(source) = Self::source_of(secret.label()) else {
			return Self::read_only("overwrite a secret no document loaded");
		};
		Box::pin(async move {
			let label = secret.label().clone();
			source.roll(label.clone(), value.clone()).await?;
			if let Some(loaded) = Self::loaded()
				.write()
				.unwrap_or_else(|err| err.into_inner())
				.get_mut(&label)
			{
				loaded.rolled = Some(value);
			}
			Ok(())
		})
	}

	fn list(&self) -> SendBoxedFuture<Result<Vec<SecretEntry>>> {
		Self::read_only("list its secrets")
	}

	fn delete(
		&self,
		_secrets: Vec<SecretRef>,
	) -> SendBoxedFuture<Result<Vec<SecretRef>>> {
		Self::read_only("delete a secret")
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// A loaded record reads by its name; a missing one is absence, and a
	/// caller requiring it is told the variable and never another value.
	#[crate::test]
	async fn reads_the_launch_records() {
		// SAFETY: test-only, variables no other test reads
		unsafe { env_ext::set_var("BEET_TEST_ENV_STORE", "hunter2") }.unwrap();
		let store = SecretStore::new(EnvSecretStore);
		store
			.get(&SecretRef::new("BEET_TEST_ENV_STORE"))
			.await
			.unwrap()
			.xpect_eq(Some("hunter2".into()));
		// one that must exist is read, though nothing can be noted of it
		store
			.ensure(
				&SecretRef::new("BEET_TEST_ENV_STORE"),
				Some("a note"),
				SecretRoll::Remint,
				async || Ok("another".into()),
			)
			.await
			.unwrap()
			.xpect_eq(("hunter2".into(), false));
		let missing = SecretRef::new("BEET_TEST_ENV_STORE_UNSET");
		store.get(&missing).await.unwrap().xpect_none();
		store
			.require(&missing, || "load the record".into())
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("$BEET_TEST_ENV_STORE_UNSET")
			.xpect_contains("load the record")
			.xnot()
			.xpect_contains("hunter2");
		store
			.create(&missing, "x", None, SecretRoll::Remint)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("read-only");
		// SAFETY: as above
		unsafe { env_ext::remove_var("BEET_TEST_ENV_STORE") }.unwrap();
	}

	/// The document a load names, rolling into a shared map.
	#[derive(Default, Clone)]
	struct Document(Arc<RwLock<BTreeMap<SmolStr, SmolStr>>>);

	impl EnvSource for Document {
		fn describe(&self) -> String { "the test document".into() }
		fn roll(
			&self,
			name: SmolStr,
			value: SmolStr,
		) -> SendBoxedFuture<Result> {
			self.0.write().unwrap().insert(name, value);
			Box::pin(async { Ok(()) })
		}
	}

	/// A variable a load set rolls into its document and reads back rolled,
	/// while one no load set still refuses.
	#[crate::test]
	async fn rolls_a_loaded_variable_back() {
		// SAFETY: test-only, a variable no other test reads
		unsafe { env_ext::set_var("BEET_TEST_ENV_ROLL", "one") }.unwrap();
		let document = Document::default();
		EnvSecretStore::loaded_from(
			["BEET_TEST_ENV_ROLL".into()],
			Arc::new(document.clone()),
		);
		let store = SecretStore::new(EnvSecretStore);
		let secret = SecretRef::new("BEET_TEST_ENV_ROLL");
		store.overwrite(&secret, "two", None, None).await.unwrap();
		store
			.get(&secret)
			.await
			.unwrap()
			.xpect_eq(Some("two".into()));
		document.0.read().unwrap()["BEET_TEST_ENV_ROLL"].xpect_eq("two");
		store
			.overwrite(
				&SecretRef::new("BEET_TEST_ENV_UNLOADED"),
				"x",
				None,
				None,
			)
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("read-only");
		// SAFETY: as above
		unsafe { env_ext::remove_var("BEET_TEST_ENV_ROLL") }.unwrap();
	}
}
