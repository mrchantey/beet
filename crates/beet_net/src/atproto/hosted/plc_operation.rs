//! [`PlcOperation`]: the changes a `did:plc` is made of, and who signs them.
use crate::prelude::*;
use alloc::collections::BTreeMap;
use alloc::sync::Arc;
use beet_core::prelude::*;

/// One operation of a `did:plc`, its whole state from then on: who may change
/// it, the keys it names, its handle and its PDS. The first, its genesis, is
/// what the did is the hash of ([`Did::plc_of`]), and each after it names the
/// one before.
///
/// <https://web.plc.directory/spec/v0.1/did-plc>
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlcOperation {
	/// Always [`TYPE`](Self::TYPE).
	pub r#type: SmolStr,
	/// The keys that may change the did, each a `did:key`, the first
	/// strongest: it may undo what a later one did for 72 hours.
	pub rotation_keys: Vec<SmolStr>,
	/// The keys the did names, each a `did:key`, by name: `atproto` signs its
	/// repo, `atproto_kem` is its spaces'.
	pub verification_methods: BTreeMap<SmolStr, SmolStr>,
	/// Its handle, ie `at://ada.example`.
	pub also_known_as: Vec<SmolStr>,
	/// Its services by name, `atproto_pds` its PDS.
	pub services: BTreeMap<SmolStr, PlcService>,
	/// The operation this follows, `None` for the genesis.
	pub prev: Option<Cid>,
	/// A rotation key's signature over all of the above.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub sig: Option<SmolStr>,
}

/// A service a [`PlcOperation`] names.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlcService {
	/// What kind it is.
	pub r#type: SmolStr,
	/// Where it answers.
	pub endpoint: SmolStr,
}

impl PlcOperation {
	/// The type of an operation.
	pub const TYPE: &'static str = "plc_operation";
	/// The name of the key that signs a repo.
	pub const SIGNING: &'static str = "atproto";
	/// The name of the key a space's readers encapsulate to.
	pub const KEM: &'static str = "atproto_kem";
	/// The name of the service that is an account's PDS.
	pub const PDS: &'static str = "atproto_pds";
	/// The type of that service.
	pub const PDS_TYPE: &'static str = "AtprotoPersonalDataServer";

	/// This operation following `previous`, unsigned.
	pub fn after(mut self, previous: &Self) -> Result<Self> {
		self.prev = Some(previous.cid()?);
		self.sig = None;
		self.xok()
	}

	/// This operation signed by `signer`.
	pub async fn sign(mut self, signer: &PlcSigner) -> Result<Self> {
		self.sig = None;
		self.sig =
			Some(Es256Key::encode(&signer.sign(self.block()?).await?).into());
		self.xok()
	}

	/// The did this operation begins.
	///
	/// ## Errors
	/// Errors where it is unsigned or follows another.
	pub fn genesis_did(&self) -> Result<Did> {
		if self.sig.is_none() || self.prev.is_some() {
			bevybail!("a did is begun by one signed operation following none");
		}
		Did::plc_of(&self.block()?).xok()
	}

	/// The cid the next operation names this one by.
	pub fn cid(&self) -> Result<Cid> {
		Cid::new(Cid::DAG_CBOR, &self.block()?).xok()
	}

	/// Refuse an operation no one of `rotation_keys` signed, answering which
	/// did.
	pub fn verify(&self, rotation_keys: &[SmolStr]) -> Result<usize> {
		let Some(sig) = &self.sig else {
			bevybail!("the operation is unsigned");
		};
		let signature = Es256Key::decode(sig)?;
		let message = Self {
			sig: None,
			..self.clone()
		}
		.block()?;
		rotation_keys
			.iter()
			.position(|key| {
				AccountKey::parse(key)
					.and_then(|key| key.verify(&message, &signature))
					.is_ok()
			})
			.ok_or_else(|| {
				bevyhow!("no rotation key of the did signed the operation")
			})
	}

