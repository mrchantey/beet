//! [`SurfaceRuntime`]: whether the server somebody is connected to is still the
//! runtime keeping their records.
use crate::prelude::*;
use beet_core::prelude::*;
use bevy::platform::sync::Arc;
use bevy::platform::sync::Mutex;
use bevy::platform::sync::MutexGuard;

/// On the surface of a [`ConnectedUser`]: the runtime their account last said
/// keeps their records ([`ActiveRuntimeRecord`]), asked as they first read one
/// and each hour after, since a server that was away as they moved is told by
/// nobody else.
#[derive(Debug, Default, Clone, Component)]
pub struct SurfaceRuntime(Arc<Mutex<SurfaceRuntimeState>>);

#[derive(Debug, Default)]
struct SurfaceRuntimeState {
	named: Option<NamedRuntime>,
	/// Why the last record asked for was refused, `None` once one is not.
	refusal: Option<NotKeptHere>,
	/// Whether they were told of it.
	is_told: bool,
}

/// What an account said.
#[derive(Debug, Clone)]
struct NamedRuntime {
	/// The runtime it names.
	active: ActiveRuntime,
	/// The account.
	account: Did,
	/// When it was asked.
	asked: Timestamp,
	/// When it is to be asked again.
	due: Timestamp,
}

impl SurfaceRuntime {
	/// Why their records are not reached here, once for each reason, for
	/// whatever shows them their account to say.
	pub fn take_refusal(&self) -> Option<NotKeptHere> {
		let mut state = self.state();
		match core::mem::replace(&mut state.is_told, true) {
			true => None,
			false => state.refusal.clone(),
		}
	}

	fn state(&self) -> MutexGuard<'_, SurfaceRuntimeState> {
		self.0.lock().unwrap_or_else(|err| err.into_inner())
	}

	/// Keep how a record asked for was answered.
	fn answered(&self, refusal: &Option<NotKeptHere>) {
		let mut state = self.state();
		if state.refusal != *refusal {
			state.refusal = refusal.clone();
			state.is_told = false;
		}
	}
}

/// Why the records a runtime keeps for somebody are not reached at the server
/// they are connected to, as they are told it.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum NotKeptHere {
	/// They moved them to another.
	#[error(
		"your records are kept by `{host}` now, no longer by the server you \
		 are connected to: open this there, or in a browser"
	)]
	Moved {
		/// The host of the runtime keeping them.
		host: SmolStr,
	},
	/// A move here has yet to be finished.
	#[error(
		"your records are still on their way to this server: open this on the \
		 device you moved them from to finish it"
	)]
	Arriving,
	/// The server keeps records for those alone that ask it to, on its terms
	/// ([`HostTerms`]), which they have yet to.
	#[error(
		"the server you are connected to keeps your records once you ask it \
		 to in a browser, on its terms: {says}"
	)]
	Unasked {
		/// See [`HostTerms::says`].
		says: SmolStr,
	},
	/// The account's own server says nothing.
	#[error(
		"whether this server keeps your records is unknown, your account's own \
		 server not answering: {why}"
	)]
	Unknown {
		/// Why it did not.
		why: SmolStr,
	},
}

/// Somebody's partition of the tables of the server they are connected to.
#[derive(Debug, Clone)]
pub(crate) struct ConnectedPartition {
	tables: TableStore,
	/// The most bytes of records it holds.
	bytes: u64,
	account: Option<AccountRuntime>,
	named: SurfaceRuntime,
	host: Option<(AccountHost, Did)>,
}

impl ConnectedPartition {
	/// The partition `tables` of at most `bytes` of records, `named` what its
	/// account last said.
	pub fn new(tables: TableStore, bytes: u64, named: SurfaceRuntime) -> Self {
		Self {
			tables,
			bytes,
			account: None,
			named,
			host: None,
		}
	}

	/// This, kept for the account `did` on the terms of `host`.
	pub fn on_terms(mut self, host: AccountHost, did: Did) -> Self {
		self.host = Some((host, did));
		self
	}

	/// This, `account` asked which runtime keeps its records, its own being
	/// this one.
	#[cfg(feature = "atproto")]
	pub fn of_account(mut self, account: AccountRuntime) -> Self {
		self.account = Some(account);
		self
	}

	/// What says whether the records of `collections` are kept here.
	pub fn keeper(&self, collections: &Collections) -> RuntimeKeeper {
		RuntimeKeeper {
			records: RuntimeRecords::new(self.tables.clone(), collections)
				.with_limit(self.bytes),
			account: self.account.clone(),
			named: self.named.clone(),
			host: self.host.clone(),
		}
	}
}

/// Says whether an account's records are kept in this partition, as every
/// device asks of the runtime it calls, so what a move left behind is never
/// read or written as though it were theirs still.
#[derive(Clone)]
pub(crate) struct RuntimeKeeper {
	records: RuntimeRecords,
	account: Option<AccountRuntime>,
	named: SurfaceRuntime,
	/// Whose terms they are kept on, and for whom, `None` where they are for
	/// anybody.
	host: Option<(AccountHost, Did)>,
}

impl RuntimeKeeper {
	/// How long the account is taken at its word.
	const EVERY: Duration = Duration::from_secs(60 * 60);
	/// How long after its server failed to answer it is asked again, the last
	/// it said standing meanwhile.
	const AGAIN: Duration = Duration::from_secs(5 * 60);
	/// How long one refused is taken to be so still, so a page of many lists
	/// asks once.
	const REFUSED: Duration = Duration::from_secs(10);

	/// The records there.
	pub fn records(&self) -> &RuntimeRecords { &self.records }

