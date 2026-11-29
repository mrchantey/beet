//! How a space's repo host authenticates what it answers one syncer: a
//! shared secret per request, and a MAC keyed by it.
use crate::prelude::*;
use beet_core::prelude::*;
use hmac::KeyInit;
use hmac::Mac;
use p256::SecretKey;

/// The shared secret a syncer and a repo host derive per request (proposal
/// 0016, "Shared secret"): HPKE's secret export (RFC 9180 §6.2) in base
/// mode, `DHKEM(P-256, HKDF-SHA256)`, `HKDF-SHA256`, export only AEAD,
/// `info = "atproto-mac"` and an empty exporter context, 32 bytes. Composed
/// from `p256`'s ECDH and `hkdf` as the proposal's appendix spells it, so
/// no HPKE crate is needed.
///
/// The syncer [`encapsulate`](Self::encapsulate)s to the author's
/// `#atproto_kem` key with a fresh ephemeral key per request, retries and
/// pages included, and sends the ephemeral public key as its key share; the
/// repo host [`decapsulate`](Self::decapsulate)s it with the KEM key's
/// private half.
pub struct SpaceKem;

impl SpaceKem {
	/// The label tying the secret to the protocol.
	const INFO: &'static [u8] = b"atproto-mac";
	/// `KEM` and DHKEM(P-256, HKDF-SHA256)'s id.
	const KEM_ID: &'static [u8] = b"KEM\x00\x10";
	/// `HPKE`, the KEM, HKDF-SHA256 and the export only AEAD's ids.
	const SUITE_ID: &'static [u8] = b"HPKE\x00\x10\x00\x01\xff\xff";

	/// The syncer's side: a fresh key share and the secret it derives
	/// against `author`'s KEM key.
	pub fn encapsulate(author: &DidKey) -> Result<(DidKey, [u8; 32])> {
		let ephemeral = Self::generate()?;
		let share = DidKey::new(ephemeral.public_key());
		let dh = p256::ecdh::diffie_hellman(
			ephemeral.to_nonzero_scalar(),
			author.public_key().as_affine(),
		);
		let secret = Self::derive(
			dh.raw_secret_bytes(),
			&share.uncompressed(),
			&author.uncompressed(),
		);
		(share, secret).xok()
	}

	/// The repo host's side: the secret `share` derives against the KEM key
	/// whose private half is `author`.
	pub fn decapsulate(author: &SecretKey, share: &DidKey) -> [u8; 32] {
		let dh = p256::ecdh::diffie_hellman(
			author.to_nonzero_scalar(),
			share.public_key().as_affine(),
		);
		Self::derive(
			dh.raw_secret_bytes(),
			&share.uncompressed(),
			&DidKey::new(author.public_key()).uncompressed(),
		)
	}

	/// A fresh P-256 private key from [`SecureRandom`].
	pub fn generate() -> Result<SecretKey> {
		let mut random = SecureRandom::new()?;
		// a scalar out of range is astronomically rare: draw again
		loop {
			if let Ok(key) = SecretKey::from_slice(&random.bytes::<32>()) {
				return key.xok();
			}
		}
	}

	/// HPKE's SetupBase then an export with an empty context, from the ECDH
	/// result `dh`, the key share `enc` and the author's key, both
	/// uncompressed.
	fn derive(dh: &[u8], enc: &[u8], author: &[u8]) -> [u8; 32] {
		let eae_prk = Self::extract(Self::KEM_ID, b"", b"eae_prk", dh);
		let kem_secret = Self::expand(
			Self::KEM_ID,
			&eae_prk,
			b"shared_secret",
			&[enc, author].concat(),
		);
		let psk_id_hash =
			Self::extract(Self::SUITE_ID, b"", b"psk_id_hash", b"");
		let info_hash =
			Self::extract(Self::SUITE_ID, b"", b"info_hash", Self::INFO);
		let context = [&[0u8][..], &psk_id_hash, &info_hash].concat();
		let secret = Self::extract(Self::SUITE_ID, &kem_secret, b"secret", b"");
		let exporter = Self::expand(Self::SUITE_ID, &secret, b"exp", &context);
		Self::expand(Self::SUITE_ID, &exporter, b"sec", b"")
	}

	fn extract(id: &[u8], salt: &[u8], label: &[u8], ikm: &[u8]) -> Vec<u8> {
		let ikm = [b"HPKE-v1".as_slice(), id, label, ikm].concat();
		hkdf::Hkdf::<sha2::Sha256>::extract(Some(salt), &ikm)
			.0
			.to_vec()
	}

