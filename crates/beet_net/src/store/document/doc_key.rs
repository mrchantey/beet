//! [`DocKey`]: a document's path as the key of its row.
use crate::prelude::*;
use beet_core::prelude::*;

/// A document's path as a key every table store takes, an rkey: each `/` a
/// `:`, and each byte an rkey may not hold, `:` and `~` among them, `~` and
/// its two hex digits, lowercase since a capital is escaped again in a file's
/// name. So a folder's documents stand together, in the order
/// of their names, and a path reads back exactly.
pub(crate) struct DocKey;

impl DocKey {
	pub const SEPARATOR: char = TableKey::FOLDER;
	const PAST_SEPARATOR: char = TableKey::PAST_FOLDER;
	const ESCAPE: char = '~';

	/// The key of the document at `path`.
	///
	/// ## Errors
	/// Errors where it is longer than a key may be.
	pub fn of(path: &FwdPath) -> Result<TableKey> {
		Rkey::parse(&Self::encode(path))
			.map_err(|err| bevyhow!("no document is kept at `{path}`: {err}"))?
			.xmap(TableKey::from)
			.xok()
	}

	/// Where the document at `path` stands among others, its key whatever
	/// its length.
	pub fn order(path: &FwdPath) -> TableKey { Self::encode(path).into() }

	fn encode(path: &FwdPath) -> String {
		let mut key = String::with_capacity(path.as_str().len());
		for byte in path.as_str().bytes() {
			match byte {
				b'/' => key.push(Self::SEPARATOR),
				b'.' | b'_' | b'-' => key.push(byte as char),
				byte if byte.is_ascii_alphanumeric() => key.push(byte as char),
				byte => key.push_str(&format!("{}{byte:02x}", Self::ESCAPE)),
			}
		}
		key
	}

	/// The path `key` names.
	///
	/// ## Errors
	/// Errors where it is no document's key.
	pub fn path(key: &TableKey) -> Result<FwdPath> {
		let refusal = || bevyhow!("`{key}` is no document's key");
		let mut bytes = Vec::with_capacity(key.len());
		let mut rest = key.bytes();
		while let Some(byte) = rest.next() {
			match byte as char {
				Self::SEPARATOR => bytes.push(b'/'),
				Self::ESCAPE => {
					let digits = [
						rest.next().ok_or_else(refusal)?,
						rest.next().ok_or_else(refusal)?,
					];
					bytes.push(u8::from_str_radix(
						core::str::from_utf8(&digits)?,
						16,
					)?);
				}
				_ => bytes.push(byte),
			}
		}
		FwdPath::new(core::str::from_utf8(&bytes)?)
	}

	/// The partition the folder `name` is.
	pub fn partition(name: &str) -> Result<PartitionId> {
		PartitionId::parse(&Self::encode(&FwdPath::new(name)?))
	}

	/// The lowest key beneath `folder` and the first past it, `None` for the
	/// root, which every key is beneath.
	pub fn beneath(folder: &FwdPath) -> Option<(TableKey, TableKey)> {
		if folder.is_empty() {
			return None;
		}
		let key = Self::encode(folder);
		Some((
			format!("{key}{}", Self::SEPARATOR).into(),
			format!("{key}{}", Self::PAST_SEPARATOR).into(),
		))
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// Every path reads back from its key, and a folder's stand together.
	#[beet_core::test]
	fn keys_read_back() {
		for path in [
			"index",
			"chat/posts/3lf2kq7abcd2x",
			"notes/My plan, v2.md",
			"a:b/c~d",
			"naïve/日本.md",
		] {
			let path = FwdPath::new(path).unwrap();
			let key = DocKey::of(&path).unwrap();
			DocKey::path(&key).unwrap().xpect_eq(path);
		}
		let (start, end) = DocKey::beneath(&fwd_path!("chat")).unwrap();
		let is_beneath = |path: &str| {
			let key = DocKey::of(&FwdPath::new(path).unwrap()).unwrap();
			key >= start && key < end
		};
		is_beneath("chat/index").xpect_true();
		is_beneath("chat/posts/3lf").xpect_true();
		is_beneath("chat.md").xpect_false();
		is_beneath("chat-2/index").xpect_false();
		is_beneath("chatter/index").xpect_false();
	}
}