	/// ## Errors
	/// Errors with a [`NotKeptHere`] where the account's records are kept
	/// elsewhere, and where nobody has yet said whether they are.
	pub async fn assert_here(&self) -> Result {
		let refusal = self.refusal().await?;
		self.named.answered(&refusal);
		match refusal {
			Some(refusal) => Err(refusal.into()),
			None => OK,
		}
	}

	/// Make `writes`, one call of the account's where its records are kept on
	/// terms ([`HostTerms`]): counted with their bytes, and refused where its
	/// plan has no room for them or it is suspended, unless all they do is
	/// remove. Reading is neither counted nor ever refused for that.
	///
	/// ## Errors
	/// Errors as [`assert_here`](Self::assert_here) does, with a
	/// [`HostRefusal`] where the terms refuse them, and where one is larger
	/// than a record may be.
	pub async fn apply(&self, writes: Vec<TableWrite>) -> Result {
		self.assert_here().await?;
		let mut bytes = 0;
		for write in &writes {
			bytes += RuntimeRecords::check_size(write)?;
		}
		let Some((host, did)) = &self.host else {
			return self.records.store().apply(writes).await;
		};
		let tables = self.records.feed().tables();
		let unasked = || NotKeptHere::Unasked {
			says: host.terms().says.clone(),
		};
		let turn = host
			.turn(did, tables, KeptWork::Call)
			.await?
			.ok_or_else(unasked)?
			.count(bytes)
			.await?;
		let is_removing = writes
			.iter()
			.all(|write| matches!(write, TableWrite::Remove { .. }));
		match turn.refusal() {
			Some(HostRefusal::Unasked) => return Err(unasked().into()),
			Some(refusal) if !is_removing => {
				return Err(refusal.clone().into());
			}
			_ => {}
		}
		let records = self.records.clone().with_limit(turn.records_bytes());
		records.store().apply(writes).await?;
		if turn.is_ended().await? {
			// what came as it ended has nobody to stay for
			records.forget().await?;
			return Err(unasked().into());
		}
		OK
	}

	/// Whether the account is one the terms keep records for, asked without
	/// touching the partition of one that never was.
	async fn is_asked(&self) -> Result<bool> {
		match &self.host {
			Some((host, did)) => {
				host.line(did).await?.is_some_and(|line| line.is_kept())
			}
			None => true,
		}
		.xok()
	}

	async fn refusal(&self) -> Result<Option<NotKeptHere>> {
		if !self.is_asked().await? {
			return self.unasked().await.xsome().xok();
		}
		let Some(account) = &self.account else {
			return self.records.assert_open().await.map(|_| None);
		};
		let active = match self.active(account, Self::EVERY).await {
			Ok(active) => active,
			Err(unknown) => return Some(unknown).xok(),
		};
		if self.is_here(account, &active).await? {
			return None.xok();
		}
		// moved since the account was last asked, perhaps back here
		let within = match self.named.state().refusal {
			Some(_) => Self::REFUSED,
			None => Duration::ZERO,
		};
		let active = match self.active(account, within).await {
			Ok(active) => active,
			Err(unknown) => return Some(unknown).xok(),
		};
		if self.is_here(account, &active).await? {
			return None.xok();
		}
		match active.service == account.own().service {
			true => NotKeptHere::Arriving,
			false => NotKeptHere::Moved {
				host: RecordsClient::host_of(&active.service)
					.unwrap_or(active.service),
			},
		}
		.xsome()
		.xok()
	}

	/// Why an account the terms keep nothing for reaches nothing here: its
	/// records are elsewhere, or it has yet to ask.
	async fn unasked(&self) -> NotKeptHere {
		if let Some(account) = &self.account
			&& let Ok(active) = self.active(account, Self::EVERY).await
			&& active.service != account.own().service
		{
			return NotKeptHere::Moved {
				host: RecordsClient::host_of(&active.service)
					.unwrap_or(active.service),
			};
		}
		NotKeptHere::Unasked {
			says: self
				.host
				.as_ref()
				.map(|(host, _)| host.terms().says.clone())
				.unwrap_or_default(),
		}
	}

	/// Whether this is the runtime `active`. One hearing of a later term takes
	/// no more changes under its own, as from any device
	/// ([`RuntimeStanding`]).
	async fn is_here(
		&self,
		account: &AccountRuntime,
		active: &ActiveRuntime,
	) -> Result<bool> {
		let standing = self.records.admit(active.term).await?;
		(standing.is_none() && active.service == account.own().service).xok()
	}

	/// The runtime the account names, asked where it was not within `within`
	/// or is due.
	///
	/// ## Errors
	/// Errors where it cannot be asked and never was.
	async fn active(
		&self,
		account: &AccountRuntime,
		within: Duration,
	) -> Result<ActiveRuntime, NotKeptHere> {
		let Some(did) = account.did().cloned() else {
			return Ok(account.own());
		};
		let last = self
			.named
			.state()
			.named
			.clone()
			.filter(|last| last.account == did);
		let now = Timestamp::now();
		if let Some(last) = &last
			&& now < last.due
			&& now < last.asked + within
		{
			return Ok(last.active.clone());
		}
		let (active, due) = match (account.said().await, last) {
			(Ok(active), _) => (active, now + Self::EVERY),
			(Err(_), Some(last)) => (last.active, now + Self::AGAIN),
			(Err(err), None) => {
				return Err(NotKeptHere::Unknown {
					why: err.to_string().trim().into(),
				});
			}
		};
		self.named.state().named = Some(NamedRuntime {
			active: active.clone(),
			account: did,
			asked: now,
			due,
		});
		Ok(active)
	}
}
