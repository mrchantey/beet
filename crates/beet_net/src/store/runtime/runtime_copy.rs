//! [`RuntimeCopy`]: the copy a runtime keeps at a user's own PDS of the records
//! it keeps for them.
use crate::prelude::*;
use beet_core::prelude::*;

/// The copy of what a runtime keeps for one account, in the account's own space
/// for the package at its PDS ([`SnapshotRecord`]), so the runtime's provider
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
/// unchanged account costs nothing.
#[derive(Clone)]
pub struct RuntimeCopy {
	/// The account's repo in its space for the package.
	space: Pds,
}

/// One chain of a [`RuntimeCopy`], its parts in order.
#[derive(Debug, Clone, PartialEq)]
pub struct CopyChain {
	parts: Vec<SnapshotRecord>,
}

impl CopyChain {
	/// How much of a chain may have changed since beside half of what the
	/// account keeps, before another is begun.
	const WASTE: u64 = 256 * 1024;

	/// The term of the runtime it is of.
	pub fn term(&self) -> u64 { self.parts[0].term }
	/// Its parts, first to last.
	pub fn parts(&self) -> &[SnapshotRecord] { &self.parts }
	/// The place it comes to.
	pub fn place(&self) -> u64 {
		self.parts.last().map_or(0, |part| part.place)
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
	fn is_worn(&self, live: u64) -> bool {
		self.parts.iter().map(|part| part.bytes).sum::<u64>()
			> live + live / 2 + Self::WASTE
	}
}

impl RuntimeCopy {
	/// How long what a runtime keeps may go uncopied, and so what is lost
	/// where it vanishes with every device that knew of it.
	pub const EVERY: Duration = Duration::from_hours(1);

	/// The copy kept in `space`, an account's repo in its space for the
	/// package.
	pub fn new(space: Pds) -> Self { Self { space } }

	/// Every chain there, by the term of its runtime and then by when it was
	/// begun.
	pub async fn chains(&self) -> Result<Vec<CopyChain>> {
		let mut parts = self
			.space
			.list::<SnapshotRecord>()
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
	pub async fn read(&self, part: &SnapshotRecord) -> Result<RuntimePart> {
		let bytes =
			self.space.get_blob(&part.content.cid).await?.ok_or_else(|| {
				bevyhow!(
					"the file of a runtime's copy is gone from {}",
					self.space.describe()
				)
			})?;
		MediaType::Json.deserialize(&bytes)
	}

	/// Copy what the runtime of `term` keeps and is not there yet, answering
	/// the place the copy has come to: `read` answers the part after a place
	/// ([`RuntimeRecords::part`]) and the bytes of all there is.
	///
	/// ## Errors
	/// Errors where the PDS cannot be reached or refuses a part, those before
	/// it kept, and where another copy is made at once.
	pub async fn write(
		&self,
		term: u64,
		read: impl AsyncFn(u64) -> Result<(RuntimePart, u64)>,
	) -> Result<u64> {
		let mut chains = self.chains().await?;
		chains.retain(|chain| chain.term() == term);
		let mut parts = chains.pop().map(|chain| chain.parts).unwrap_or_default();
		let after = parts.last().map_or(0, |part| part.place);
		let mut next = read(after).await?;
		if (CopyChain {
			parts: parts.clone(),
		})
		.is_worn(next.1)
		{
			parts.clear();
			next = read(0).await?;
		}
		if parts.is_empty() {
			self.space.create_space().await?;
		}
		let chain = parts.first().map_or_else(Tid::now, |part| part.chain);
		loop {
			let after = parts.last().map_or(0, |part| part.place);
			let is_whole = parts.last().is_some_and(|part| part.whole);
			let part = next.0;
			if part.is_whole() && is_whole && part.place() == after {
				break;
			}
			let record = SnapshotRecord {
				term,
				chain,
				part: parts.len() as u32,
				place: part.place(),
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
			next = read(parts.last().map_or(0, |part| part.place)).await?;
		}
		// what this one replaces, now that it is whole
		self.remove(|part| part.term == term && part.chain != chain)
			.await?;
		parts.last().map_or(0, |part| part.place).xok()
	}

	/// Remove every part `is_gone` says is.
	pub async fn remove(
		&self,
		is_gone: impl Fn(&SnapshotRecord) -> bool,
	) -> Result {
		let parts = self.space.list::<SnapshotRecord>().await?;
		// from the last, so a chain is never left with a hole in it
		for part in parts.iter().rev().filter(|part| is_gone(&part.value)) {
			self.space
				.delete_record(&SnapshotRecord::COLLECTION, part.uri.rkey())
				.await?;
		}
		OK
	}
}
