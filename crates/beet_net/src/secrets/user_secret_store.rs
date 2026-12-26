//! [`UserSecretStore`]: this machine's per-user secrets, outside every
//! checkout.
use beet_core::prelude::*;

/// A [`SecretStore`] of this machine's user, outside every checkout: one
/// age file per secret under `<data dir>/beet/secrets/` (`fs_ext::data_dir`),
/// sealed to the user's own identity ([`AgeIdentityFile::require`]), so
/// every checkout and worktree on the machine reads one value. Where a
/// credential that rolls on every use lives, ie an atproto OAuth session,
/// which a committed document would dirty on each refresh and two checkouts
/// would each hold a spent copy of.
///
/// The default store finds its directory and identity on each use, so
/// declaring one costs nothing on a machine without them until it is read.
/// [`lock`](SecretStore::lock) holds one secret against every other holder in
/// any process, so a holder reads a secret that rolls again, redeems it and
/// writes it back before the next does. Unscoped like the environment: every scope
/// is the same store. A secret keeps its value alone, no note or roll.
///
/// ```no_run
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// # async fn run() -> Result {
/// let store = SecretStore::new(UserSecretStore::default());
/// store.get(&SecretRef::new("BEETMANIA_BEET_ORG_OAUTH")).await?;
/// # Ok(()) }
/// ```
#[derive(Default, Clone)]
pub struct UserSecretStore {
	/// The directory and identity, `None` for this user's own, found on
	/// each use.
	location: Option<UserSecretDir>,
	/// The folder below the directory, `None` for the directory itself.
	folder: Option<SmolStr>,
}

/// Where a [`UserSecretStore`] keeps its secrets, and who opens them.
#[derive(Clone)]
struct UserSecretDir {
	/// The directory holding one age file per secret.
	dir: AbsPath,
	/// The identity each secret is sealed to and opened with.
	identity: AgeIdentityFile,
}

impl core::fmt::Debug for UserSecretStore {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.debug_struct("UserSecretStore")
			.field("dir", &self.dir().ok())
			.finish_non_exhaustive()
	}
}

impl UserSecretStore {
	/// The provider id.
	pub const ID: &'static str = "user";
	/// The directory below the data dir the secrets live in.
	const DIR: &'static str = "beet/secrets";
	/// The extension each secret's age file takes.
	const EXTENSION: &'static str = "age";
	/// The directory below the store's holding one directory per secret, the
	/// one its lock is taken on.
	const LOCKS: &'static str = ".locks";

	/// The store at `dir`, sealed to `identity`'s recipients, ie a test's.
	pub fn new(dir: AbsPath, identity: AgeIdentityFile) -> Self {
		Self {
			location: Some(UserSecretDir { dir, identity }),
			folder: None,
		}
	}

	/// Keep the secrets in `folder` below the directory, apart from every
	/// other's, ie the session of a terminal's user.
	pub fn with_folder(mut self, folder: impl Into<SmolStr>) -> Self {
		self.folder = Some(folder.into());
		self
	}

	/// The store of each [folder](Self::with_folder) directly below this
	/// one's, by name, ie one for each person a server keeps a secret of.
	///
	/// ## Errors
	/// Errors where the directory cannot be read.
	pub fn folders(&self) -> Result<Vec<(SmolStr, Self)>> {
		let dir = self.dir()?;
		if !fs_ext::exists(&dir)? {
			return Vec::new().xok();
		}
		ReadDir::dirs(&dir)?
			.into_iter()
			.filter_map(|path| {
				path.file_name()
					.map(|name| SmolStr::new(name.to_string_lossy()))
			})
			.filter(|name| name != Self::LOCKS)
			.map(|name| {
				let folder = match &self.folder {
					Some(folder) => format!("{folder}/{name}"),
					None => name.to_string(),
				};
				(name, self.clone().with_folder(folder))
			})
			.collect::<Vec<_>>()
			.xok()
	}

	/// Remove the store's own folder, whatever it still holds.
	///
	/// ## Errors
	/// Errors where it is no folder's, and where it cannot be removed.
	pub fn remove_folder(&self) -> Result {
		if self.folder.is_none() {
			bevybail!("{} is the whole of the user's store", self.dir()?);
		}
		let dir = self.dir()?;
		if fs_ext::exists(&dir)? {
			fs_ext::remove(&dir)?;
		}
		OK
	}

	/// Whether `secret` is kept, without opening it.
	///
	/// ## Errors
	/// Errors where there is no data directory.
	pub fn contains(&self, secret: &SecretRef) -> Result<bool> {
		fs_ext::exists(self.path(secret)?)?.xok()
	}

