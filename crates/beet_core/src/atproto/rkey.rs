use crate::prelude::*;

/// A record key: 1 to 512 characters of `A-Za-z0-9._:~-`, never `.` or `..`,
/// so never a slash, and a path segment wherever a repo is laid out as files.
///
/// ```
/// # use beet_core::prelude::*;
/// Rkey::parse("3mw72aaeuj22n").unwrap();
/// Rkey::parse("self").unwrap();
/// Rkey::parse("a/b").unwrap_err();
/// ```
#[derive(
	Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Reflect, StringPrimitive,
)]
#[cfg_attr(feature = "serde", derive(Serialize, Deserialize))]
#[cfg_attr(feature = "serde", serde(try_from = "SmolStr", into = "SmolStr"))]
#[cfg_attr(feature = "serde", reflect(Serialize, Deserialize))]
#[reflect(@ValueSchema::string_format(StringFormat::RecordKey))]
pub struct Rkey(SmolStr);

impl Rkey {
	/// The longest rkey the protocol allows.
	pub const MAX_LEN: usize = 512;

	/// The key of a one-per-repo record, ie a profile.
	pub const SELF: Self = rkey!("self");

	/// Parse an rkey, refusing any character a repo path could not hold.
	///
	/// # Errors
	/// Errors as [`check`](Self::check) refuses, naming the
	/// [`nearest`](Self::nearest) legal spelling where there is one.
	pub fn parse(text: &str) -> Result<Self> {
		match (Self::check(text), Self::nearest(text)) {
			(Ok(()), _) => Self(SmolStr::new(text)).xok(),
			(Err(reason), Some(nearest)) => {
				bevybail!("rkey `{text}` {reason}: `{nearest}` is legal")
			}
			(Err(reason), None) => bevybail!("rkey `{text}` {reason}"),
		}
	}

	/// The legal key nearest `text`, a name as its user typed it: each run of
	/// characters outside `A-Za-z0-9._:~-` one `-`, cut to
	/// [`MAX_LEN`](Self::MAX_LEN), `None` where nothing legal is left.
	///
	/// ```
	/// # use beet_core::prelude::*;
	/// Rkey::nearest("My logo, v2!").unwrap().as_str().xpect_eq("My-logo-v2-");
	/// Rkey::nearest("..").xpect_none();
	/// ```
	pub fn nearest(text: &str) -> Option<Self> {
		let mut key = String::with_capacity(text.len());
		for char in text.trim().chars() {
			match char.is_ascii_alphanumeric()
				|| matches!(char, '.' | '_' | ':' | '~' | '-')
			{
				true => key.push(char),
				false if !key.ends_with('-') => key.push('-'),
				false => {}
			}
		}
		key.truncate(Self::MAX_LEN);
		match Self::check(&key) {
			Ok(()) => Self(key.into()).xsome(),
			Err(_) => None,
		}
	}

