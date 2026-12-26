//! [`OwnKey`]: the key a person holds over their own did.
use crate::prelude::*;
use beet_core::prelude::*;

/// A key of a person's own, first in their did's list, so what it signs
/// stands over anything their host does: with it they leave a host that is
/// gone, and for three days undo what any later key did.
///
/// Written as the text they were given to keep, `z42t…`, a multikey any
/// tool of the network reads. Whoever holds it is them, so it is asked for
/// on their own machine alone and never sent to a host.
#[derive(Clone, PartialEq)]
pub struct OwnKey(Es256Key);

impl core::fmt::Debug for OwnKey {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.debug_tuple("OwnKey").field(&self.did_key()).finish()
	}
}

impl OwnKey {
	/// The `p256-priv` multicodec as its varint.
	const P256_PRIV: [u8; 2] = [0x86, 0x26];
	/// How long a later key's operation may be undone.
	pub const UNDO: Duration = Duration::from_hours(72);

	/// A new one.
	pub fn generate() -> Result<Self> { Self(Es256Key::generate()?).xok() }

	/// The key whose text is `text`.
	pub fn parse(text: &str) -> Result<Self> {
		let refuse = || {
			bevyhow!(
				"that is no key: one is the text beginning `z42t` you kept \
				 when it was made"
			)
		};
		let bytes = DidKey::base58_decode(
			text.trim().strip_prefix('z').ok_or_else(refuse)?,
		)
		.map_err(|_| refuse())?;
		let secret = bytes.strip_prefix(&Self::P256_PRIV).ok_or_else(refuse)?;
		Es256Key::from_secret(&Es256Key::encode(secret))
			.map_err(|_| refuse())?
			.xmap(Self)
			.xok()
	}

	/// The text to keep, as secret as everything the account is.
	pub fn expose(&self) -> Result<String> {
		let mut bytes = Self::P256_PRIV.to_vec();
		bytes.extend(Es256Key::decode(&self.0.secret())?);
		format!("z{}", DidKey::base58_encode(&bytes)).xok()
	}

	/// Its public half, which a did's list names.
	pub fn did_key(&self) -> DidKey { DidKey::of(&self.0) }

	/// What signs a did's operations with it.
	pub fn signer(&self) -> PlcSigner { PlcSigner::new(self.0.clone()) }

	/// Put this key first in the did's list of the account `host` signs in
	/// to, whoever wrote that host, for the `code` it gave the person.
	pub async fn add_to(&self, host: &XrpcPds, code: &str) -> Result {
		let did = PdsProvider::did(host);
		let own = SmolStr::from(self.did_key().to_string());
		let held = PlcDirectory::new(&host.resolver().plc_directory)
			.latest(did)
			.await?
			.ok_or_else(|| {
				bevyhow!("the directory of dids knows nothing of {did}")
			})?
			.rotation_keys;
		let keys = core::iter::once(own.clone())
			.chain(held.into_iter().filter(|key| *key != own))
			.collect::<Vec<_>>();
		let signed = AccountMove::sign_change(
			host,
			&value!({
				"token": code,
				"rotationKeys": (Value::from_serde(&keys)?),
			}),
		)
		.await?;
		AccountMove::submit_change(host, &signed).await
	}

	/// Make `did` say again what it did as of `cid`, or before its last
	/// change where none is named, whatever was signed since by a key after
	/// this one. Answers the operation it is back at.
	///
	/// ## Errors
	/// Errors where the did does not name this key, where a key before it
	/// signed what is undone, or once it is more than three days old.
	pub async fn undo(
		&self,
		directory: &PlcDirectory,
		did: &Did,
		cid: Option<&Cid>,
	) -> Result<PlcEntry> {
		let standing = directory
			.log(did)
			.await?
			.into_iter()
			.filter(|entry| !entry.nullified)
			.collect::<Vec<_>>();
		let index = match cid {
			Some(cid) => standing.iter().position(|entry| &entry.cid == cid),
			None => standing.len().checked_sub(2),
		}
		.filter(|index| index + 1 < standing.len())
		.ok_or_else(|| {
			bevyhow!("{did} has no such change to go back before")
		})?;
		let (back, undone) = (&standing[index], &standing[index + 1]);
		let keys = &back.operation()?.rotation_keys;
		let own = keys
			.iter()
			.position(|key| *key == self.did_key().to_string())
			.ok_or_else(|| {
				bevyhow!("{did} did not name this key before that change")
			})?;
		// whatever it is, ie the end of the did
		if undone.signer(keys)? <= own {
			bevybail!(
				"that change to {did} was signed by this key or one before \
				 it, so is changed again rather than undone"
			);
		}
		if undone.created + Self::UNDO <= Timestamp::now() {
			bevybail!(
				"that change to {did} was made at {}, more than three days \
				 ago, so stands",
				undone.created.format_iso8601_mins()
			);
		}
		let next = back
			.operation()?
			.after(&back.operation()?)?
			.sign(&self.signer())
			.await?;
		directory.submit(did, &next).await?;
		back.clone().xok()
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// The text is the multikey `goat key generate --type P-256` prints, whose
	/// codec fixes its first characters whatever the key.
	#[beet_core::test]
	fn reads_back() {
		let key = OwnKey::generate().unwrap();
		let text = key.expose().unwrap();
		text.as_str().xref().xpect_starts_with("z42");
		OwnKey::parse(&format!(" {text}\n")).unwrap().xpect_eq(key);
		OwnKey::parse("correct horse").unwrap_err();
		// a public half is no key to sign with
		OwnKey::parse(&OwnKey::generate().unwrap().did_key().multibase())
			.unwrap_err();
	}
}
