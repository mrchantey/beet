//! [`RuntimeKeyring`]: the keys one runtime holds of a runtime key.
use crate::prelude::*;
use beet_core::prelude::*;
use core::fmt;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::RwLock;

/// The keys one runtime holds of a [`RuntimeKey`], landed on the
/// declaration's entity: the ring read from where the runtime finds it
/// (its stack's secret store, the launch's environment, a Worker's binding)
/// on first use and kept as the keys derived from it, never the stored text.
///
/// Opaque, as a crypto library's key is: it is not `Reflect`, `Serialize`
/// or `Display`, its [`Debug`] prints the label, where the ring is read and
/// the key ids, and nothing answers a key's bytes. A runtime signs and
/// verifies through it, and the deploy's ring operations work on the
/// stored value ([`RuntimeKeyValue`]) instead.
///
/// ## Example
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// async_ext::block_on(async {
/// 	let store = SecretStore::new(MemorySecretStore::default());
/// 	let secret = SecretRef::new("runtime-key");
/// 	let ring = RuntimeKeyValue::mint("runtime-key")?;
/// 	store
/// 		.create(&secret, ring.to_value().expose(), None, SecretRoll::Remint)
/// 		.await?;
/// 	let keyring =
/// 		RuntimeKeyring::stored("runtime-key", StoredSecret::new(store, secret));
/// 	keyring.key_ids().await?.xpect_eq(ring.key_ids());
/// 	format!("{keyring:?}").xpect_contains(ring.key_ids()[0].as_str());
/// 	Ok::<_, BevyError>(())
/// })
/// .unwrap();
/// ```
///
/// No path prints, serializes or reflects it:
///
/// ```compile_fail
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// fn displays(_: impl core::fmt::Display) {}
/// displays(RuntimeKeyring::refusing("runtime-key", ""));
/// ```
///
/// ```compile_fail
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// fn serializes(_: impl serde::Serialize) {}
/// serializes(RuntimeKeyring::refusing("runtime-key", ""));
/// ```
///
/// ```compile_fail
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// fn reflects(_: impl Reflect) {}
/// reflects(RuntimeKeyring::refusing("runtime-key", ""));
/// ```
#[derive(Clone, Component)]
pub struct RuntimeKeyring {
	/// The declaration's label, what every message names it by.
	label: SmolStr,
	/// Where the ring is read.
	source: KeySource,
	/// The keys last read, shared by every clone.
	held: Arc<RwLock<Option<Arc<HeldKeys>>>>,
	/// Every nonce a verified signature carried, by its `created`, pruned
	/// once no request carrying it can still verify, shared by every clone.
	seen: Arc<Mutex<HashMap<SmolStr, i64>>>,
}

/// Where a runtime reads its ring.
#[derive(Clone)]
enum KeySource {
	/// A store holding it, its absence a fault the declaration names.
	Stored(StoredSecret),
	/// The launch's environment record, minted into the environment when
	/// absent, so the process and every child inheriting it agree.
	Local(StoredSecret),
	/// No key in this runtime, and why.
	Refused(SmolStr),
}

/// The keys a runtime holds, derived from one read of its ring.
pub(crate) struct HeldKeys {
	/// Every key, newest first, all of which a verifier accepts.
	keys: Vec<DerivedKey>,
	/// The key a signer signs with, the newest delivered one.
	signing: DerivedKey,
	/// When the ring was read.
	read_at: Instant,
}

impl HeldKeys {
	fn new(ring: &RuntimeKeyValue) -> Self {
		Self {
			keys: ring.derive(),
			signing: ring.signing(),
			read_at: Instant::now(),
		}
	}

	/// Every key, newest first.
	pub(crate) fn keys(&self) -> &[DerivedKey] { &self.keys }

	/// The key a signer signs with.
	pub(crate) fn signing(&self) -> &DerivedKey { &self.signing }

	/// When the ring was read.
	pub(crate) fn read_at(&self) -> Instant { self.read_at }
}

