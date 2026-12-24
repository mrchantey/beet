use beet_core::prelude::*;

/// Decodes a body sent with `transfer-encoding: chunked` as it arrives,
/// however the network cut it.
///
/// ## Example
///
/// ```
/// # use beet_net::prelude::*;
/// let mut decoder = ChunkedDecoder::default();
/// let mut body = Vec::new();
/// decoder.decode(b"5\r\nhel", &mut body).unwrap();
/// assert!(!decoder.is_done());
/// decoder.decode(b"lo\r\n0\r\n\r\n", &mut body).unwrap();
/// assert!(decoder.is_done());
/// assert_eq!(body, b"hello");
/// ```
#[derive(Debug, Default)]
pub struct ChunkedDecoder {
	state: ChunkedState,
	/// The line on its way in, a chunk's size or a trailer.
	line: Vec<u8>,
}

/// What a [`ChunkedDecoder`] expects next.
#[derive(Debug, Default, PartialEq)]
enum ChunkedState {
	/// The line naming a chunk's size in hex.
	#[default]
	Size,
	/// This many bytes of the chunk.
	Data(u64),
	/// The line break closing a chunk.
	DataEnd,
	/// A trailing header, or the blank line ending the body.
	Trailer,
	Done,
}

impl ChunkedDecoder {
	/// The longest line taken, so a peer never sending a line break is
	/// refused rather than buffered.
	const MAX_LINE: usize = 8192;

	/// Whether the body has ended.
	pub fn is_done(&self) -> bool { self.state == ChunkedState::Done }

	/// Append to `body` what `input`, the next bytes to arrive, holds of it.
	/// Bytes past the body's end are ignored.
	///
	/// ## Errors
	/// Errors where the bytes are no chunked body.
	pub fn decode(&mut self, mut input: &[u8], body: &mut Vec<u8>) -> Result {
		while !input.is_empty() && !self.is_done() {
			if let ChunkedState::Data(remaining) = &mut self.state {
				let len = (*remaining).min(input.len() as u64) as usize;
				body.extend_from_slice(&input[..len]);
				input = &input[len..];
				*remaining -= len as u64;
				if *remaining == 0 {
					self.state = ChunkedState::DataEnd;
				}
				continue;
			}
			// every other state reads a line, which may arrive in pieces
			let end = input.iter().position(|byte| *byte == b'\n');
			let (piece, rest) =
				input.split_at(end.map_or(input.len(), |end| end + 1));
			self.line.extend_from_slice(piece);
			input = rest;
			if self.line.len() > Self::MAX_LINE {
				bevybail!("a chunked body with a line past its limit");
			}
			if end.is_some() {
				let line = core::mem::take(&mut self.line);
				self.state = self.end_line(line.trim_ascii())?;
			}
		}
		Ok(())
	}

	/// The state `line` leads to.
	fn end_line(&self, line: &[u8]) -> Result<ChunkedState> {
		match self.state {
			ChunkedState::Size => {
				// an extension after `;` means nothing to a server naming none
				let size = line
					.split(|byte| *byte == b';')
					.next()
					.unwrap_or_default()
					.trim_ascii();
				// `from_str_radix` alone would take a sign
				if !size.iter().all(u8::is_ascii_hexdigit) {
					bevybail!("a chunked body whose chunk names no size");
				}
				match u64::from_str_radix(core::str::from_utf8(size)?, 16)? {
					0 => ChunkedState::Trailer,
					size => ChunkedState::Data(size),
				}
			}
			ChunkedState::DataEnd if line.is_empty() => ChunkedState::Size,
			ChunkedState::Trailer if line.is_empty() => ChunkedState::Done,
			ChunkedState::Trailer => ChunkedState::Trailer,
			_ => bevybail!("a chunked body whose chunk outran its size"),
		}
		.xok()
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	/// The body `raw` decodes to arriving `cut` bytes at a time, `None` if it
	/// never ended.
	fn decode(raw: &[u8], cut: usize) -> Result<Option<Vec<u8>>> {
		let mut decoder = ChunkedDecoder::default();
		let mut body = Vec::new();
		for input in raw.chunks(cut) {
			decoder.decode(input, &mut body)?;
		}
		decoder.is_done().then_some(body).xok()
	}

	#[beet_core::test]
	fn any_cut_decodes_alike() {
		let raw =
			b"5\r\nhello\r\nA;name=value\r\n, 01234567\r\n0\r\nTrailer: x\r\n\r\n";
		for cut in 1..=raw.len() {
			decode(raw, cut)
				.unwrap()
				.unwrap()
				.xpect_eq(b"hello, 01234567".to_vec());
		}
	}

	#[beet_core::test]
	fn refuses_what_is_not_chunked() {
		// cut short, ie at its last chunk but one
		decode(b"5\r\nhello\r\n", 64).unwrap().xpect_none();
		for raw in [
			&b"hello\r\n"[..],
			b"-5\r\nhello\r\n",
			b"\r\nhello\r\n",
			b"2\r\nhello\r\n0\r\n\r\n",
			b"ffffffffffffffffff\r\n",
			&[b'1'; 9000],
		] {
			decode(raw, 64).unwrap_err();
		}
	}
}
