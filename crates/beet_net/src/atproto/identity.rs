//! Resolving the two names an account has: a did to the document saying where
//! its repo lives, and a handle to the did it points at right now.
use crate::prelude::*;
use beet_core::prelude::*;

/// Resolves a [`Did`] to its [`DidDocument`]: a `did:plc` through the PLC
/// directory, a `did:web` from its host's `/.well-known/did.json`.
///
/// The did is permanent and the document is where it says what moves: the
/// PDS hosting the repo and the handle it claims. A world's resource is the
/// one a service verifying an account's token resolves through, the public
/// directory where it holds none.
#[derive(Debug, Clone, PartialEq, Eq, Resource)]
pub struct DidResolver {
	/// The PLC directory a `did:plc` resolves through.
	pub plc_directory: SmolStr,
}

impl Default for DidResolver {
	fn default() -> Self {
		Self {
			plc_directory: SmolStr::new_static(Self::PLC_DIRECTORY),
		}
	}
}

impl DidResolver {
	/// The public PLC directory.
	pub const PLC_DIRECTORY: &'static str = "https://plc.directory";

	/// The document `did` resolves to.
	pub async fn resolve(&self, did: &Did) -> Result<DidDocument> {
		let url = match did.method() {
			DidMethod::Plc => format!("{}/{did}", self.plc_directory),
			DidMethod::Web => format!(
				"https://{}/.well-known/did.json",
				did.identifier().replace("%3A", ":")
			),
		};
		let document = Request::get(url)
			.send()
			.await?
			.into_result()
			.await
			.map_err(|err| bevyhow!("resolving {did}: {err}"))?
			.json::<DidDocument>()
			.await?;
		if document.id != *did {
			bevybail!(
				"resolving {did} answered the document of {}",
				document.id
			);
		}
		document.xok()
	}
}

/// The parts of a did document atproto reads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DidDocument {
	/// The did this document describes.
	pub id: Did,
	/// The names the account claims, ie `at://beetlover.beet.org`.
	#[serde(default, rename = "alsoKnownAs")]
	pub also_known_as: Vec<SmolStr>,
	/// The keys the account names: its `#atproto` signing key, and the
	/// `#atproto_kem` key a space's syncer encapsulates to.
	#[serde(default, rename = "verificationMethod")]
	pub verification_method: Vec<VerificationMethod>,
	/// The services the account names, its PDS among them.
	#[serde(default)]
	pub service: Vec<DidService>,
}

/// One key a did document names, in atproto's multikey encoding.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerificationMethod {
	/// The key's id, `<did>#atproto` or `<did>#atproto_kem`.
	pub id: SmolStr,
	/// The key type, `Multikey` but in a document from before it, whose type
	/// names the curve.
	#[serde(rename = "type")]
	pub r#type: SmolStr,
	/// The did controlling the key, the document's own.
	pub controller: SmolStr,
	/// The public key, a multibase multikey, else the bare point where the
	/// type names the curve.
	#[serde(rename = "publicKeyMultibase")]
	pub public_key_multibase: SmolStr,
}

impl VerificationMethod {
	/// The key, whichever way the document spells it.
	///
	/// ## Errors
	/// Errors where it is no key of a curve atproto signs with.
	pub fn key(&self) -> Result<AccountKey> {
		let multibase = self.public_key_multibase.as_str();
		let point = || {
			multibase
				.strip_prefix('z')
				.ok_or_else(|| bevyhow!("a key is base58btc, prefixed `z`"))
				.and_then(DidKey::base58_decode)
		};
		match self.r#type.as_str() {
			"EcdsaSecp256k1VerificationKey2019" => {
				k256::PublicKey::from_sec1_bytes(&point()?)
					.map(AccountKey::K256)
					.map_err(|_| {
						bevyhow!("`{multibase}` is not a point on secp256k1")
					})
			}
			"EcdsaSecp256r1VerificationKey2019" => {
				p256::PublicKey::from_sec1_bytes(&point()?)
					.map(AccountKey::P256)
					.map_err(|_| {
						bevyhow!("`{multibase}` is not a point on P-256")
					})
			}
			_ => AccountKey::from_multibase(multibase),
		}
	}
}

/// One service a did document names.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DidService {
	/// The service id, `#atproto_pds` for the PDS.
	pub id: SmolStr,
	/// The service type, `AtprotoPersonalDataServer` for the PDS.
	#[serde(rename = "type")]
	pub r#type: SmolStr,
	/// Where the service answers.
	#[serde(rename = "serviceEndpoint")]
	pub service_endpoint: SmolStr,
}

impl DidDocument {
	/// The PDS hosting this account's repo, ie
	/// `https://chalciporus.us-west.host.bsky.network`.
	pub fn pds_endpoint(&self) -> Result<SmolStr> {
		self.service
			.iter()
			.find(|service| {
				service.id.ends_with("#atproto_pds")
					&& service.r#type == "AtprotoPersonalDataServer"
			})
			.map(|service| {
				SmolStr::new(service.service_endpoint.trim_end_matches('/'))
			})
			.ok_or_else(|| {
				bevyhow!("the did document of {} names no PDS", self.id)
			})
	}

