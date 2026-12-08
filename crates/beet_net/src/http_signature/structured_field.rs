//! The sliver of RFC 9651's structured fields HTTP message signatures
//! speak.
use base64::Engine;
use beet_core::prelude::*;

/// A bare item (RFC 9651 §3.3), the kinds the signature profiles use: an
/// integer, a string, a token, a byte sequence and a boolean. A decimal, a
/// date and a display string are refused when parsed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SfItem {
	/// An integer, at most fifteen digits.
	Integer(i64),
	/// A string of printable ASCII, written in double quotes.
	String(SmolStr),
	/// A token, written bare.
	Token(SmolStr),
	/// A byte sequence, written `:<base64>:`.
	Bytes(Vec<u8>),
	/// A boolean, written `?1` or `?0`.
	Boolean(bool),
}

/// An item's or an inner list's parameters, in order.
pub type SfParams = Vec<(SmolStr, SfItem)>;

/// One member of a dictionary: an item or an inner list, each with its
/// parameters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SfMember {
	/// An item and its parameters.
	Item(SfItem, SfParams),
	/// An inner list of items, each with its parameters, then the list's.
	InnerList(Vec<(SfItem, SfParams)>, SfParams),
}

/// A structured field dictionary (RFC 9651 §3.2): ordered members by key, a
/// later duplicate replacing an earlier one. The one field shape every
/// signature header takes: `Signature-Input`, `Signature`,
/// `Accept-Signature` and `Content-Digest`, and the spaces profiles'
/// `Atproto-Space-Commit` and `Atproto-Space-Record`.
///
/// Parsing then serializing gives the canonical form a signature covers
/// under the `sf` flag, so a verifier re-serializes before it hashes.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// let field = r#"mac=("atproto-space-commit";sf);keyid="did:key:z";tag="t""#;
/// SfDictionary::parse(field).unwrap().to_string().xpect_eq(field);
/// ```
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct SfDictionary(pub Vec<(SmolStr, SfMember)>);

impl SfItem {
	/// The item's string, if it is one.
	pub fn as_str(&self) -> Option<&str> {
		match self {
			Self::String(text) => Some(text),
			_ => None,
		}
	}

	/// Write the item.
	fn write(&self, out: &mut String) -> Result {
		match self {
			Self::Integer(int) => out.push_str(&int.to_string()),
			Self::String(text) => {
				out.push('"');
				for char in text.chars() {
					if !(' '..='~').contains(&char) {
						bevybail!(
							"a structured field string holds only printable ASCII"
						);
					}
					if matches!(char, '"' | '\\') {
						out.push('\\');
					}
					out.push(char);
				}
				out.push('"');
			}
			Self::Token(token) => out.push_str(token),
			Self::Bytes(bytes) => {
				out.push(':');
				out.push_str(
					&base64::engine::general_purpose::STANDARD.encode(bytes),
				);
				out.push(':');
			}
			Self::Boolean(bool) => {
				out.push_str(if *bool { "?1" } else { "?0" })
			}
		}
		OK
	}

	/// The item written alone, ie a covered component's name.
	pub fn serialize(&self, params: &SfParams) -> Result<String> {
		let mut out = String::new();
		self.write(&mut out)?;
		write_params(params, &mut out)?;
		out.xok()
	}
}

fn write_params(params: &SfParams, out: &mut String) -> Result {
	for (key, value) in params {
		out.push(';');
		out.push_str(key);
		if *value != SfItem::Boolean(true) {
			out.push('=');
			value.write(out)?;
		}
	}
	OK
}

impl SfMember {
	/// The member's bare item, `None` for an inner list.
	pub fn item(&self) -> Option<&SfItem> {
		match self {
			Self::Item(item, _) => Some(item),
			Self::InnerList(..) => None,
		}
	}

	/// The member's own parameters.
	pub fn params(&self) -> &SfParams {
		match self {
			Self::Item(_, params) | Self::InnerList(_, params) => params,
		}
	}

	/// The parameter `key`'s value.
	pub fn param(&self, key: &str) -> Option<&SfItem> {
		self.params()
			.iter()
			.find(|(name, _)| name == key)
			.map(|(_, value)| value)
	}

	fn write(&self, out: &mut String) -> Result {
		match self {
			Self::Item(item, params) => {
				item.write(out)?;
				write_params(params, out)
			}
			Self::InnerList(items, params) => {
				out.push('(');
				for (index, (item, item_params)) in items.iter().enumerate() {
					if index > 0 {
						out.push(' ');
					}
					item.write(out)?;
					write_params(item_params, out)?;
				}
				out.push(')');
				write_params(params, out)
			}
		}
	}

	/// The member written alone, ie an inner list as `@signature-params`.
	pub fn serialize(&self) -> Result<String> {
		let mut out = String::new();
		self.write(&mut out)?;
		out.xok()
	}
}