	/// The document the did resolves to with this its latest operation.
	pub fn document(&self, did: &Did) -> Result<DidDocument> {
		DidDocument {
			id: did.clone(),
			also_known_as: self.also_known_as.clone(),
			verification_method: self
				.verification_methods
				.iter()
				.map(|(name, key)| {
					let Some(multibase) = key.strip_prefix("did:key:") else {
						bevybail!("`{key}` is no did:key");
					};
					VerificationMethod {
						id: format!("{did}#{name}").into(),
						r#type: "Multikey".into(),
						controller: did.as_str().into(),
						public_key_multibase: multibase.into(),
					}
					.xok()
				})
				.collect::<Result<_>>()?,
			service: self
				.services
				.iter()
				.map(|(name, service)| DidService {
					id: format!("#{name}").into(),
					r#type: service.r#type.clone(),
					service_endpoint: service.endpoint.clone(),
				})
				.collect(),
		}
		.xok()
	}

	fn block(&self) -> Result<Vec<u8>> {
		MediaType::DagCbor.serialize(&AtprotoValue::from_serde(self)?)
	}
}

/// A rotation key a host changes its accounts' dids with, wherever it is
/// kept: [`Es256Key`] in the host's memory, read from a [`SecretStore`], or
/// a key service that signs and never gives the key up (`KmsSigner`).
#[derive(Clone)]
pub struct PlcSigner(Arc<dyn PlcSignerProvider>);

impl core::fmt::Debug for PlcSigner {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.debug_tuple("PlcSigner").field(&self.did_key()).finish()
	}
}

/// Where a [`PlcSigner`]'s key is.
pub trait PlcSignerProvider: 'static + Send + Sync {
	/// The key's public half.
	fn did_key(&self) -> DidKey;

	/// The low-S P-256 signature of `message`, hashed with SHA-256, `r`
	/// then `s`.
	fn sign(&self, message: Vec<u8>) -> SendBoxedFuture<Result<[u8; 64]>>;
}

impl PlcSignerProvider for Es256Key {
	fn did_key(&self) -> DidKey { DidKey::of(self) }
	fn sign(&self, message: Vec<u8>) -> SendBoxedFuture<Result<[u8; 64]>> {
		let signature = Es256Key::sign(self, &message);
		Box::pin(async move { Ok(signature) })
	}
}

impl PlcSigner {
	/// The signer over `provider`.
	pub fn new(provider: impl PlcSignerProvider) -> Self {
		Self(Arc::new(provider))
	}

	/// The key `secret` holds, made and kept there where it holds none.
	pub async fn ensure(stored: &StoredSecret) -> Result<Self> {
		let value = stored
			.ensure(
				Some("the rotation key a PDS changes its accounts' dids with"),
				SecretRoll::manual(
					"never without first naming another in every account's \
					 did: lost, this host can move none of them",
				),
				async || Ok(Es256Key::generate()?.secret().as_str().into()),
			)
			.await?;
		let secret = HostSecret::bytes(value.expose())?;
		Self::new(Es256Key::from_secret(&Es256Key::encode(&secret))?).xok()
	}

	/// The key as an operation names it, a `did:key`.
	pub fn did_key(&self) -> SmolStr { self.0.did_key().to_string().into() }

	/// The signature of `message`.
	pub async fn sign(&self, message: Vec<u8>) -> Result<[u8; 64]> {
		self.0.sign(message).await
	}
}

/// An operation as its directory logged it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlcEntry {
	/// What the next names it by.
	pub cid: Cid,
	/// Whether a stronger key undid it.
	pub nullified: bool,
	/// When the directory took it.
	#[serde(rename = "createdAt", with = "timestamp_iso8601")]
	pub created: Timestamp,
	operation: Value,
}

impl PlcEntry {
	/// `operation` as taken at `created`.
	pub fn new(operation: &PlcOperation, created: Timestamp) -> Result<Self> {
		Self {
			cid: operation.cid()?,
			nullified: false,
			created,
			operation: Value::from_serde(operation)?,
		}
		.xok()
	}

