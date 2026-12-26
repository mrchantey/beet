//! [`RuntimeCopy`]: the copy a runtime keeps at a user's own PDS of the records
//! it keeps for them.
use crate::prelude::*;
use beet_core::prelude::*;

/// The copy of what a runtime keeps for one account, in the account's own space
/// for the package at its PDS ([`RuntimeCopyRecord`]), so the runtime's provider
/// may vanish and another go on from there with the user's sign in alone.
///
/// ```mermaid
/// flowchart TD
/// 	feed["RuntimeRecords, in the order they changed"] -->|"part(place)"| part[RuntimePart]
/// 	part -->|a blob and the record naming it| chain[The chain at the PDS]
/// 	chain -->|too much of it changed since| again[A new chain, from the start]
/// 	chain -->|"parts up to the last whole one"| other["load(..) in another runtime"]
/// ```
///
/// A chain only grows, so a copy cut short goes on from its last part, and an
/// unchanged account costs nothing. Two devices beginning one at once each
/// write their own, and the later begun stands ([`tidy`](Self::tidy)).
#[derive(Clone)]
pub struct RuntimeCopy {
	/// The account's repo in its space for the package.
	space: Pds,
}

/// One chain of a [`RuntimeCopy`], its parts in order.
#[derive(Debug, Clone, PartialEq)]
pub struct CopyChain {
	parts: Vec<RuntimeCopyRecord>,
}

impl CopyChain {
	/// How much of a chain may have changed since beside half of what the
	/// account keeps, before another is begun.
	const WASTE: u64 = 256 * 1024;

	/// The term of the runtime it is of.
	pub fn term(&self) -> u64 { self.parts[0].term }
	/// Which chain it is, by when it was begun.
	pub fn id(&self) -> Tid { self.parts[0].chain }
	/// Its parts, first to last.
	pub fn parts(&self) -> &[RuntimeCopyRecord] { &self.parts }
	/// The place it comes to.
	pub fn place(&self) -> u64 {
		self.parts.last().map_or(0, |part| part.place)
	}

	/// The line the last of it is of.
	pub fn line(&self) -> Tid {
		self.parts.last().map(|part| part.line).unwrap_or_default()
	}

	/// The parts of it up to `place`, `None` where it has no part ending
	/// there.
	pub fn up_to(mut self, place: u64) -> Option<Self> {
		let end = self.parts.iter().rposition(|part| part.place == place)?;
		self.parts.truncate(end + 1);
		Some(self)
	}

	/// The parts of it that are everything there was at one moment, none
	/// where it never came so far.
	fn whole(mut self) -> Option<Self> {
		let end = self.parts.iter().rposition(|part| part.whole)?;
		self.parts.truncate(end + 1);
		Some(self)
	}

	/// Whether every part is there, from the first.
	fn is_unbroken(&self) -> bool {
		self.parts
			.iter()
			.enumerate()
			.all(|(index, part)| part.part as usize == index)
	}

	/// Whether it holds too much that `live` bytes of records are no longer.
	pub(super) fn is_worn(&self, live: u64) -> bool {
		self.parts.iter().map(|part| part.bytes).sum::<u64>()
			> live + live / 2 + Self::WASTE
	}
}

impl RuntimeCopy {
	/// The scope an app asks for beside the account's space for the package, a
	/// part being a file of the account's before the record in that space names
	/// it.
	pub const SCOPE: &'static str = "blob:application/json";

	/// The copy kept in `space`, an account's repo in its space for the
	/// package.
	pub fn new(space: Pds) -> Self { Self { space } }

	/// Every chain there, by the term of its runtime and then by when it was
	/// begun.
	pub async fn chains(&self) -> Result<Vec<CopyChain>> {
		let mut parts = self
			.space
			.list::<RuntimeCopyRecord>()
			.await?
			.into_iter()
			.map(|entry| entry.value)
			.collect::<Vec<_>>();
		parts.sort_by_key(|part| (part.term, part.chain, part.part));
		let mut chains = Vec::<CopyChain>::new();
		for part in parts {
			match chains.last_mut() {
				Some(chain)
					if chain.term() == part.term
						&& chain.parts[0].chain == part.chain =>
				{
					chain.parts.push(part)
				}
				_ => chains.push(CopyChain { parts: vec![part] }),
			}
		}
		chains.retain(CopyChain::is_unbroken);
		chains.xok()
	}

	/// The latest whole copy of a runtime of `term` or before.
	pub async fn latest(&self, term: u64) -> Result<Option<CopyChain>> {
		self.chains()
			.await?
			.into_iter()
			.rev()
			.filter(|chain| chain.term() <= term)
			.find_map(CopyChain::whole)
			.xok()
	}