impl fmt::Debug for RuntimeKeyring {
	fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
		let held = self.cached().map(|held| {
			held.keys
				.iter()
				.map(|key| key.id().to_string())
				.collect::<Vec<_>>()
		});
		f.debug_struct("RuntimeKeyring")
			.field("label", &self.label)
			.field("source", &self.describe())
			.field("keys", &held)
			.finish()
	}
}

impl RuntimeKeyring {
	/// The ring `secret` holds, required: how a runtime under remote access
	/// reads its stack's secret store.
	pub fn stored(label: impl Into<SmolStr>, secret: StoredSecret) -> Self {
		Self::new(label, KeySource::Stored(secret))
	}

	/// The ring the launch's environment record `env` holds, else one
	/// minted into the process environment on first use: how a local launch
	/// needs no setup. `env` is shared with every beet child the launch
	/// starts ([`env_ext::share_with_children`]), so parent and child agree.
	pub fn local(label: impl Into<SmolStr>, env: &str) -> Self {
		env_ext::share_with_children(env);
		Self::new(
			label,
			KeySource::Local(StoredSecret::new(
				SecretStore::new(EnvSecretStore),
				SecretRef::new(env),
			)),
		)
	}

	/// A fresh ring held in memory alone, gone with the process: a test's
	/// key, or one a runtime keeps between its own parts in process.
	///
	/// ## Errors
	/// Errors when the platform has no entropy source.
	pub fn memory(label: impl Into<SmolStr>) -> Result<Self> {
		let label = label.into();
		let secret = SecretRef::new(label.clone());
		let store = MemorySecretStore::default()
			.with_value(&secret, &RuntimeKeyValue::mint(&label)?.to_value());
		Self::stored(label, StoredSecret::new(SecretStore::new(store), secret))
			.xok()
	}

	/// No key in this runtime, every use refused with `why`: a visitor's
	/// runtime, ie a browser tab, which never holds the package's key.
	pub fn refusing(
		label: impl Into<SmolStr>,
		why: impl Into<SmolStr>,
	) -> Self {
		Self::new(label, KeySource::Refused(why.into()))
	}

	fn new(label: impl Into<SmolStr>, source: KeySource) -> Self {
		Self {
			label: label.into(),
			source,
			held: default(),
			seen: default(),
		}
	}

	/// The declaration's label.
	pub fn label(&self) -> &str { &self.label }

	/// Why this runtime holds no key, `None` where it holds one: a
	/// visitor's runtime is one whose keyring is [`refusing`](Self::refusing).
	pub fn refusal(&self) -> Option<&str> {
		match &self.source {
			KeySource::Refused(why) => Some(why),
			KeySource::Stored(_) | KeySource::Local(_) => None,
		}
	}

	/// Where the ring is read, for a log and a refusal: the label and the
	/// store's address, never a value.
	pub fn describe(&self) -> String {
		match &self.source {
			KeySource::Stored(secret) | KeySource::Local(secret) => {
				format!("runtime key `{}` ({})", self.label, secret.describe())
			}
			KeySource::Refused(_) => format!("runtime key `{}`", self.label),
		}
	}

	/// Every key's id, newest first, read on first use.
	///
	/// ## Errors
	/// Errors as the first read does.
	pub async fn key_ids(&self) -> Result<Vec<SmolStr>> {
		self.held()
			.await?
			.keys
			.iter()
			.map(|key| SmolStr::new(key.id()))
			.collect::<Vec<_>>()
			.xok()
	}

	/// The keys this runtime holds, read once and then kept.
	///
	/// ## Errors
	/// Errors when this runtime holds no key, the store has none or cannot be
	/// read, or the ring is malformed.
	pub(crate) async fn held(&self) -> Result<Arc<HeldKeys>> {
		match self.cached() {
			Some(held) => held.xok(),
			None => self.reload().await,
		}
	}