	/// The operation.
	///
	/// ## Errors
	/// Errors for one of another kind, ie of a did begun before there was
	/// one kind, or ended.
	pub fn operation(&self) -> Result<PlcOperation> {
		if self.operation["type"].as_str().ok() != Some(PlcOperation::TYPE) {
			bevybail!(
				"a `{}` operation is none this host can follow",
				self.operation["type"].as_str().unwrap_or("nameless")
			);
		}
		self.operation.clone().into_serde::<PlcOperation>()?.xok()
	}
}

/// The directory a `did:plc` is changed and resolved through.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlcDirectory {
	/// Its address, ie [`DidResolver::PLC_DIRECTORY`].
	pub url: SmolStr,
}

impl PlcDirectory {
	/// The directory at `url`.
	pub fn new(url: impl AsRef<str>) -> Self {
		Self {
			url: url.as_ref().trim_end_matches('/').into(),
		}
	}

	/// The latest operation of `did`, `None` for one the directory never
	/// saw.
	pub async fn latest(&self, did: &Did) -> Result<Option<PlcOperation>> {
		let response = Request::get(format!("{}/{did}/log/last", self.url))
			.send()
			.await?;
		if response.status() == StatusCode::NOT_FOUND {
			return Ok(None);
		}
		let operation = response.into_result().await?.json::<Value>().await?;
		if operation["type"].as_str().ok() != Some(PlcOperation::TYPE) {
			bevybail!(
				"{did} was last changed by a `{}` operation, which this host \
				 cannot follow",
				operation["type"].as_str().unwrap_or("nameless")
			);
		}
		operation.into_serde::<PlcOperation>()?.xmap(Some).xok()
	}

	/// Every operation of `did`, the first first, those undone among them.
	pub async fn log(&self, did: &Did) -> Result<Vec<PlcEntry>> {
		Request::get(format!("{}/{did}/log/audit", self.url))
			.send()
			.await?
			.into_result()
			.await?
			.json::<Vec<PlcEntry>>()
			.await
	}

	/// Submit `operation` as `did`'s next.
	pub async fn submit(&self, did: &Did, operation: &PlcOperation) -> Result {
		Request::post(format!("{}/{did}", self.url))
			.with_json_body(operation)?
			.send()
			.await?
			.into_result()
			.await
			.map_err(|err| {
				bevyhow!("the directory refused an operation of {did}: {err}")
			})?;
		OK
	}
}

#[cfg(test)]
mod test {
	use super::*;

	fn operation(key: &Es256Key) -> PlcOperation {
		let key = SmolStr::from(DidKey::of(key).to_string());
		PlcOperation {
			r#type: PlcOperation::TYPE.into(),
			rotation_keys: vec![key.clone()],
			verification_methods: [(PlcOperation::SIGNING.into(), key)].into(),
			also_known_as: vec!["at://ada.example".into()],
			services: [(PlcOperation::PDS.into(), PlcService {
				r#type: PlcOperation::PDS_TYPE.into(),
				endpoint: "https://pds.example".into(),
			})]
			.into(),
			prev: None,
			sig: None,
		}
	}

	/// A did is its first operation's hash, and only a key the operation
	/// before names may follow it.
	#[beet_core::test]
	async fn signs_a_chain() {
		let (key, other) =
			(Es256Key::generate().unwrap(), Es256Key::generate().unwrap());
		let signer = PlcSigner::new(key.clone());
		let genesis = operation(&key).sign(&signer).await.unwrap();
		let did = genesis.genesis_did().unwrap();
		did.method().xpect_eq(DidMethod::Plc);
		genesis.verify(&genesis.rotation_keys).unwrap().xpect_eq(0);
		let document = genesis.document(&did).unwrap();
		document
			.pds_endpoint()
			.unwrap()
			.xpect_eq("https://pds.example");
		document.handle().xpect_eq(Some("ada.example"));

		let next = operation(&key).after(&genesis).unwrap();
		let signed = next.clone().sign(&signer).await.unwrap();
		signed.verify(&genesis.rotation_keys).unwrap();
		signed.prev.clone().xpect_eq(Some(genesis.cid().unwrap()));
		signed.genesis_did().unwrap_err();
		next.sign(&PlcSigner::new(other))
			.await
			.unwrap()
			.verify(&genesis.rotation_keys)
			.unwrap_err();
	}
}
