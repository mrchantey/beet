use super::PtyEntry;
use super::PtyHistory;
use super::PtyLogReader;
use crate::prelude::*;
use beet_core::prelude::*;
use bytes::Bytes;
use bytes::BytesMut;
use futures_lite::Stream;

/// A line of a [`PtyLog`](super::PtyLog) read over a wire, a JSON value to
/// each: an entry, or what a reader is told of its cursor ([`LogRead`]).
/// Bytes are `{"$bytes": "<base64>"}`, as every [`AtprotoValue`]'s are.
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// let line = PtyRead::Entry(PtyEntry {
/// 	seq: 2,
/// 	event: PtyEvent::Output("$ ".into()),
/// });
/// let text = line.to_line().unwrap();
/// text.trim()
/// 	.xpect_eq(r#"{"entry":{"seq":2,"event":{"output":{"$bytes":"JCA"}}}}"#);
/// PtyRead::parse_line(&text).unwrap().xpect_eq(line);
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PtyRead {
	/// The next entry.
	Entry(PtyEntry),
	/// [`LogRead::Outdated`].
	Outdated {
		/// The oldest number kept.
		oldest: u64,
	},
	/// [`LogRead::Ahead`], the last line.
	Ahead {
		/// The last number given.
		latest: u64,
	},
	/// [`LogRead::TooSlow`], the last line.
	TooSlow {
		/// The oldest number kept.
		oldest: u64,
	},
}

impl PtyRead {
	/// The line this is, its newline included.
	pub fn to_line(&self) -> Result<String> {
		let mut line = AtprotoValue::from_serde(self)?.to_json_string();
		line.push('\n');
		line.xok()
	}

	/// The value `line` holds.
	pub fn parse_line(line: &str) -> Result<Self> {
		AtprotoValue::parse_json(line)?.into_serde()
	}

	/// Everything `reader` is given, a chunk of lines at a time, ended once
	/// it can be given nothing more.
	pub fn stream(
		reader: PtyLogReader,
	) -> impl 'static + Send + Stream<Item = Result<Bytes>> {
		futures_lite::stream::unfold(reader, async |mut reader| {
			let lines = match reader.next().await {
				Ok(None) => return None,
				Ok(Some(read)) => Self::lines(read),
				Err(err) => Err(err),
			};
			Some((lines, reader))
		})
	}

	fn lines(
		read: LogRead<<PtyHistory as LogEntries>::Entry>,
	) -> Result<Bytes> {
		match read {
			LogRead::Entries(entries) => {
				entries.into_iter().map(Self::Entry).collect()
			}
			LogRead::Outdated { oldest } => vec![Self::Outdated { oldest }],
			LogRead::Ahead { latest } => vec![Self::Ahead { latest }],
			LogRead::TooSlow { oldest } => vec![Self::TooSlow { oldest }],
		}
		.iter()
		.try_fold(BytesMut::new(), |mut lines, read| -> Result<BytesMut> {
			lines.extend_from_slice(read.to_line()?.as_bytes());
			lines.xok()
		})?
		.freeze()
		.xok()
	}
}