	fn expand(id: &[u8], prk: &[u8], label: &[u8], info: &[u8]) -> [u8; 32] {
		let info =
			[&32u16.to_be_bytes()[..], b"HPKE-v1", id, label, info].concat();
		let mut out = [0u8; 32];
		hkdf::Hkdf::<sha2::Sha256>::from_prk(prk)
			.unwrap_or_else(|_| unreachable!("an extracted prk is 32 bytes"))
			.expand(&info, &mut out)
			.unwrap_or_else(|_| unreachable!("HKDF expands to 32 bytes"));
		out
	}
}

/// The two MAC profiles a space's host answers: the commit on
/// `getLatestCommit`, `getRepo` and `listRepoOps`, a record on `getRecord`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MacProfile {
	/// `atproto-space-commit`, covering `Atproto-Space-Commit`.
	Commit,
	/// `atproto-space-record`, covering `Atproto-Space-Record`.
	Record,
}

impl MacProfile {
	/// The profile's tag, also the name of the header it covers.
	pub fn tag(&self) -> &'static str {
		match self {
			Self::Commit => "atproto-space-commit",
			Self::Record => "atproto-space-record",
		}
	}

	/// The one component a MAC covers: the profile's header, flagged `sf`.
	fn components(&self) -> Vec<(SfItem, SfParams)> {
		vec![(SfItem::String(self.tag().into()), vec![(
			"sf".into(),
			SfItem::Boolean(true),
		)])]
	}
}

/// A MAC asked for in `Accept-Signature`, as a host reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MacRequest {
	/// The label it was asked under, which the answer keeps.
	pub label: SmolStr,
	/// The syncer's key share.
	pub key_share: DidKey,
	/// The serialized signature parameters, `@signature-params`.
	pub signature_params: String,
}

/// The MAC a space's host answers a syncer with (proposal 0016, "Requesting
/// a MAC"): an RFC 9421 signature, `hmac-sha256` keyed by the
/// [`SpaceKem`] secret, over the profile's header as a structured field. A
/// MAC rather than a signature, so a leaked response proves nothing to a
/// third party.
///
/// The syncer asks with [`request`](Self::request) and checks the answer
/// with [`verify_commit`](Self::verify_commit) or
/// [`verify_record`](Self::verify_record); the host reads the ask with
/// [`parse_request`](Self::parse_request) and answers with
/// [`respond`](Self::respond).
pub struct SpaceMac;

