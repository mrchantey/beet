use crate::prelude::*;
use beet_core::prelude::*;

/// How a message says where its body ends, and what is left of it, so whoever
/// reads one off a connection reads it whole or refuses it.
///
/// ## Example
///
/// ```
/// # use beet_net::prelude::*;
/// let head = b"PUT /blob HTTP/1.1\r\ntransfer-encoding: chunked\r\n\r\n";
/// let mut framing = BodyFraming::parse(head).unwrap();
/// framing.decode(b"5\r\nhel".to_vec()).unwrap();
/// assert!(!framing.is_done());
/// framing.decode(b"lo\r\n0\r\n\r\n".to_vec()).unwrap();
/// assert!(framing.is_done());
/// ```
#[derive(Debug)]
pub enum BodyFraming {
	/// This many bytes are still to come, its `content-length`.
	Sized(u64),
	/// It is `transfer-encoding: chunked`.
	Chunked(ChunkedDecoder),
}

impl BodyFraming {
	/// The framing `head`, a message's raw head, declares: no body where it
	/// says nothing of one, as a request has. A response saying nothing ends
	/// with its connection.
	///
	/// ## Errors
	/// Errors where it declares a body whose end cannot be told, ie a length
	/// that is no number.
	pub fn parse(head: &[u8]) -> Result<Self> {
		// it wins over a length sent beside it
		if let Some(encoding) = http_ext::raw_header(head, "transfer-encoding")
		{
			return match encoding
				.rsplit(',')
				.next()
				.is_some_and(|last| last.trim().eq_ignore_ascii_case("chunked"))
			{
				true => Self::Chunked(default()).xok(),
				false => bevybail!(
					"a body of transfer-encoding `{encoding}`, which never says where it ends"
				),
			};
		}
		let Some(length) = http_ext::raw_header(head, "content-length") else {
			return Self::Sized(0).xok();
		};
		// `parse` alone would take a sign
		length
			.bytes()
			.all(|byte| byte.is_ascii_digit())
			.then(|| length.parse().ok())
			.flatten()
			.map(Self::Sized)
			.ok_or_else(|| bevyhow!("a content-length of `{length}`"))
	}

	/// How many bytes are still to come, `None` for a chunked body, which
	/// never says.
	pub fn remaining(&self) -> Option<u64> {
		match self {
			Self::Sized(remaining) => Some(*remaining),
			Self::Chunked(_) => None,
		}
	}

	/// Whether the body has ended.
	pub fn is_done(&self) -> bool {
		match self {
			Self::Sized(remaining) => *remaining == 0,
			Self::Chunked(decoder) => decoder.is_done(),
		}
	}

	/// What `arrived`, the next bytes off the connection, holds of the body,
	/// which is nothing where they are a chunk's framing alone. Bytes past the
	/// body's end are ignored.
	///
	/// ## Errors
	/// Errors where the bytes are no chunked body.
	pub fn decode(&mut self, mut arrived: Vec<u8>) -> Result<Vec<u8>> {
		match self {
			Self::Sized(remaining) => {
				arrived
					.truncate((*remaining).min(arrived.len() as u64) as usize);
				*remaining -= arrived.len() as u64;
				arrived.xok()
			}
			Self::Chunked(decoder) => {
				let mut body = Vec::with_capacity(arrived.len());
				decoder.decode(&arrived, &mut body)?;
				body.xok()
			}
		}
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	fn parse(headers: &str) -> Result<BodyFraming> {
		BodyFraming::parse(
			format!("PUT /blob HTTP/1.1\r\n{headers}\r\n\r\n").as_bytes(),
		)
	}

	#[beet_core::test]
	fn reads_what_a_head_declares() {
		parse("host: a").unwrap().remaining().xpect_eq(Some(0));
		parse("Content-Length: 9")
			.unwrap()
			.remaining()
			.xpect_eq(Some(9));
		for chunked in [
			"Transfer-Encoding: Chunked",
			"transfer-encoding: gzip, chunked",
			"content-length: 9\r\ntransfer-encoding: chunked",
		] {
			parse(chunked).unwrap().remaining().xpect_none();
		}
	}

	/// Each would otherwise read as no body, so a `PUT` of one would store
	/// nothing and say it had.
	#[beet_core::test]
	fn refuses_an_end_it_cannot_tell() {
		for headers in [
			"content-length: many",
			"content-length: +9",
			"content-length: ",
			"content-length: 99999999999999999999",
			"transfer-encoding: gzip",
		] {
			parse(headers).unwrap_err();
		}
	}

	#[beet_core::test]
	fn ends_a_sized_body_at_its_length() {
		let mut framing = parse("content-length: 4").unwrap();
		framing.decode(b"abc".to_vec()).unwrap().xpect_eq(b"abc");
		framing.is_done().xpect_false();
		framing.decode(b"defg".to_vec()).unwrap().xpect_eq(b"d");
		framing.is_done().xpect_true();
	}
}