impl SfDictionary {
	/// Parse a dictionary field, refusing anything outside the sliver.
	pub fn parse(field: &str) -> Result<Self> {
		let mut parser = Parser {
			bytes: field.as_bytes(),
			position: 0,
		};
		let dictionary = parser.dictionary()?;
		parser.whitespace();
		if parser.position != parser.bytes.len() {
			bevybail!("a structured field has trailing characters: `{field}`");
		}
		dictionary.xok()
	}

	/// The member `key`.
	pub fn get(&self, key: &str) -> Option<&SfMember> {
		self.0
			.iter()
			.find(|(name, _)| name == key)
			.map(|(_, member)| member)
	}

	/// The bare item of member `key`, its parameters ignored.
	pub fn item(&self, key: &str) -> Option<&SfItem> {
		self.get(key).and_then(SfMember::item)
	}

	/// Set member `key`, replacing one already there in place.
	pub fn insert(
		&mut self,
		key: impl Into<SmolStr>,
		member: SfMember,
	) -> &mut Self {
		let key = key.into();
		match self.0.iter_mut().find(|(name, _)| *name == key) {
			Some((_, existing)) => *existing = member,
			None => self.0.push((key, member)),
		}
		self
	}

	/// Write the dictionary in its canonical form.
	pub fn serialize(&self) -> Result<String> {
		let mut out = String::new();
		for (index, (key, member)) in self.0.iter().enumerate() {
			if index > 0 {
				out.push_str(", ");
			}
			out.push_str(key);
			match member {
				SfMember::Item(SfItem::Boolean(true), params) => {
					write_params(params, &mut out)?;
				}
				member => {
					out.push('=');
					member.write(&mut out)?;
				}
			}
		}
		out.xok()
	}
}

impl core::fmt::Display for SfDictionary {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		match self.serialize() {
			Ok(text) => f.write_str(&text),
			Err(_) => Err(core::fmt::Error),
		}
	}
}

/// RFC 9651 §4.2's parsing algorithms over a field's bytes.
struct Parser<'a> {
	bytes: &'a [u8],
	position: usize,
}