	/// Read the ring again, as a verifier does on a key id it does not hold.
	///
	/// ## Errors
	/// Errors as [`held`](Self::held) does.
	pub(crate) async fn reload(&self) -> Result<Arc<HeldKeys>> {
		let ring = self.read().await?;
		let held = Arc::new(HeldKeys::new(&ring));
		*self.held.write().unwrap_or_else(|err| err.into_inner()) =
			Some(held.clone());
		held.xok()
	}

	/// Record `nonce`, a verified signature's, answering whether it was
	/// unseen. Every nonce no request can still verify with is pruned first:
	/// one arriving after the window is refused as stale, and one verified
	/// after the hold since its arrival is refused as held.
	pub(crate) fn first_use(
		&self,
		nonce: &str,
		created: i64,
		now: i64,
	) -> bool {
		const KEPT_SECS: i64 =
			RuntimeKeySignature::WINDOW_SECS + RuntimeKeySignature::HOLD_SECS;
		let mut seen = self.seen.lock().unwrap_or_else(|err| err.into_inner());
		seen.retain(|_, seen| now - *seen <= KEPT_SECS);
		seen.insert(nonce.into(), created).is_none()
	}

	fn cached(&self) -> Option<Arc<HeldKeys>> {
		self.held
			.read()
			.unwrap_or_else(|err| err.into_inner())
			.clone()
	}

	/// The ring where this runtime finds it.
	async fn read(&self) -> Result<RuntimeKeyValue> {
		let value = match &self.source {
			KeySource::Refused(why) => {
				bevybail!("{} is not held here: {why}", self.describe())
			}
			KeySource::Stored(secret) => {
				secret.get().await?.ok_or_else(|| {
					bevyhow!(
						"no {}: a deploy mints it, so deploy the stack declaring \
					 `<RuntimeKey/>`",
						self.describe()
					)
				})?
			}
			KeySource::Local(secret) => match secret.get().await? {
				Some(value) => value,
				None => self.mint_local(secret).await?,
			},
		};
		RuntimeKeyValue::parse(&self.label, &value)
	}

