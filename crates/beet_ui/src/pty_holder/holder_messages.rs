//! What a holder and a runtime say to each other, a JSON value a line.
use crate::prelude::*;
use beet_core::prelude::*;
use beet_net::prelude::*;
use bytes::Bytes;

/// The first line of every connection, a holder's of itself.
///
/// Its fields, and [`HolderAsk::EndAll`] with its answer, are read by every
/// version there will be: they are how a runtime names the sessions of a holder
/// it cannot otherwise speak with, and ends them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HolderGreeting {
	/// The version of every other message here.
	pub version: u32,
	/// The sessions it holds, oldest first.
	pub sessions: Vec<GreetedPtySession>,
}

/// A session as a [`HolderGreeting`] names it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GreetedPtySession {
	/// What names it.
	pub key: SmolStr,
	/// Whose it is, the text of a [`Caller`]'s JSON: text, so that a version
	/// with other callers still reads the greeting.
	pub owner: SmolStr,
	/// The command its program was started as.
	pub command: SmolStr,
}

impl GreetedPtySession {
	/// `caller` as an [`owner`](Self::owner).
	pub(super) fn owner_of(caller: &Caller) -> Result<SmolStr> {
		json_ext::to_string(caller)?.xmap(SmolStr::from).xok()
	}
}

impl HolderGreeting {
	/// The version of the messages this runtime speaks, raised by any change
	/// to one of them but this greeting and [`HolderAsk::EndAll`].
	pub const VERSION: u32 = 2;

	/// Errors where the holder speaks another version, naming to `caller` the
	/// sessions of theirs that wait on it, and to nobody in particular
	/// everyone's.
	pub fn check(&self, caller: Option<&Caller>) -> Result {
		if self.version == Self::VERSION {
			return OK;
		}
		let owner = caller.map(GreetedPtySession::owner_of).transpose()?;
		let (named, others): (Vec<_>, Vec<_>) =
			self.sessions.iter().partition(|session| {
				owner.as_ref().is_none_or(|owner| session.owner == *owner)
			});
		let mut named = named
			.into_iter()
			.map(|session| format!("{} (`{}`)", session.key, session.command))
			.collect::<Vec<_>>();
		if !others.is_empty() {
			named.push(format!("{} of others'", others.len()));
		}
		if named.is_empty() {
			named.push("none".into());
		}
		bevybail!(
			"the PTY sessions' holder is of another version of this runtime, \
			 {} where this speaks {}. It keeps its sessions until each has \
			 ended, or `end-all` ends every one: {}",
			self.version,
			Self::VERSION,
			named.join(", ")
		)
	}
}

/// What a connection is for, a runtime's first line.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HolderAsk {
	/// End every session, and the holder with them unless a service keeps it,
	/// answered by a [`HolderAnswer`] with an [`EndedAll`].
	EndAll,
	/// Be told the sessions held, a list of [`HeldPtySession`] now and at each
	/// change.
	Watch,
	/// Start a session, answered by a [`HolderAnswer`] with its key.
	Open(HeldLaunch),
	/// Start the program the other end declares, answered as
	/// [`Open`](Self::Open) is: all a caller beyond the machine may ask for
	/// ([`PtySessionServer`]).
	Start {
		/// The size of its terminal.
		size: PtySize,
	},
	/// Hold a replica of a session, told of it by [`AttachedEvent`] and asking of
	/// it by [`AttachedOp`].
	Attach {
		/// What names it.
		key: PtySessionKey,
		/// Who it is for, checked against the session's owner.
		caller: Caller,
		/// Names the replica over each connection it has, the one before gone
		/// as the next is opened.
		replica: Tid,
		/// The last entry of its log the replica was told, `None` for one
		/// that has yet to be told any.
		cursor: Option<u64>,
		/// Whether one yet to be told any is told first what the log keeps
		/// ([`AttachedEvent::Log`]), ie to answer a reader over routes.
		with_log: bool,
	},
	/// Write to a session's program, each line after a `{"$bytes": ..}`, read
	/// no faster than the program does and answered in order by a
	/// [`HolderAnswer`].
	Write {
		/// What names it.
		key: PtySessionKey,
		/// Who types, checked against the session's owner.
		caller: Caller,
		/// The replica typed at, for whoever checks that a view of it holds
		/// the lease ([`PtySessionServer`]).
		#[serde(default, skip_serializing_if = "Option::is_none")]
		replica: Option<Tid>,
	},
}