impl SpaceMac {
	/// The label a syncer asks under.
	const LABEL: &'static str = "mac";
	/// The one algorithm a MAC takes.
	const ALG: &'static str = "hmac-sha256";
	/// The parameters a host fulfils.
	const PARAMS: [&'static str; 3] = ["keyid", "tag", "alg"];

	/// The `Accept-Signature` value asking for `profile` keyed by `share`,
	/// ie `mac=("atproto-space-commit";sf);keyid="did:key:…";tag="atproto-space-commit"`.
	pub fn request(profile: MacProfile, share: &DidKey) -> Result<String> {
		let mut field = SfDictionary::default();
		field.insert(Self::LABEL, Self::params(profile, share));
		field.serialize()
	}

	fn params(profile: MacProfile, share: &DidKey) -> SfMember {
		SfMember::InnerList(profile.components(), vec![
			("keyid".into(), SfItem::String(share.to_string().into())),
			("tag".into(), SfItem::String(profile.tag().into())),
		])
	}

	/// The MAC `field`, an `Accept-Signature` value, asks for under
	/// `profile`: `None` when none is tagged for it, an error when one is
	/// but the host cannot fulfil it.
	pub fn parse_request(
		field: &str,
		profile: MacProfile,
	) -> Result<Option<MacRequest>> {
		let requests = SfDictionary::parse(field)?;
		let tagged = HttpSignature::tagged(&requests, profile.tag());
		let (label, member) = match tagged.as_slice() {
			[] => return Ok(None),
			[one] => *one,
			_ => {
				bevybail!("more than one MAC asked for tag `{}`", profile.tag())
			}
		};
		let SfMember::InnerList(components, params) = member else {
			unreachable!("tagged answers inner lists alone");
		};
		if *components != profile.components() {
			bevybail!("a MAC covers exactly `{}`", profile.tag());
		}
		if let Some((name, _)) = params
			.iter()
			.find(|(name, _)| !Self::PARAMS.contains(&name.as_str()))
		{
			bevybail!("a MAC does not take the parameter `{name}`");
		}
		if member
			.param("alg")
			.is_some_and(|alg| alg.as_str() != Some(Self::ALG))
		{
			bevybail!("a MAC's algorithm is `{}`", Self::ALG);
		}
		let Some(key_share) = member.param("keyid").and_then(SfItem::as_str)
		else {
			bevybail!("a MAC request names its key share in `keyid`");
		};
		MacRequest {
			label: label.clone(),
			key_share: DidKey::parse(key_share)?,
			signature_params: member.serialize()?,
		}
		.xsome()
		.xok()
	}

	/// The `Atproto-Space-Commit` header describing `commit`.
	pub fn commit_header(commit: &SpaceCommit) -> Result<String> {
		let mut field = SfDictionary::default();
		field
			.insert(
				"ver",
				SfMember::Item(SfItem::Integer(commit.ver as i64), vec![]),
			)
			.insert(
				"repo",
				SfMember::Item(
					SfItem::String(commit.repo.as_str().into()),
					vec![],
				),
			)
			.insert(
				"space",
				SfMember::Item(
					SfItem::String(commit.space.to_string().into()),
					vec![],
				),
			)
			.insert(
				"rev",
				SfMember::Item(
					SfItem::String(commit.rev.to_string().into()),
					vec![],
				),
			)
			.insert(
				"data",
				SfMember::Item(SfItem::Bytes(commit.data.to_vec()), vec![]),
			);
		field.serialize()
	}

	/// The `Atproto-Space-Record` header naming the record at `uri` at `cid`.
	pub fn record_header(uri: &AtUri, cid: &Cid) -> Result<String> {
		let mut field = SfDictionary::default();
		field
			.insert(
				"uri",
				SfMember::Item(SfItem::String(uri.to_string().into()), vec![]),
			)
			.insert(
				"cid",
				SfMember::Item(SfItem::String(cid.as_str().into()), vec![]),
			);
		field.serialize()
	}

	/// The host's answer to `request`: the covered `header`, then the
	/// `Signature-Input` and `Signature` of a MAC over it keyed by `secret`,
	/// each as `(name, value)`.
	pub fn respond(
		profile: MacProfile,
		header: String,
		request: &MacRequest,
		secret: &[u8; 32],
	) -> Result<Vec<(&'static str, String)>> {
		let base = HttpSignature::base(
			&profile.components(),
			&[&header],
			&request.signature_params,
		)?;
		let mac = Self::mac(secret, &base);
		vec![
			(profile.tag(), header),
			(
				HttpSignature::INPUT,
				format!("{}={}", request.label, request.signature_params),
			),
			(
				HttpSignature::SIGNATURE,
				SfDictionary(vec![(
					request.label.clone(),
					SfMember::Item(SfItem::Bytes(mac.to_vec()), vec![]),
				)])
				.serialize()?,
			),
		]
		.xok()
	}

	/// Verify the MAC `headers` carry for `profile`, keyed by `secret` for
	/// the key share `share`, answering the covered header's fields. The
	/// header is re-serialized from its parsed form before it is hashed, as
	/// the `sf` flag requires. Every refusal is an [`InvalidSpaceMac`].
	pub fn verify(
		profile: MacProfile,
		share: &DidKey,
		secret: &[u8; 32],
		headers: &HeaderMap,
	) -> Result<SfDictionary> {
		Self::check(profile, share, secret, headers)
			.map_err(|err| InvalidSpaceMac::new(err.to_string()).into())
	}

	fn check(
		profile: MacProfile,
		share: &DidKey,
		secret: &[u8; 32],
		headers: &HeaderMap,
	) -> Result<SfDictionary> {
		let found = HttpSignature::find(
			headers,
			profile.tag(),
			&profile.components(),
			Self::ALG,
			Some(&share.to_string()),
		)?;
		let Some(header) = headers.first_raw(profile.tag()) else {
			bevybail!("the answer carries no `{}` header", profile.tag());
		};
		let fields = SfDictionary::parse(header)?;
		let base = HttpSignature::base(
			&profile.components(),
			&[&fields.serialize()?],
			&found.signature_params,
		)?;
		let mut mac = hmac::Hmac::<sha2::Sha256>::new_from_slice(secret)
			.unwrap_or_else(|_| unreachable!("hmac takes a key of any length"));
		mac.update(base.as_bytes());
		mac.verify_slice(&found.signature).map_err(|_| {
			bevyhow!("the `{}` MAC does not match", profile.tag())
		})?;
		fields.xok()
	}

	/// Verify a commit's MAC, and that the header it covers describes
	/// `commit`.
	pub fn verify_commit(
		commit: &SpaceCommit,
		share: &DidKey,
		secret: &[u8; 32],
		headers: &HeaderMap,
	) -> Result {
		let fields = Self::verify(MacProfile::Commit, share, secret, headers)?;
		let matches = fields.item("ver")
			== Some(&SfItem::Integer(commit.ver as i64))
			&& fields.item("repo").and_then(SfItem::as_str)
				== Some(commit.repo.as_str())
			&& fields.item("space").and_then(SfItem::as_str)
				== Some(commit.space.to_string().as_str())
			&& fields.item("rev").and_then(SfItem::as_str)
				== Some(commit.rev.to_string().as_str())
			&& fields.item("data")
				== Some(&SfItem::Bytes(commit.data.to_vec()));
		match matches {
			true => OK,
			false => Err(InvalidSpaceMac::new(
				"the commit is not the one its MAC covers",
			)
			.into()),
		}
	}

	/// Verify a record's MAC, and that the header it covers names `uri` at
	/// `cid`.
	pub fn verify_record(
		uri: &AtUri,
		cid: &Cid,
		share: &DidKey,
		secret: &[u8; 32],
		headers: &HeaderMap,
	) -> Result {
		let fields = Self::verify(MacProfile::Record, share, secret, headers)?;
		match fields.item("uri").and_then(SfItem::as_str)
			== Some(uri.to_string().as_str())
			&& fields.item("cid").and_then(SfItem::as_str) == Some(cid.as_str())
		{
			true => OK,
			false => Err(InvalidSpaceMac::new(
				"the record is not the one its MAC covers",
			)
			.into()),
		}
	}

	fn mac(secret: &[u8; 32], base: &str) -> [u8; 32] {
		let mut mac = hmac::Hmac::<sha2::Sha256>::new_from_slice(secret)
			.unwrap_or_else(|_| unreachable!("hmac takes a key of any length"));
		mac.update(base.as_bytes());
		mac.finalize().into_bytes().into()
	}
}

/// A MAC that did not verify, or covered something other than what was
/// answered: the protocol's `InvalidSpaceMac`, what a syncer answers by
/// refreshing the author's KEM key and asking once more. Recover it from a
/// [`BevyError`] with [`InvalidSpaceMac::of`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("InvalidSpaceMac: {0}")]
pub struct InvalidSpaceMac(pub String);

impl InvalidSpaceMac {
	/// The protocol's name for the error.
	pub const NAME: &'static str = "InvalidSpaceMac";

