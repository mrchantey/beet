//! What a holder and a runtime say to each other, a JSON value a line.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use bytes::Bytes;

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
				.map(|session| {
					format!("{} (`{}`)", session.key, session.command)
				})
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
		key: PtySessionKey,
		/// Who it is for, checked against the session's owner.
		caller: Caller,
		/// The last entry of its log the replica was told, `None` for one
		/// that has yet to be told any.
		cursor: Option<u64>,
		/// Whether one yet to be told any is told first what the log keeps
		/// ([`AttachTold::Log`]), ie to answer a reader over routes.
		with_log: bool,
	},
	/// Type to a session's program, each line after a `{"$bytes": ..}`, read
	/// no faster than the program does and answered in order by a
	/// [`HolderAnswer`].
	Type {
		/// What names it.
		key: PtySessionKey,
		/// Who types, checked against the session's owner.
		caller: Caller,
	},
}

/// A session to start.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HeldLaunch {
	/// Whose it is to be, as the runtime asking proved them.
	pub owner: Caller,
	/// What its program was asked for as, which its owner is told.
	pub command: SmolStr,
	/// The most bytes kept of what it prints ([`PtyLog::new`]).
	pub history: usize,
	/// Its program.
	pub launch: PtyLaunch,
}

impl HeldLaunch {
	/// Starts it in `world`, answering what names it.
	pub(super) async fn open(
		self,
		world: &AsyncWorld,
	) -> Result<PtySessionKey> {
		let process = self.launch.start(world).await?;
		world
			.with(move |world: &mut World| {
				let (_, key) = PtySession::spawn(
					world,
					self.owner,
					self.command,
					self.launch.size,
					self.history,
					process,
				);
				key
			})
			.await
			.xok()
	}
}

/// A holder's answer to what may be refused.
pub type HolderAnswer<T> = core::result::Result<T, String>;

/// A session as a holder lists it to a runtime watching.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeldSession {
	/// What names it.
	pub key: PtySessionKey,
	/// Whose it is.
	pub owner: Caller,
}

/// What a holder tells the runtime attached to a session.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttachTold {
	/// The entries told until its terminal are all its log keeps.
	Log {
		/// The most bytes it keeps ([`PtyLog::new`]).
		bound: usize,
	},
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
	/// Whether its program runs.
	pub state: PtySessionState,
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

/// What is typed, a line each after [`HolderAsk::Type`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct TypedLine(pub Bytes);
