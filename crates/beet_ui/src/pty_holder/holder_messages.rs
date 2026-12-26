//! What a holder and a runtime say to each other, a JSON value a line.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use bytes::Bytes;
use futures_lite::AsyncBufReadExt;
use futures_lite::AsyncWriteExt;
use futures_lite::io::BufReader;
use futures_lite::io::ReadHalf;
use futures_lite::io::WriteHalf;

/// The first line of every connection, a holder's of itself.
///
/// Its fields, and [`HolderAsk::Stop`], are read by every version there will
/// be: they are how a runtime names the sessions of a holder it cannot
/// otherwise speak with, and ends them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HolderGreeting {
	/// The version of every other message here.
	pub version: u32,
	/// The sessions it holds, oldest first.
	pub sessions: Vec<GreetedSession>,
}

/// A session as a [`HolderGreeting`] names it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GreetedSession {
	/// What names it.
	pub key: SmolStr,
	/// The command its program was started as.
	pub command: SmolStr,
}

impl HolderGreeting {
	/// The version of the messages this runtime speaks, raised by any change
	/// to one of them but this greeting and [`HolderAsk::Stop`].
	pub const VERSION: u32 = 1;

	/// Errors where the holder speaks another version, naming the sessions
	/// that wait on it.
	pub fn check(&self) -> Result {
		if self.version == Self::VERSION {
			return OK;
		}
		let sessions = match self.sessions.is_empty() {
			true => "none".to_string(),
			false => self
				.sessions
				.iter()
				.map(|session| format!("{} (`{}`)", session.key, session.command))
				.collect::<Vec<_>>()
				.join(", "),
		};
		bevybail!(
			"the sessions' holder is of another version of this runtime, {} \
			 where this speaks {}. It keeps its sessions until each has ended, \
			 or `stop` ends them all: {sessions}",
			self.version,
			Self::VERSION
		)
	}
}

/// What a connection is for, a runtime's first line.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HolderAsk {
	/// End every session and the holder, answered by the connection's end.
	Stop,
	/// Be told the sessions held, a list of [`HeldSession`] now and at each
	/// change.
	Watch,
	/// Start a session, answered by a [`HolderAnswer`] with its key.
	Open(HeldLaunch),
	/// Hold a replica of a session, told of it by [`AttachTold`] and asking of
	/// it by [`AttachedOp`].
	Attach {
		/// What names it.
		key: Tid,
		/// Who it is for, checked against the session's owner.
		caller: Caller,
		/// The last entry of its log the replica was told, `None` for one
		/// that has yet to be told any.
		cursor: Option<u64>,
	},
	/// Type to a session's program, each line after a `{"$bytes": ..}`, read
	/// no faster than the program does.
	Type {
		/// What names it.
		key: Tid,
		/// Who types, checked against the session's owner.
		caller: Caller,
	},
}

/// A holder's answer to what may be refused.
pub type HolderAnswer<T> = core::result::Result<T, String>;

/// A session as a holder lists it to a runtime watching.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeldSession {
	/// What names it.
	pub key: Tid,
	/// Whose it is.
	pub owner: Caller,
}

/// What a holder tells the runtime attached to a session.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttachTold {
	/// Its terminal at a moment, first of all and again where the replica fell
	/// too far behind to be told each entry since.
	Terminal(HeldTerminal),
	/// The entries of its log that follow.
	Entries(Vec<PtyEntry>),
	/// The lease is no longer this runtime's, as of its take numbered this.
	LeaseLost {
		/// [`AttachedOp::TakeLease`]'s number.
		take: u64,
	},
	/// It could not be ended.
	NotEnded {
		/// Why.
		reason: String,
	},
	/// The caller holds no such session, or it is one no longer. The last
	/// line.
	Gone,
}

/// A session's terminal at a moment.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HeldTerminal {
	/// The number of the last entry of the log it has read.
	pub seq: u64,
	/// The number of its first row nobody has seen.
	pub unseen: u64,
	/// The command its program was started as.
	pub command: SmolStr,
	/// Its program's process id, where it is a process of this machine.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub pid: Option<u32>,
	/// What it shows and keeps.
	pub snapshot: TerminalSnapshot,
}

/// What a runtime attached to a session asks of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttachedOp {
	/// Hold its lease, a view here having taken it.
	TakeLease {
		/// The number of this take, one more than the last of this
		/// attachment's.
		take: u64,
	},
	/// Give its lease up.
	GiveUpLease,
	/// The size the view holding the lease has room for.
	Offer(PtySize),
	/// Give its terminal a size, whoever holds the lease.
	Resize(PtySize),
	/// Whether the view holding the lease has focus.
	Focused(bool),
	/// Every row before this one has been seen.
	Seen {
		/// The row's number.
		row: u64,
	},
	/// End its program and every job it started, answered by
	/// [`AttachTold::Gone`] or [`AttachTold::NotEnded`].
	End,
}

/// A connection between a holder and a runtime, a JSON value a line, bytes
/// `{"$bytes": "<base64>"}` as every [`AtprotoValue`]'s are.
pub(super) struct HolderLines {
	pub read: HolderReader,
	pub write: HolderWriter,
}

impl HolderLines {
	pub fn new(stream: AsyncIoStream) -> Self {
		let (read, write) = futures_lite::io::split(stream);
		Self {
			read: HolderReader(BufReader::new(read)),
			write: HolderWriter(write),
		}
	}
}

/// The half read.
pub(super) struct HolderReader(BufReader<ReadHalf<AsyncIoStream>>);

impl HolderReader {
	/// The next value, `None` where the other end closed.
	pub async fn next<T: serde::de::DeserializeOwned>(
		&mut self,
	) -> Result<Option<T>> {
		let mut line = String::new();
		match self.0.read_line(&mut line).await {
			Ok(0) => None.xok(),
			// cut off by the other end's end
			Ok(_) if !line.ends_with('\n') => None.xok(),
			Ok(_) => AtprotoValue::parse_json(&line)?.into_serde::<T>()?.xmap(Some).xok(),
			Err(err) if err.kind() == std::io::ErrorKind::ConnectionReset => {
				None.xok()
			}
			Err(err) => Err(err.into()),
		}
	}

	/// The next value.
	///
	/// ## Errors
	/// Errors where the other end closed without one.
	pub async fn expect<T: serde::de::DeserializeOwned>(
		&mut self,
	) -> Result<T> {
		self.next::<T>()
			.await?
			.ok_or_else(|| bevyhow!("the sessions' holder hung up"))
	}
}

/// The half written.
pub(super) struct HolderWriter(WriteHalf<AsyncIoStream>);

impl HolderWriter {
	pub async fn send<T: serde::Serialize>(&mut self, value: &T) -> Result {
		let mut line = AtprotoValue::from_serde(value)?.to_json_string();
		line.push('\n');
		self.0.write_all(line.as_bytes()).await?;
		self.0.flush().await?;
		OK
	}

	/// Says nothing more, the other end told so.
	pub async fn close(&mut self) { self.0.close().await.ok(); }
}

/// What is typed, a line each.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub(super) struct TypedLine(pub Bytes);