	/// The refusal `reason`.
	pub fn new(reason: impl Into<String>) -> Self { Self(reason.into()) }

	/// The refusal `err` carries, if it is one.
	pub fn of(err: &BevyError) -> Option<&Self> { err.downcast_ref::<Self>() }
}

#[cfg(test)]
mod test {
	use super::super::fixtures;
	use super::*;

	fn secret_of(name: &str) -> SecretKey {
		SecretKey::from_slice(&fixtures::unhex(
			fixtures::vectors()["keys"][name]["sk"].as_str().unwrap(),
		))
		.unwrap()
	}

	fn shared() -> [u8; 32] {
		fixtures::unhex(
			fixtures::vectors()["kem"]["sharedSecret"].as_str().unwrap(),
		)
		.try_into()
		.unwrap()
	}

	/// The reference shared secret, from the author's side, and both
	/// sides of a fresh encapsulation agree.
	#[beet_core::test]
	fn derives_the_reference_secret() {
		let author = secret_of("authorKem");
		let share = DidKey::new(secret_of("ephemeral").public_key());
		SpaceKem::decapsulate(&author, &share).xpect_eq(shared());
		share
			.to_string()
			.xpect_eq(fixtures::vectors()["kem"]["keyShare"].as_str().unwrap());
		let (share, secret) =
			SpaceKem::encapsulate(&DidKey::new(author.public_key())).unwrap();
		SpaceKem::decapsulate(&author, &share).xpect_eq(secret);
	}