	/// The account's `#atproto` key, which signs its repo and the service
	/// auth tokens its PDS mints for it ([`ServiceAuth`]).
	pub fn signing_key(&self) -> Result<AccountKey> {
		self.verification_method
			.iter()
			.find(|method| {
				method.id.ends_with("#atproto")
					&& (method.controller.is_empty()
						|| method.controller == self.id.as_str())
			})
			.ok_or_else(|| {
				bevyhow!(
					"the did document of {} names no `#atproto` signing key",
					self.id
				)
			})?
			.key()
	}

	/// The account's `#atproto_kem` key: the P-256 key a space's syncer
	/// derives each request's MAC secret against, its private half held by
	/// the repo host.
	pub fn kem_key(&self) -> Result<DidKey> {
		self.verification_method
			.iter()
			.find(|method| {
				method.id.ends_with("#atproto_kem")
					&& (method.controller.is_empty()
						|| method.controller == self.id.as_str())
			})
			.ok_or_else(|| {
				bevyhow!(
					"the did document of {} names no `#atproto_kem` key, so \
					 its repo in a space cannot answer a syncer",
					self.id
				)
			})?
			.key()?
			.xmap(|key| match key {
				AccountKey::P256(key) => DidKey::new(key).xok(),
				AccountKey::K256(_) => bevybail!(
					"the `#atproto_kem` key of {} is no P-256 key",
					self.id
				),
			})
	}

	/// The handle this account claims, ie `beetlover.beet.org`.
	pub fn handle(&self) -> Option<&str> {
		self.also_known_as
			.iter()
			.find_map(|name| name.strip_prefix("at://"))
	}
}

/// Resolves a handle to the did it points at right now.
///
/// The one direction that has to be re-asked: a did is permanent and a handle
/// is a name pointed at one, so a handle may move to another account, or stop
/// resolving entirely when its dns record goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HandleResolver {
	/// The walk every resolver makes, with no service between: the
	/// `_atproto.<handle>` TXT record over DNS-over-HTTPS at `doh`, else the
	/// handle's `https://<handle>/.well-known/atproto-did`. Works wherever an
	/// http request does, a browser included.
	Direct {
		/// A DNS-over-HTTPS endpoint answering `application/dns-json`.
		doh: SmolStr,
	},
	/// `com.atproto.identity.resolveHandle` on an xrpc service, an AppView or
	/// a PDS: the answer that service's clients see, cache included.
	Service {
		/// The service host, ie [`AppView::PUBLIC`].
		host: SmolStr,
	},
}

impl Default for HandleResolver {
	fn default() -> Self {
		Self::Direct {
			doh: SmolStr::new_static(DohResolver::CLOUDFLARE),
		}
	}
}

impl HandleResolver {
	/// Ask `host`'s `resolveHandle`, see [`HandleResolver::Service`].
	pub fn service(host: impl Into<SmolStr>) -> Self {
		Self::Service { host: host.into() }
	}

	/// The did `handle` resolves to; a handle nothing points at is an error
	/// rather than an empty answer.
	pub async fn resolve(&self, handle: &str) -> Result<Did> {
		let handle = handle.trim_start_matches('@').to_ascii_lowercase();
		match self {
			Self::Service { host } => Request::get(format!(
				"{host}/xrpc/com.atproto.identity.resolveHandle"
			))
			.with_param("handle", &handle)
			.send()
			.await?
			.into_result()
			.await
			.map_err(|err| {
				bevyhow!("resolving @{handle} through {host}: {err}")
			})?
			.json::<ResolveHandleResponse>()
			.await?
			.did
			.xok(),
			Self::Direct { doh } => match DohResolver::new(doh.clone())
				.did_record(&format!("_atproto.{handle}"))
				.await?
			{
				Some(did) => did.xok(),
				None => Self::well_known(&handle).await,
			},
		}
	}

	/// The did the handle's own host serves.
	async fn well_known(handle: &str) -> Result<Did> {
		let body =
			Request::get(format!("https://{handle}/.well-known/atproto-did"))
				.send()
				.await?
				.into_result()
				.await
				.map_err(|err| {
					bevyhow!(
						"@{handle} does not resolve: no `_atproto.{handle}` TXT \
				 record and no `/.well-known/atproto-did`: {err}"
					)
				})?
				.text()
				.await?;
		Did::parse(body.trim()).map_err(|err| {
			bevyhow!(
				"@{handle} does not resolve: no `_atproto.{handle}` TXT \
				 record, and `/.well-known/atproto-did` answers no did: {err}"
			)
		})
	}
}

/// The `com.atproto.identity.resolveHandle` output.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResolveHandleResponse {
	/// The did the handle points at.
	pub did: Did,
}

/// A DNS-over-HTTPS endpoint answering `application/dns-json`, asked for the
/// one TXT record both atproto's names hang on: `did=<did>` at
/// `_atproto.<handle>` makes a handle, at `_lexicon.<authority>` names the
/// account publishing a lexicon. Works wherever an http request does, a
/// browser included.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DohResolver {
	/// The endpoint, ie [`CLOUDFLARE`](Self::CLOUDFLARE).
	endpoint: SmolStr,
}

