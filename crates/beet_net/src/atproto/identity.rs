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
#[derive(Debug, Clone, PartialEq, Eq, Resource, Serialize, Deserialize)]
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
	///
	/// ## Errors
	/// Errors where it does not answer, with a [`ProviderLack`] where its host
	/// answers no page, ie a `did:web`'s own.
	pub async fn resolve(&self, did: &Did) -> Result<DidDocument> {
		let url = match did.method() {
			DidMethod::Plc => format!("{}/{did}", self.plc_directory),
			DidMethod::Web => {
				let host = did.web_host().unwrap_or_default();
				let outbound = Outbound::of(&self.plc_directory);
				let url = format!(
					"{}://{host}/.well-known/did.json",
					outbound.scheme(&host)
				);
				// whoever named the did chose where this asks
				outbound.check(&Url::parse(&url)?)?;
				url
			}
		};
		let request = Request::get(url.as_str()).with_bounds(Outbound::NAMED);
		let response = ProviderLack::send(Outbound::bounded(request)).await?;
		let document = Outbound::answered(&url, response)
			.await
			.map_err(|err| bevyhow!("resolving {did}: {err}"))?
			.xmap(|answer| {
				MediaType::Json.deserialize::<DidDocument>(&answer)
			})?;
		if document.id != *did {
			bevybail!(
				"resolving {did} answered the document of {}",
				document.id
			);
		}
		if let Ok(pds) = document.pds_endpoint() {
			OutboundHosts::allow_resolved(did, &pds);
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

	/// The service it names `#fragment`, whether or not its id is spelled with
	/// the did or the `#` before it.
	pub fn service_named(&self, fragment: &str) -> Option<&DidService> {
		self.service
			.iter()
			.find(|service| service.id.rsplit('#').next() == Some(fragment))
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

	/// Refuse a `handle` that resolves to this account though the account
	/// claims another, or none: either alone may be anybody's word, so a name
	/// is an account's only where both agree.
	pub fn check_handle(&self, handle: &str) -> Result {
		match self.handle() {
			Some(claimed) if claimed.eq_ignore_ascii_case(handle) => OK,
			claimed => bevybail!(
				"@{handle} points at {}, which goes by {}",
				self.id,
				claimed
					.map(|claimed| format!("@{claimed}"))
					.unwrap_or_else(|| "no handle".into())
			),
		}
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
	/// handle's `https://<handle>/.well-known/atproto-did`.
	Direct {
		/// A DNS-over-HTTPS endpoint answering `application/dns-json`.
		doh: SmolStr,
	},
	/// The walk a browser can make, every host it asks found from the handle
	/// itself: [`Direct`](Self::Direct)'s two, then, since a page reads the
	/// `/.well-known` of no host that does not allow it, the provider that
	/// lent the handle, whose `resolveHandle` answers any page. A provider
	/// lends the names beneath its own, so it is at the handle or at its
	/// parent, `pds.example` for `alice.pds.example`.
	Browser {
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

/// The [`Browser`](HandleResolver::Browser) walk in one, else the
/// [`Direct`](HandleResolver::Direct).
impl Default for HandleResolver {
	fn default() -> Self {
		let doh = SmolStr::new_static(DohResolver::CLOUDFLARE);
		cfg_if! {
			if #[cfg(all(target_arch = "wasm32", feature = "std"))] {
				if js_runtime::environment().is_browser() {
					return Self::Browser { doh };
				}
			}
		}
		Self::Direct { doh }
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
		let handle = Self::normal(handle)?;
		match self {
			Self::Service { host } => Self::ask(host, &handle).await,
			Self::Browser { doh } => Self::walk(doh, &handle).await,
			Self::Direct { doh } => match Self::record(doh, &handle).await? {
				Some(did) => did.xok(),
				None => Self::well_known(&handle, Outbound::of(doh)).await,
			},
		}
	}

	/// The did `account` is, a handle or a did as a person types it, ie pasted
	/// from a profile, and the handle where it is one.
	///
	/// ## Errors
	/// Errors where it is a handle resolving to nothing.
	pub async fn account(
		&self,
		account: &str,
	) -> Result<(Did, Option<SmolStr>)> {
		let account = account.trim().trim_start_matches('@');
		if account.starts_with(Did::PREFIX) {
			return (Did::parse(account)?, None).xok();
		}
		let handle = Self::normal(account)?;
		// each place the handle itself names
		let lenders = Self::lenders(&handle)
			.into_iter()
			.map(|host| format!("https://{host}"))
			.collect::<Vec<_>>();
		OutboundHosts::allow_found(lenders.iter().map(String::as_str));
		(self.resolve(&handle).await?, Some(handle)).xok()
	}

	/// See [`HandleResolver::Browser`].
	///
	/// ## Errors
	/// Errors naming each place asked and what it answered, and the way in
	/// that needs none of them.
	async fn walk(doh: &SmolStr, handle: &str) -> Result<Did> {
		let mut refusals = Vec::new();
		match Self::record(doh, handle).await {
			Ok(Some(did)) => return Ok(did),
			Ok(None) => {
				refusals.push(format!("`_atproto.{handle}` holds no record"));
			}
			Err(err) => refusals.push(Self::said(&err)),
		}
		match Self::well_known(handle, Outbound::of(doh)).await {
			Ok(did) => return Ok(did),
			Err(err) => refusals.push(Self::said(&err)),
		}
		for host in Self::lenders(handle) {
			match Self::ask(&format!("https://{host}"), handle).await {
				Ok(did) => return Ok(did),
				Err(err) => refusals.push(Self::said(&err)),
			}
		}
		bevybail!(
			"no account was found by the name @{handle}, so check how it is \
			 spelled. Where it is right, its host may not let a \
			 page read `/.well-known/atproto-did`, which an \
			 `_atproto.{handle}` TXT record needs no leave for. The account's \
			 did signs in without its handle. Asked: {}",
			refusals.join("; ")
		)
	}

	/// What `err` says, its first line: a browser's holds the stack it was
	/// thrown from.
	fn said(err: &BevyError) -> String {
		let text = err.to_string();
		text.lines()
			.next()
			.unwrap_or_default()
			.trim_start_matches("JsValue(")
			.to_string()
	}

	/// The hosts a provider that lent `handle` may be at: the handle's own,
	/// which a provider's wildcard answers, and the name it is beneath, never
	/// a top level domain.
	pub(super) fn lenders(handle: &str) -> Vec<&str> {
		core::iter::once(handle)
			.chain(
				handle
					.split_once('.')
					.map(|(_, parent)| parent)
					.filter(|parent| parent.contains('.')),
			)
			.collect()
	}

	/// The did the handle's TXT record names, `None` where it has none.
	async fn record(doh: &SmolStr, handle: &str) -> Result<Option<Did>> {
		DohResolver::new(doh.clone())
			.did_record(&format!("_atproto.{handle}"))
			.await
	}

	/// The did the service at `host` resolves the handle to.
	async fn ask(host: &str, handle: &str) -> Result<Did> {
		Request::get(format!("{host}/xrpc/com.atproto.identity.resolveHandle"))
			.with_param("handle", handle)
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
			.xok()
	}

	/// `handle` as every resolver spells it, lowercase and with no `@`.
	///
	/// ## Errors
	/// Errors where it is no handle, ie an address.
	pub fn normal(handle: &str) -> Result<SmolStr> {
		let handle = handle.trim_start_matches('@').to_ascii_lowercase();
		let labels = handle.split('.').collect::<Vec<_>>();
		let valid = handle.len() <= 253
			&& labels.len() > 1
			&& labels.iter().all(|label| {
				(1..=63).contains(&label.len())
					&& !label.starts_with('-')
					&& !label.ends_with('-')
					&& label.bytes().all(|byte| {
						byte.is_ascii_alphanumeric() || byte == b'-'
					})
			}) && labels.last().is_some_and(|label| {
			label.starts_with(|char: char| char.is_ascii_alphabetic())
		});
		match valid {
			true => SmolStr::from(handle).xok(),
			false => Err(PdsRefusal::new(
				"InvalidHandle",
				format!(
					"`{handle}` is no handle, which is a whole name with a \
					 dot in it, ie `ada.example.com`"
				),
			)
			.into()),
		}
	}

	/// The did the handle's own host serves.
	async fn well_known(handle: &str, outbound: Outbound) -> Result<Did> {
		let body = outbound
			.follow(&format!("https://{handle}/.well-known/atproto-did"))
			.await
			.map_err(|err| {
				bevyhow!(
					"@{handle} does not resolve: no `_atproto.{handle}` TXT \
					 record and no `/.well-known/atproto-did`: {err}"
				)
			})?;
		Did::parse(String::from_utf8_lossy(&body).trim()).map_err(|err| {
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
			.xmap(Outbound::bounded)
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

	/// A mistyped name is told as something to put right, never as the stack
	/// of the browser's failed call.
	#[beet_core::test]
	fn says_what_to_put_right() {
		HandleResolver::normal("ines")
			.unwrap_err()
			.to_string()
			.xpect_contains("a whole name with a dot in it");
		HandleResolver::said(&bevyhow!(
			"JsValue(TypeError: Failed to fetch\n    at main.wasm:1)"
		))
		.xpect_eq("TypeError: Failed to fetch");
	}

	/// A lent handle is asked of the handle's own host and the name it is
	/// beneath, never of a whole top level domain.
	#[beet_core::test]
	fn finds_a_lender_from_a_handle() {
		HandleResolver::lenders("alice.pds.example")
			.xpect_eq(vec!["alice.pds.example", "pds.example"]);
		HandleResolver::lenders("alice.example")
			.xpect_eq(vec!["alice.example"]);
	}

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
		document.check_handle("Beetlover.beet.org").unwrap();
		document
			.check_handle("another.beet.org")
			.unwrap_err()
			.to_string()
			.xpect_contains("goes by @beetlover.beet.org");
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
				method(
					"#atproto",
					old,
					"zRSmwTYgYZfchTtdD5488hasBMzsp1aur5qzumyHrJi5oLgKUacDZQYMVtHWPtGNTgPU7BnDpdDLSjBm2zGF66yVs",
				),
				method(
					"#atproto_kem",
					old,
					"zS3kyTS3ugeJF28UNnwqJrNFG7CfhPniQwi9ha8x9GTWdT8kChaNviFbEoCZKQWGT29RJmRNrktMdE6XUdA2boCqG",
				),
			],
			service: Vec::new(),
		};
		document.signing_key().unwrap().xpect_eq(
			AccountKey::parse(
				"did:key:zDnaedoMaZubAhSHvcMWwKrCQ4XAimw58eAFWrp9v2GJm5Sao",
			)
			.unwrap(),
		);
		document.kem_key().unwrap().xpect_eq(
			DidKey::parse(
				"did:key:zDnaey4SHiUhS7FA3BqSx7dZ71yfPnaJPuSDWMkfgqagUNV1q",
			)
			.unwrap(),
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