	/// The reference implementation's own HPKE vector (`kem.test.ts`),
	/// computed with Go's `crypto/hpke` from the CFRG export only vector.
	#[beet_core::test]
	fn matches_the_cfrg_export() {
		let enc = fixtures::unhex(
			"04d804370b7e24b94749eb1dc8df6d4d4a5d75f9effad01739ebcad5c54a40d57aaa8b4190fc124dbde2e4f1e1d1b012a3bc4038157dc29b55533a932306d8d38d",
		);
		let author = SecretKey::from_slice(&fixtures::unhex(
			"62c3868357a464f8461d03aa0182c7cebcde841036aea7230ddc7339f1088346",
		))
		.unwrap();
		let share =
			DidKey::new(p256::PublicKey::from_sec1_bytes(&enc).unwrap());
		super::super::lthash::hex(&SpaceKem::decapsulate(&author, &share))
			.xpect_eq(
				"2060e0558d1b34c10086bc137f849bb79ba59fcdc30544418e35c9cd301f0d0d",
			);
	}

	fn headers(response: &Value) -> HeaderMap {
		let mut headers = HeaderMap::default();
		for (name, value) in response.as_map().unwrap() {
			headers.set_raw(name.as_str(), value.as_str().unwrap());
		}
		headers
	}

	/// Both profiles: the request, the answer and its verification match
	/// the reference byte for byte, and a tampered header is refused.
	#[beet_core::test]
	fn matches_the_reference_macs() {
		let vectors = fixtures::vectors();
		let share = DidKey::parse(vectors["kem"]["keyShare"].as_str().unwrap())
			.unwrap();
		for profile in [MacProfile::Commit, MacProfile::Record] {
			let name = match profile {
				MacProfile::Commit => "commit",
				MacProfile::Record => "record",
			};
			let vector = &vectors["mac"][name];
			let asked = SpaceMac::request(profile, &share).unwrap();
			asked.clone().xpect_eq(
				vector["acceptSignature"].as_str().unwrap().to_string(),
			);
			let request =
				SpaceMac::parse_request(&asked, profile).unwrap().unwrap();
			let header = vector["response"][profile.tag()]
				.as_str()
				.unwrap()
				.to_string();
			let answered =
				SpaceMac::respond(profile, header, &request, &shared())
					.unwrap();
			for (header, value) in &answered {
				value
					.as_str()
					.xpect_eq(vector["response"][*header].as_str().unwrap());
			}
			SpaceMac::verify(
				profile,
				&share,
				&shared(),
				&headers(&vector["response"]),
			)
			.unwrap();
			// tampered: another rev, another cid
			let mut tampered = vector["response"].clone();
			tampered
				.insert(
					profile.tag(),
					vector["response"][profile.tag()]
						.as_str()
						.unwrap()
						.replace("3mwcj3b6uak2f", "3mwcj3b6uak2g")
						.replace("bafyreihe", "bafyreihf"),
				)
				.unwrap();
			SpaceMac::verify(profile, &share, &shared(), &headers(&tampered))
				.unwrap_err()
				.to_string()
				.xpect_contains("InvalidSpaceMac");
		}
		// another tag is not this profile's
		SpaceMac::parse_request(
			vectors["mac"]["record"]["acceptSignature"]
				.as_str()
				.unwrap(),
			MacProfile::Commit,
		)
		.unwrap()
		.xpect_none();
	}

	/// The reference commit's MAC covers it, and no other.
	#[beet_core::test]
	fn verifies_the_reference_commit() {
		let vectors = fixtures::vectors();
		let share = DidKey::parse(vectors["kem"]["keyShare"].as_str().unwrap())
			.unwrap();
		let mut commit = vectors["repo"]["commit"].clone();
		commit
			.insert(
				"data",
				Value::Bytes(fixtures::unhex(commit["data"].as_str().unwrap())),
			)
			.unwrap();
		let mut commit = SpaceCommit::from_value(&commit).unwrap();
		let headers = headers(&vectors["mac"]["commit"]["response"]);
		SpaceMac::commit_header(&commit).unwrap().xpect_eq(
			vectors["mac"]["commit"]["response"]["atproto-space-commit"]
				.as_str()
				.unwrap()
				.to_string(),
		);
		SpaceMac::verify_commit(&commit, &share, &shared(), &headers).unwrap();
		commit.data[0] ^= 1;
		SpaceMac::verify_commit(&commit, &share, &shared(), &headers)
			.unwrap_err();
		let uri =
			AtUri::parse(vectors["mac"]["record"]["uri"].as_str().unwrap())
				.unwrap();
		let cid = Cid::parse(vectors["mac"]["record"]["cid"].as_str().unwrap())
			.unwrap();
		SpaceMac::verify_record(
			&uri,
			&cid,
			&share,
			&shared(),
			&self::headers(&vectors["mac"]["record"]["response"]),
		)
		.unwrap();
	}
}