impl Default for DohResolver {
	fn default() -> Self { Self::new(Self::CLOUDFLARE) }
}

impl DohResolver {
	/// Cloudflare's DNS-over-HTTPS json endpoint.
	pub const CLOUDFLARE: &'static str = "https://cloudflare-dns.com/dns-query";
	/// The DNS record type of a TXT record.
	const TXT: u16 = 16;

	/// Ask the DNS-over-HTTPS json endpoint `endpoint`.
	pub fn new(endpoint: impl Into<SmolStr>) -> Self {
		Self {
			endpoint: endpoint.into(),
		}
	}

	/// The did the `did=` TXT record at `name` names, `None` when there is
	/// none. Two records is an error: resolvers do not merge them, so the
	/// name resolves to neither.
	pub async fn did_record(&self, name: &str) -> Result<Option<Did>> {
		let answer = Request::get(self.endpoint.as_str())
			.with_param("name", name)
			.with_param("type", "TXT")
			.with_header_raw("accept", "application/dns-json")
			.send()
			.await?
			.into_result()
			.await?
			.json::<DnsAnswer>()
			.await?;
		let dids = answer
			.answer
			.iter()
			.filter(|record| record.r#type == Self::TXT)
			.filter_map(|record| {
				record.data.trim_matches('"').strip_prefix("did=")
			})
			.map(Did::parse)
			.collect::<Result<Vec<_>>>()?;
		match dids.as_slice() {
			[] => Ok(None),
			[did] => Ok(Some(did.clone())),
			_ => bevybail!(
				"`{name}` holds {} did records, so it resolves to none of them",
				dids.len()
			),
		}
	}
}

/// A DNS-over-HTTPS json answer, the parts a TXT lookup reads.
#[derive(Debug, Deserialize)]
struct DnsAnswer {
	#[serde(default, rename = "Answer")]
	answer: Vec<DnsRecord>,
}

#[derive(Debug, Deserialize)]
struct DnsRecord {
	#[serde(rename = "type")]
	r#type: u16,
	data: SmolStr,
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// Pete's did document as the PLC directory answered it.
	#[beet_core::test]
	fn reads_a_did_document() {
		let document = json_ext::from_str::<DidDocument>(
			r##"{"@context":["https://www.w3.org/ns/did/v1"],"id":"did:plc:xfhml5eyathkdgloyiresv4d","alsoKnownAs":["at://beetlover.beet.org"],"verificationMethod":[],"service":[{"id":"#atproto_pds","type":"AtprotoPersonalDataServer","serviceEndpoint":"https://cordyceps.us-west.host.bsky.network"}]}"##,
		)
		.unwrap();
		document
			.pds_endpoint()
			.unwrap()
			.xpect_eq("https://cordyceps.us-west.host.bsky.network");
		document.handle().xpect_eq(Some("beetlover.beet.org"));
	}

	/// A document from before multikeys names its keys' curves in their types
	/// and holds the bare points, the same keys either way.
	#[beet_core::test]
	fn reads_keys_from_before_multikeys() {
		let method = |id: &str, r#type: &str, key: &str| VerificationMethod {
			id: id.into(),
			r#type: r#type.into(),
			controller: default(),
			public_key_multibase: key.into(),
		};
		let old = "EcdsaSecp256r1VerificationKey2019";
		let document = DidDocument {
			id: Did::parse("did:plc:alp5fupg2ayndmljo3xrfxav").unwrap(),
			also_known_as: Vec::new(),
			verification_method: vec![
				method("#atproto", old, "zRSmwTYgYZfchTtdD5488hasBMzsp1aur5qzumyHrJi5oLgKUacDZQYMVtHWPtGNTgPU7BnDpdDLSjBm2zGF66yVs"),
				method("#atproto_kem", old, "zS3kyTS3ugeJF28UNnwqJrNFG7CfhPniQwi9ha8x9GTWdT8kChaNviFbEoCZKQWGT29RJmRNrktMdE6XUdA2boCqG"),
			],
			service: Vec::new(),
		};
		document.signing_key().unwrap().xpect_eq(
			AccountKey::parse("did:key:zDnaedoMaZubAhSHvcMWwKrCQ4XAimw58eAFWrp9v2GJm5Sao").unwrap(),
		);
		document.kem_key().unwrap().xpect_eq(
			DidKey::parse("did:key:zDnaey4SHiUhS7FA3BqSx7dZ71yfPnaJPuSDWMkfgqagUNV1q").unwrap(),
		);
		let k256 = "zRPGg5mtVANez96SLkcvKatw1fSwM6XmeMejN9E1pXqUoYxoqefiF6BSjRVaCchY54Dq2yWaKzBsy6KFiYoSvkBNQ";
		method("#atproto", "EcdsaSecp256k1VerificationKey2019", k256)
			.key()
			.unwrap()
			.alg()
			.xpect_eq("ES256K");
		// the other curve holds no such point
		method("#atproto", old, k256).key().unwrap_err();
	}
}