	/// What `part` holds.
	///
	/// ## Errors
	/// Errors where its file is gone or is no part.
	pub async fn read(&self, part: &RuntimeCopyRecord) -> Result<RuntimePart> {
		let bytes =
			self.space
				.get_blob(&part.content.cid)
				.await?
				.ok_or_else(|| {
					bevyhow!(
						"the file of a runtime's copy is gone from {}",
						self.space.describe()
					)
				})?;
		MediaType::Json.deserialize(&bytes)
	}

	/// The last chain of the runtime of `term`, whole or not.
	pub async fn last(&self, term: u64) -> Result<Option<CopyChain>> {
		self.last_of(term).await.map(|mut chains| chains.pop())
	}

	/// The last whole chain of the runtime of `term`, and the last where that
	/// is another: between them everything any copy of it holds.
	pub(super) async fn last_of(&self, term: u64) -> Result<Vec<CopyChain>> {
		let chains = self
			.chains()
			.await?
			.into_iter()
			.filter(|chain| chain.term() == term)
			.collect::<Vec<_>>();
		let whole = chains
			.iter()
			.rposition(|chain| chain.clone().whole().is_some())
			.unwrap_or(chains.len());
		let last = chains.len().saturating_sub(1);
		chains
			.into_iter()
			.enumerate()
			.filter(|(index, _)| *index == whole || *index == last)
			.map(|(_, chain)| chain)
			.collect::<Vec<_>>()
			.xok()
	}

	/// Copy what the runtime of `term` keeps past `chain`, one after every
	/// other from its start where that is `None`, answering the place the copy
	/// has come to: `read` answers the part after a place
	/// ([`RuntimeRecords::part`]), a plain [`Fn`] since an [`AsyncFn`]'s borrowing
	/// future is not proven `Send` inside a caller's.
	///
	/// ## Errors
	/// Errors where the PDS cannot be reached or refuses a part, those before
	/// it kept, and where another copy goes on with the chain at once.
	pub async fn write<Fut: Future<Output = Result<RuntimePart>>>(
		&self,
		term: u64,
		chain: Option<CopyChain>,
		read: impl Fn(u64) -> Fut,
	) -> Result<u64> {
		let (id, mut parts) = match chain {
			Some(chain) => (chain.id(), chain.parts),
			None => {
				self.space.create_space().await?;
				let last = self.last(term).await?;
				// after the last whatever this device's clock says
				(
					last.map_or_else(Tid::now, |last| Tid::after(last.id())),
					Vec::new(),
				)
			}
		};
		loop {
			if parts.len() >= RuntimePart::MOST {
				bevybail!("the runtime tells of its records without end");
			}
			let after = parts.last().map_or(0, |part| part.place);
			let is_whole = parts.last().is_some_and(|part| part.whole);
			let part = read(after).await?;
			if part.is_whole() && is_whole && part.place() == after {
				break;
			}
			let record = RuntimeCopyRecord {
				term,
				chain: id,
				part: parts.len() as u32,
				place: part.place(),
				line: part.lines().place(part.place()).line,
				whole: part.is_whole(),
				bytes: part.bytes()?,
				content: self
					.space
					.upload_blob(
						MediaType::Json.serialize(&part)?,
						MediaType::Json,
					)
					.await?,
				created_at: Timestamp::now(),
			};
			self.space
				.put_if(
					&Rkeyed::new(record.rkey(), record.clone()),
					Precondition::Absent,
				)
				.await?;
			let is_last = record.whole;
			parts.push(record);
			if is_last {
				break;
			}
		}
		parts.last().map_or(0, |part| part.place).xok()
	}

	/// Remove whatever of the runtime of `term` is older than its last whole
	/// chain, and those before it but for one of a runtime of `left` holding
	/// more than was decided of that.
	pub async fn tidy(&self, term: u64, left: &[LeftRuntime]) -> Result {
		let chains = self.chains().await?;
		let whole = chains
			.iter()
			.rev()
			.filter(|chain| chain.term() == term)
			.find_map(|chain| chain.clone().whole());
		let Some(whole) = whole else {
			return OK;
		};
		let awaited = chains
			.iter()
			.filter(|chain| {
				left.iter().any(|left| {
					left.term == chain.term() && left.place < chain.place()
				})
			})
			.map(CopyChain::id)
			.collect::<Vec<_>>();
		self.remove(|part| match part.term == term {
			true => part.chain < whole.id(),
			false => part.term < term && !awaited.contains(&part.chain),
		})
		.await
	}

	/// Remove every copy, the files they name going with them.
	pub async fn clear(&self) -> Result { self.remove(|_| true).await }

	/// Remove every part `is_gone` says is.
	async fn remove(
		&self,
		is_gone: impl Fn(&RuntimeCopyRecord) -> bool,
	) -> Result {
		let parts = self.space.list::<RuntimeCopyRecord>().await?;
		// from the last, so a chain is never left with a hole in it
		for part in parts.iter().rev().filter(|part| is_gone(&part.value)) {
			self.space
				.delete_record(&RuntimeCopyRecord::COLLECTION, part.uri.rkey())
				.await?;
		}
		OK
	}
}