	/// The rule an rkey keeps, the one [`parse`](Self::parse) and [`rkey!`]
	/// check, else which part `text` breaks.
	pub const fn check(text: &str) -> Result<(), &'static str> {
		let bytes = text.as_bytes();
		if bytes.is_empty() || bytes.len() > Self::MAX_LEN {
			return Err("must be 1 to 512 characters");
		}
		if matches!(bytes, [b'.'] | [b'.', b'.']) {
			return Err("is a relative path segment");
		}
		let mut index = 0;
		while index < bytes.len() {
			let byte = bytes[index];
			if !(byte.is_ascii_alphanumeric()
				|| matches!(byte, b'.' | b'_' | b':' | b'~' | b'-'))
			{
				return Err("holds a character outside `A-Za-z0-9._:~-`");
			}
			index += 1;
		}
		Ok(())
	}

	/// The length of a [`digest`](Self::digest), twice a [`Tid`]'s so the two
	/// kinds of key never look alike.
	pub const DIGEST_LEN: usize = 26;

	/// The key of a record keyed by what it targets: the first 26 characters
	/// of the base32-sortable sha-256 of `text`, 130 bits, so any device
	/// computes the same key for the same target and a target of any length
	/// fits the charset. The target itself is carried in the record's body,
	/// where a read checks it, since two targets on one key are refused rather
	/// than silent.
	///
	/// ```
	/// # use beet_core::prelude::*;
	/// let key = Rkey::digest("routes/index.md#0/org.beet.core#value");
	/// key.as_str().len().xpect_eq(Rkey::DIGEST_LEN);
	/// key.xpect_eq(Rkey::digest("routes/index.md#0/org.beet.core#value"));
	/// ```
	pub fn digest(text: &str) -> Self {
		use sha2::Digest;
		let digest = sha2::Sha256::digest(text.as_bytes());
		// five bits at a time, most significant first, as a TID is written
		let mut key = String::with_capacity(Self::DIGEST_LEN);
		let mut bits = 0u32;
		let mut held = 0u32;
		for byte in digest.iter() {
			bits = (bits << 8) | u32::from(*byte);
			held += 8;
			while held >= 5 && key.len() < Self::DIGEST_LEN {
				held -= 5;
				key.push(Tid::ALPHABET[((bits >> held) & 31) as usize] as char);
			}
		}
		Self(key.into())
	}

	/// An rkey from text [`check`](Self::check) passed, see [`rkey!`].
	#[doc(hidden)]
	pub const fn from_canonical(text: &'static str) -> Self {
		Self(SmolStr::new_static(text))
	}
}

/// An [`Rkey`] known at compile time, its text a literal or a `&'static str`
/// constant checked as it compiles.
///
/// ```
/// # use beet_core::prelude::*;
/// const PROFILE: Rkey = rkey!("self");
/// PROFILE.as_str().xpect_eq("self");
/// ```
///
/// ```compile_fail
/// # use beet_core::prelude::*;
/// rkey!("a/b");
/// ```
#[macro_export]
macro_rules! rkey {
	($text:expr) => {{
		const _: () = if let ::core::result::Result::Err(reason) =
			$crate::prelude::Rkey::check($text)
		{
			::core::panic!("{}", reason)
		};
		$crate::prelude::Rkey::from_canonical($text)
	}};
}

impl From<&Cid> for Rkey {
	/// The key of a record named by its content.
	fn from(cid: &Cid) -> Self { Self(SmolStr::new(cid.as_str())) }
}

impl From<Tid> for Rkey {
	fn from(tid: Tid) -> Self { Self(SmolStr::new(tid.to_string())) }
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	#[crate::test]
	fn rejects_malformed() {
		Rkey::parse("").unwrap_err();
		Rkey::parse(".").unwrap_err();
		Rkey::parse("..").unwrap_err();
		Rkey::parse("a b")
			.unwrap_err()
			.to_string()
			.xpect_contains("outside `A-Za-z0-9._:~-`");
		Rkey::parse(&"a".repeat(513)).unwrap_err();
		Rkey::parse("nsid:app.bsky.feed.post~1").unwrap();
	}

	/// A digest is a legal key in the TID alphabet, stable for its text and
	/// apart for another's.
	#[crate::test]
	fn digests_a_target() {
		let target = "routes/index.md#0/Instance.0>0/org.beet.core#value";
		let key = Rkey::digest(target);
		Rkey::parse(key.as_str()).unwrap().xpect_eq(key.clone());
		key.as_str()
			.bytes()
			.all(|byte| Tid::ALPHABET.contains(&byte))
			.xpect_true();
		key.clone().xpect_eq(Rkey::digest(target));
		(key == Rkey::digest(
			"routes/index.md#0/Instance.1>0/org.beet.core#value",
		))
		.xpect_false();
		// long targets fit, the key never grows
		Rkey::digest(&"0/".repeat(400))
			.as_str()
			.len()
			.xpect_eq(Rkey::DIGEST_LEN);
	}
}