	/// The first secret kept, by label, whose value `matches`, ie the session
	/// of one account whatever its declaration named it. One that does not
	/// open is warned of and passed over.
	///
	/// ## Errors
	/// Errors where there is no data directory.
	pub fn find(
		&self,
		matches: impl Fn(&str) -> bool,
	) -> Result<Option<SecretRef>> {
		for label in self.labels()? {
			let secret = SecretRef::new(label);
			match self.read(&secret) {
				Ok(Some(value)) if matches(&value) => return Ok(Some(secret)),
				Ok(_) => {}
				Err(err) => warn!("`{}` does not open: {err}", secret.label()),
			}
		}
		Ok(None)
	}

	/// The directory holding the secrets.
	fn dir(&self) -> Result<AbsPath> {
		let dir = match &self.location {
			Some(location) => location.dir.clone(),
			None => AbsPath::new(fs_ext::data_dir()?.join(Self::DIR))?,
		};
		match &self.folder {
			Some(folder) => dir.join(folder.as_str()),
			None => dir,
		}
		.xok()
	}

	/// The identity each secret is sealed to.
	fn identity(&self) -> Result<AgeIdentityFile> {
		match &self.location {
			Some(location) => location.identity.clone().xok(),
			None => AgeIdentityFile::require(),
		}
	}

	/// The age file `secret` is kept in.
	fn path(&self, secret: &SecretRef) -> Result<AbsPath> {
		self.dir()?
			.join(format!("{}.{}", secret.label(), Self::EXTENSION))
			.xok()
	}

	/// The value at `secret`, opened, `None` where none is kept.
	fn read(&self, secret: &SecretRef) -> Result<Option<String>> {
		let path = self.path(secret)?;
		if !fs_ext::exists(&path)? {
			return Ok(None);
		}
		self.identity()?
			.decrypt(&fs_ext::read(&path)?)?
			.xmap(String::from_utf8)?
			.xsome()
			.xok()
	}

	/// Seal `value` at `secret`, replacing any there whole, owner only.
	fn write(&self, secret: &SecretRef, value: &str) -> Result {
		let sealed = AgeRecipient::encrypt(
			&self.identity()?.recipients(),
			value.as_bytes(),
		)?;
		fs_ext::create_dir_all(self.dir()?)?;
		fs_ext::write_private(self.path(secret)?, sealed)?;
		Ok(())
	}

	/// The label of each secret kept, in order.
	fn labels(&self) -> Result<Vec<SmolStr>> {
		let dir = self.dir()?;
		if !fs_ext::exists(&dir)? {
			return Ok(Vec::new());
		}
		let mut labels = ReadDir::files(&dir)?
			.into_iter()
			.filter(|path| {
				path.extension().is_some_and(|ext| ext == Self::EXTENSION)
			})
			.filter_map(|path| {
				path.file_stem()
					.map(|stem| SmolStr::new(stem.to_string_lossy()))
			})
			.collect::<Vec<_>>();
		labels.sort();
		labels.xok()
	}

	/// Run `func` over this store off the async executor, since every read
	/// is a file's.
	fn unblock<T: 'static + Send>(
		&self,
		func: impl 'static + Send + FnOnce(&Self) -> Result<T>,
	) -> SendBoxedFuture<Result<T>> {
		let this = self.clone();
		Box::pin(async_ext::unblock(move || func(&this)))
	}
}

impl SecretStoreProvider for UserSecretStore {
	fn box_clone(&self) -> Box<dyn SecretStoreProvider> {
		Box::new(self.clone())
	}

	fn id(&self) -> &'static str { Self::ID }

	/// A file is its value alone.
	fn keeps_meta(&self) -> bool { false }