impl HolderAsk {
	/// Who it is asked for, `None` for whoever runs the runtime.
	pub fn caller(&self) -> Option<&Caller> {
		match self {
			Self::EndAll | Self::Watch | Self::Start { .. } => None,
			Self::Open(launch) => Some(&launch.owner),
			Self::Attach { caller, .. } | Self::Write { caller, .. } => {
				Some(caller)
			}
		}
	}
}

/// What ending every session of a holder left ([`HolderAsk::EndAll`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EndedAll {
	/// Whether the holder stops too, being kept by no service.
	pub stops: bool,
}

/// A session to start.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HeldLaunch {
	/// Whose it is to be, as the runtime asking proved them.
	pub owner: Caller,
	/// What its program was asked for as, which its owner is told.
	pub command: SmolStr,
	/// The most bytes kept of what it prints ([`PtyLog::new`]).
	pub log_bytes: usize,
	/// Its program.
	pub launch: PtyLaunch,
}

#[cfg(all(feature = "pty_holder", unix))]
impl HeldLaunch {
	/// Starts it in `world`, answering what names it.
	#[cfg(all(feature = "pty_holder", unix))]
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
					self.log_bytes,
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
pub struct HeldPtySession {
	/// What names it.
	pub key: PtySessionKey,
	/// Whose it is.
	pub owner: Caller,
}

/// What a holder tells the runtime attached to a session.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttachedEvent {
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
	/// The lease is not this attachment's, as of its take numbered this.
	LeaseLost {
		/// [`AttachedOp::TakeLease`]'s number.
		take: u64,
	},
	/// Whether a view of another attachment holds the lease, told as it
	/// changes.
	LeaseElsewhere(bool),
	/// An [`AttachedOp::Ask`] was done, or why it was not.
	Answered {
		/// Its number.
		ask: u64,
		/// How it went.
		answer: HolderAnswer<()>,
	},
	/// The caller owns no such session, or it is one no longer. The last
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
	/// Whether a view of another attachment holds its lease.
	pub is_leased_elsewhere: bool,
	/// What it shows and keeps.
	pub snapshot: TerminalSnapshot,
}

/// What a runtime attached to a session asks of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttachedOp {
	/// Hold its lease, a view here having taken it.
	TakeLease {
		/// The number of this take, one more than the last of this replica's.
		take: u64,
		/// Whether it held it when its last connection was cut, so that one
		/// another took meanwhile is left to them.
		resumes: bool,
	},
	/// Give its lease up.
	GiveUpLease,
	/// The size the view holding the lease has room for.
	Offer(PtySize),
	/// Whether the view holding the lease has focus.
	SetFocus(bool),
	/// Count every row before this one as seen, unless the terminal has
	/// another width by now, which numbers its rows anew: this is said again
	/// once that is heard of.
	MarkSeen {
		/// The row's number.
		row: u64,
		/// How wide the terminal it numbers is.
		cols: u32,
	},
	/// Do what is answered by [`AttachedEvent::Answered`], or by
	/// [`AttachedEvent::Gone`] where the session went meanwhile.
	Ask {
		/// Numbers it among those of this replica, the same where a connection
		/// cut before its answer has it asked again.
		ask: u64,
		/// What is asked.
		what: AttachedAsk,
	},
}

/// What an attachment asks and waits for the answer of ([`AttachedOp::Ask`]),
/// each the same done twice as once.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttachedAsk {
	/// Give its terminal a size, whoever holds the lease.
	Resize(PtySize),
	/// End its program and every job it started, and the session with them.
	End,
}

/// One write to a session's program, a line each after [`HolderAsk::Write`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct WrittenBytes(pub Bytes);

impl WrittenBytes {
	/// The most typed in one line, more being typed in several, so whoever
	/// reads them can bound a line.
	pub const MOST: usize = 16 * 1024;
}