	/// Mint a ring into the process environment, once per process however
	/// many declarations ask at once, so every runtime of the process and
	/// every child it starts agree. Logged at debug by key id, never by
	/// value.
	async fn mint_local(&self, secret: &StoredSecret) -> Result<SecretValue> {
		static MINT: Mutex<()> = Mutex::new(());
		let env = secret.secret().label();
		let _guard = MINT.lock().unwrap_or_else(|err| err.into_inner());
		// another declaration of the process may have minted while this one
		// waited
		if let Ok(value) = env_ext::var(env) {
			return SecretValue::new(value).xok();
		}
		let ring = RuntimeKeyValue::mint(&self.label)?;
		let value = ring.to_value();
		// SAFETY: serialized by `MINT`, and a variable only the runtime key
		// reads, so no other thread is reading it mid-write
		unsafe { env_ext::set_var(env, value.expose()) }?;
		debug!(
			"minted {} into the process environment as `{env}`, key {}: set \
			 the `{env}` record for launches started apart to agree",
			self.describe(),
			ring.key_ids()[0]
		);
		value.xok()
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// A store holding `ring` under `runtime-key`.
	async fn stored(ring: &RuntimeKeyValue) -> (SecretStore, RuntimeKeyring) {
		let store = SecretStore::new(MemorySecretStore::default());
		let secret = SecretRef::new("runtime-key");
		store
			.create(&secret, ring.to_value().expose(), None, SecretRoll::Remint)
			.await
			.unwrap();
		let keyring = RuntimeKeyring::stored(
			"runtime-key",
			StoredSecret::new(store.clone(), secret),
		);
		(store, keyring)
	}

	/// Neither the stored value nor a derived key reaches a format.
	#[beet_core::test]
	async fn debug_prints_ids_alone() {
		let ring = RuntimeKeyValue::mint("runtime-key").unwrap();
		let (_, keyring) = stored(&ring).await;
		let held = keyring.held().await.unwrap();
		let debug = format!("{keyring:?}");
		debug
			.clone()
			.xpect_contains(ring.key_ids()[0].as_str())
			.xpect_contains("runtime-key")
			.xnot()
			.xpect_contains(ring.to_value().expose());
		let mac = digest_ext::to_hex(held.signing().mac());
		debug.xnot().xpect_contains(mac.as_str());
		format!("{:?}", held.signing())
			.xnot()
			.xpect_contains(mac.as_str());
	}

	/// A keyring keeps what it read until told to read again, as a verifier
	/// does on an id it does not hold.
	#[beet_core::test]
	async fn reloads_on_demand() {
		let ring = RuntimeKeyValue::mint("runtime-key").unwrap();
		let (store, keyring) = stored(&ring).await;
		keyring.key_ids().await.unwrap().xpect_eq(ring.key_ids());
		let rolled = ring.push_pending("runtime-key").unwrap().deliver();
		store
			.overwrite(
				&SecretRef::new("runtime-key"),
				rolled.to_value().expose(),
				None,
				None,
			)
			.await
			.unwrap();
		// still the ring first read
		keyring.key_ids().await.unwrap().xpect_eq(ring.key_ids());
		keyring.reload().await.unwrap();
		keyring.key_ids().await.unwrap().xpect_eq(rolled.key_ids());
	}

	/// A stored ring's absence names the deploy, and a refusing keyring its
	/// reason.
	#[beet_core::test]
	async fn refusals_name_the_fix() {
		RuntimeKeyring::stored(
			"runtime-key",
			StoredSecret::new(
				SecretStore::new(MemorySecretStore::default()),
				SecretRef::new("runtime-key"),
			),
		)
		.key_ids()
		.await
		.unwrap_err()
		.to_string()
		.xpect_contains("deploy the stack declaring `<RuntimeKey/>`");
		RuntimeKeyring::refusing("runtime-key", "a visitor's runtime")
			.key_ids()
			.await
			.unwrap_err()
			.to_string()
			.xpect_contains("a visitor's runtime");
	}

	/// Native only: a browser has no process environment to mint into.
	#[cfg(not(target_arch = "wasm32"))]
	mod local {
		use crate::prelude::*;
		use beet_core::prelude::*;

		/// Two declarations of one process agree on the ring the first
		/// minted, and a beet child it starts reads the same, though a
		/// bootstrapped child is stripped of every other `BEET_*` variable.
		#[beet_core::test]
		async fn mints_once_per_process() {
			const ENV: &str = "BEET_TEST_RUNTIME_KEY_MINT";
			let first = RuntimeKeyring::local("runtime-key", ENV);
			let second = RuntimeKeyring::local("runtime-key", ENV);
			let ids = first.key_ids().await.unwrap();
			second.key_ids().await.unwrap().xpect_eq(ids.clone());
			let output = ChildProcess::new("sh")
				.with_args(["-c", &format!("printf %s \"${ENV}\"")])
				.with_bootstrap(&default())
				.unwrap()
				.run_async()
				.await
				.unwrap();
			RuntimeKeyValue::parse(
				"runtime-key",
				&SecretValue::new(String::from_utf8(output.stdout).unwrap()),
			)
			.unwrap()
			.key_ids()
			.xpect_eq(ids);
			// SAFETY: test-only, a name no other test reads
			unsafe { env_ext::remove_var(ENV).unwrap() };
		}

		/// A record the launch's environment holds is read, never replaced.
		#[beet_core::test]
		async fn reads_the_record() {
			const ENV: &str = "BEET_TEST_RUNTIME_KEY_RECORD";
			let ring = RuntimeKeyValue::mint("runtime-key").unwrap();
			// SAFETY: test-only, a name no other test reads
			unsafe { env_ext::set_var(ENV, ring.to_value().expose()).unwrap() };
			RuntimeKeyring::local("runtime-key", ENV)
				.key_ids()
				.await
				.unwrap()
				.xpect_eq(ring.key_ids());
			unsafe { env_ext::remove_var(ENV).unwrap() };
		}
	}
}