	fn describe(&self) -> String {
		match self.dir() {
			Ok(dir) => format!("{} ({dir})", Self::ID),
			Err(_) => Self::ID.to_string(),
		}
	}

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
		match self.path(secret) {
			Ok(path) => path.to_string().into(),
			Err(_) => format!("{}:{}", Self::ID, secret.label()).into(),
		}
	}

	fn get(
		&self,
		secret: SecretRef,
	) -> SendBoxedFuture<Result<Option<String>>> {
		self.unblock(move |this| this.read(&secret))
	}

	fn create(
		&self,
		secret: SecretRef,
		value: SmolStr,
		_meta: SecretMeta,
	) -> SendBoxedFuture<Result> {
		self.unblock(move |this| {
			if this.contains(&secret)? {
				return Err(SecretStoreError::AlreadyExists {
					address: this.address(&secret),
				}
				.into());
			}
			this.write(&secret, &value)
		})
	}

	fn overwrite(
		&self,
		secret: SecretRef,
		value: SmolStr,
		_meta: SecretMeta,
	) -> SendBoxedFuture<Result> {
		self.unblock(move |this| this.write(&secret, &value))
	}

	fn list(&self) -> SendBoxedFuture<Result<Vec<SecretEntry>>> {
		self.unblock(|this| {
			this.labels()?
				.into_iter()
				.map(|label| {
					let secret = SecretRef::new(label);
					SecretEntry {
						address: this.address(&secret),
						secret,
						note: None,
						modified: None,
						roll: None,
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
		self.unblock(move |this| {
			let mut deleted = Vec::new();
			for secret in secrets {
				let path = this.path(&secret)?;
				if fs_ext::exists(&path)? {
					fs_ext::remove(&path)?;
					deleted.push(secret);
				}
			}
			deleted.xok()
		})
	}

	fn lock(&self, secret: SecretRef) -> SendBoxedFuture<Result<SecretLock>> {
		self.unblock(move |this| {
			// the secret's own directory, since its file is replaced by each
			// write and a lock on the store's would hold every other secret
			let dir = this.dir()?.join(Self::LOCKS).join(secret.label());
			fs_ext::create_dir_all(&dir)?;
			let lock = fs_ext::lock_dir(&dir)?;
			match lock.is_held() {
				true => SecretLock::new(lock),
				false => SecretLock::none(),
			}
			.xok()
		})
	}
}

#[cfg(test)]
impl UserSecretStore {
	/// A store in a temp dir, sealed to a fresh identity.
	pub(crate) fn temp() -> (TempDir, Self) {
		let dir = TempDir::new().unwrap();
		let mut identity = AgeIdentityFile::default();
		identity.push(AgeIdentity::generate());
		let store = Self::new((*dir).clone(), identity);
		(dir, store)
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// A value written is sealed on disk, read back, listed and deleted.
	#[beet_core::test]
	async fn seals_each_secret_in_its_own_file() {
		let (dir, store) = UserSecretStore::temp();
		let store = SecretStore::new(store);
		let secret = SecretRef::new("SESSION");
		store.get(&secret).await.unwrap().xpect_none();
		store.overwrite(&secret, "beets", None, None).await.unwrap();
		fs_ext::read_to_string(dir.join("SESSION.age"))
			.unwrap()
			.xpect_starts_with("-----BEGIN AGE ENCRYPTED FILE-----")
			.xnot()
			.xpect_contains("beets");
		store
			.get(&secret)
			.await
			.unwrap()
			.unwrap()
			.expose()
			.xpect_eq("beets");
		store
			.create(&secret, "again", None, SecretRoll::manual("test"))
			.await
			.unwrap_err()
			.xmap(|err| SecretStoreError::is_already_exists(&err))
			.xpect_true();
		store.list().await.unwrap().len().xpect_eq(1);
		store
			.delete(&[secret.clone()])
			.await
			.unwrap()
			.len()
			.xpect_eq(1);
		store.get(&secret).await.unwrap().xpect_none();
	}

	/// A lock holds its own secret alone against another holder of the store,
	/// and is no secret itself.
	#[cfg(unix)]
	#[beet_core::test]
	async fn locks_one_secret() {
		let (_dir, store) = UserSecretStore::temp();
		let other = SecretStore::new(store.clone());
		let store = SecretStore::new(store);
		let secret = SecretRef::new("SESSION");
		let held = store.lock(&secret).await.unwrap();
		held.is_held().xpect_true();
		other
			.lock(&SecretRef::new("ANOTHER"))
			.await
			.unwrap()
			.is_held()
			.xpect_true();
		let released =
			std::sync::Arc::new(core::sync::atomic::AtomicBool::new(false));
		let contender = {
			let released = released.clone();
			async move {
				let lock = other.lock(&secret).await.unwrap();
				released
					.load(core::sync::atomic::Ordering::SeqCst)
					.xpect_true();
				lock
			}
		};
		let release = async move {
			time_ext::sleep_millis(50).await;
			released.store(true, core::sync::atomic::Ordering::SeqCst);
			drop(held);
		};
		futures_lite::future::zip(contender, release)
			.await
			.0
			.is_held()
			.xpect_true();
		store.list().await.unwrap().is_empty().xpect_true();
	}
}