impl Parser<'_> {
	fn peek(&self) -> Option<u8> { self.bytes.get(self.position).copied() }

	fn whitespace(&mut self) {
		while matches!(self.peek(), Some(b' ' | b'\t')) {
			self.position += 1;
		}
	}

	fn dictionary(&mut self) -> Result<SfDictionary> {
		let mut dictionary = SfDictionary::default();
		self.whitespace();
		while self.peek().is_some() {
			let key = self.key()?;
			let member = match self.peek() {
				Some(b'=') => {
					self.position += 1;
					self.member()?
				}
				_ => SfMember::Item(SfItem::Boolean(true), self.params()?),
			};
			dictionary.insert(key, member);
			self.whitespace();
			match self.peek() {
				None => break,
				Some(b',') => {
					self.position += 1;
					self.whitespace();
					if self.peek().is_none() {
						bevybail!(
							"a structured field dictionary ends in a comma"
						);
					}
				}
				Some(other) => bevybail!(
					"a structured field dictionary expects `,`, found `{}`",
					other as char
				),
			}
		}
		dictionary.xok()
	}

	fn member(&mut self) -> Result<SfMember> {
		if self.peek() != Some(b'(') {
			let item = self.item()?;
			return SfMember::Item(item, self.params()?).xok();
		}
		self.position += 1;
		let mut items = Vec::new();
		loop {
			while self.peek() == Some(b' ') {
				self.position += 1;
			}
			if self.peek() == Some(b')') {
				self.position += 1;
				return SfMember::InnerList(items, self.params()?).xok();
			}
			let item = self.item()?;
			items.push((item, self.params()?));
			if !matches!(self.peek(), Some(b' ' | b')')) {
				bevybail!("a structured field inner list is malformed");
			}
		}
	}

	fn params(&mut self) -> Result<SfParams> {
		let mut params: SfParams = Vec::new();
		while self.peek() == Some(b';') {
			self.position += 1;
			while self.peek() == Some(b' ') {
				self.position += 1;
			}
			let key = self.key()?;
			let value = match self.peek() {
				Some(b'=') => {
					self.position += 1;
					self.item()?
				}
				_ => SfItem::Boolean(true),
			};
			match params.iter_mut().find(|(name, _)| *name == key) {
				Some((_, existing)) => *existing = value,
				None => params.push((key, value)),
			}
		}
		params.xok()
	}

	fn key(&mut self) -> Result<SmolStr> {
		let start = self.position;
		if !matches!(self.peek(), Some(b'a'..=b'z' | b'*')) {
			bevybail!(
				"a structured field key starts with a lowercase letter or `*`"
			);
		}
		while matches!(
			self.peek(),
			Some(b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-' | b'.' | b'*')
		) {
			self.position += 1;
		}
		SmolStr::new(core::str::from_utf8(&self.bytes[start..self.position])?)
			.xok()
	}

	fn item(&mut self) -> Result<SfItem> {
		match self.peek() {
			Some(b'-' | b'0'..=b'9') => self.integer(),
			Some(b'"') => self.string(),
			Some(b':') => self.byte_sequence(),
			Some(b'?') => {
				self.position += 1;
				let value = match self.peek() {
					Some(b'1') => true,
					Some(b'0') => false,
					_ => {
						bevybail!("a structured field boolean is `?1` or `?0`")
					}
				};
				self.position += 1;
				SfItem::Boolean(value).xok()
			}
			Some(b'a'..=b'z' | b'A'..=b'Z' | b'*') => self.token(),
			_ => {
				bevybail!("a structured field item is not one the profiles use")
			}
		}
	}

	fn integer(&mut self) -> Result<SfItem> {
		let start = self.position;
		if self.peek() == Some(b'-') {
			self.position += 1;
		}
		while matches!(self.peek(), Some(b'0'..=b'9')) {
			self.position += 1;
		}
		if self.peek() == Some(b'.') {
			bevybail!("a structured field decimal is not one the profiles use");
		}
		let text = core::str::from_utf8(&self.bytes[start..self.position])?;
		if text.trim_start_matches('-').is_empty()
			|| text.trim_start_matches('-').len() > 15
		{
			bevybail!("a structured field integer is 1 to 15 digits");
		}
		SfItem::Integer(text.parse()?).xok()
	}

	fn string(&mut self) -> Result<SfItem> {
		self.position += 1;
		let mut text = String::new();
		loop {
			let Some(byte) = self.peek() else {
				bevybail!("a structured field string is unterminated");
			};
			self.position += 1;
			match byte {
				b'\\' => match self.peek() {
					Some(escaped @ (b'"' | b'\\')) => {
						self.position += 1;
						text.push(escaped as char);
					}
					_ => bevybail!(
						"a structured field string escapes only `\"` and `\\`"
					),
				},
				b'"' => return SfItem::String(text.into()).xok(),
				0x20..=0x7e => text.push(byte as char),
				_ => bevybail!(
					"a structured field string holds only printable ASCII"
				),
			}
		}
	}

	fn token(&mut self) -> Result<SfItem> {
		let start = self.position;
		while matches!(
			self.peek(),
			Some(
				b'a'..=b'z'
				| b'A'..=b'Z'
				| b'0'..=b'9'
				| b'!'
				| b'#'
				| b'$'
				| b'%'
				| b'&'
				| b'\''
				| b'*'
				| b'+'
				| b'-'
				| b'.'
				| b'^'
				| b'_'
				| b'`'
				| b'|'
				| b'~'
				| b':'
				| b'/',
			)
		) {
			self.position += 1;
		}
		SfItem::Token(
			core::str::from_utf8(&self.bytes[start..self.position])?.into(),
		)
		.xok()
	}

	fn byte_sequence(&mut self) -> Result<SfItem> {
		self.position += 1;
		let start = self.position;
		while self.peek().is_some_and(|byte| byte != b':') {
			self.position += 1;
		}
		if self.peek() != Some(b':') {
			bevybail!("a structured field byte sequence is unterminated");
		}
		let encoded = core::str::from_utf8(&self.bytes[start..self.position])?;
		self.position += 1;
		// `DecodeError` is an `Error` only with std, so refuse it by hand
		let Ok(bytes) =
			base64::engine::general_purpose::STANDARD.decode(encoded)
		else {
			bevybail!("a structured field byte sequence is not base64");
		};
		SfItem::Bytes(bytes).xok()
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// Every header shape the profiles answer survives a parse and a
	/// serialize unchanged.
	#[beet_core::test]
	fn round_trips_the_profiles() {
		for field in [
			r#"ver=1, repo="did:plc:aaaa", space="at:space/x", rev="3mwcj3b6uak2f", data=:Z7ko1mOaaElNm84KsUlAZki5kOZ7Tb0OY4hyaYp7X0k=:"#,
			r#"sig=("authorization" "atproto-space-audience");tag="atproto-space-credential""#,
			r#"mac=:O2fYYh9l8TYupnjEQasdIu/OzMoxvinVQjefvFstdfU=:"#,
			r#"a, b;x=?0;y, c=tok/en, d=-12"#,
		] {
			SfDictionary::parse(field)
				.unwrap()
				.to_string()
				.xpect_eq(field);
		}
	}

	/// Whitespace is optional where the RFC allows it, and canonical after.
	#[beet_core::test]
	fn canonicalizes() {
		SfDictionary::parse("a=1 ,b=( \"x\"  \"y\" );p")
			.unwrap()
			.to_string()
			.xpect_eq(r#"a=1, b=("x" "y");p"#);
	}

	#[beet_core::test]
	fn refuses_outside_the_sliver() {
		SfDictionary::parse("a=1.5").unwrap_err();
		SfDictionary::parse("A=1").unwrap_err();
		SfDictionary::parse("a=\"unterminated").unwrap_err();
		SfDictionary::parse("a=1,").unwrap_err();
		SfDictionary::parse("a=1 b=2").unwrap_err();
		SfDictionary::parse("a=:not base64:").unwrap_err();
	}
}
