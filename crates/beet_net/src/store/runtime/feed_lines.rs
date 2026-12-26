//! [`FeedLines`]: which lines a feed's places are of, and which of them two
//! feeds share.
use beet_core::prelude::*;
use serde::Deserialize;
use serde::Serialize;

/// One place of a [`RecordFeed`](crate::prelude::RecordFeed): a number, and the
/// line it is of, without which two feeds begun from one copy would each have
/// a change at the same number.
#[derive(
	Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize,
)]
pub struct FeedPlace {
	/// The line ([`FeedLine::id`]).
	pub line: Tid,
	/// How far along, past every place of the lines before it.
	pub seq: u64,
}

/// One line of a feed's places.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeedLine {
	/// Its name, which no other line of any feed has.
	pub id: Tid,
	/// The place every one of the line is past.
	pub start: u64,
	/// The last place of it still known here, `None` while it is written.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub end: Option<u64>,
}

/// Every line there was of a feed's places, the last the one written now.
///
/// A partition brought back from a copy lacks whatever came after the copy, so
/// it goes on in a line of its own: two brought back from one copy share the
/// lines up to it and none after.
///
/// ```mermaid
/// flowchart TD
/// 	first["line a, places 1 to 9"] -->|goes on, never copied again| more["line a, places 10 to 12"]
/// 	first -->|brought back from a copy made at 9| next[line b]
/// ```
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// let mut lines = FeedLines::default();
/// let begun = lines.begin(0);
/// // a copy made at the third place, and what it was made of gone on
/// let (mut copy, copied) = (lines.clone(), begun + 3);
/// copy.begin(copied);
/// copy.shared(copied + 1, &lines, begun + 9).xpect_eq(copied);
/// ```
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "Vec<FeedLine>")]
pub struct FeedLines(Vec<FeedLine>);

/// The lines another says there are, refused where they are more than any feed
/// has or of places past any.
impl TryFrom<Vec<FeedLine>> for FeedLines {
	type Error = SmolStr;
	fn try_from(lines: Vec<FeedLine>) -> Result<Self, SmolStr> {
		if lines.len() > Self::MOST {
			return Err("a feed has fewer lines".into());
		}
		let is_place = |place: u64| place <= Self::LAST;
		if !lines
			.iter()
			.all(|line| is_place(line.start) && line.end.is_none_or(is_place))
		{
			return Err("a feed's places end before that".into());
		}
		Ok(Self(lines))
	}
}

impl FeedLines {
	/// How many places a second has.
	const ROOM: u64 = 1 << 20;
	/// The most lines one feed has, each a time it was brought back.
	const MOST: usize = 64;

	/// The last place there may be, what a javascript number holds exactly.
	pub const LAST: u64 = (1 << 53) - 1;

	/// Each line, the first begun first.
	pub fn iter(&self) -> impl DoubleEndedIterator<Item = &FeedLine> {
		self.0.iter()
	}

	/// The line written now, `None` before anything is.
	pub fn last(&self) -> Option<&FeedLine> { self.0.last() }

	/// Whether any of these is one of `lines`.
	pub fn is_any_of(&self, lines: &[Tid]) -> bool {
		self.iter().any(|line| lines.contains(&line.id))
	}

	/// Whether there are as many as there may be.
	pub(super) fn is_full(&self) -> bool { self.0.len() >= Self::MOST }

	/// Begin a line past `seq`, the last place there was, answering where it
	/// starts. The one before is known up to `end`, which is short of `seq`
	/// where it went on from there unlike another did.
	///
	/// That is the second it is begun in, with room for a million changes each
	/// second, under what a javascript number holds exactly, and past whatever
	/// the last came to unknown here.
	pub fn begin_from(&mut self, seq: u64, end: u64) -> u64 {
		if let Some(line) = self.0.last_mut() {
			line.end = Some(end.min(seq));
		}
		let now = u64::try_from(Timestamp::now().secs()).unwrap_or_default();
		let start = (now * Self::ROOM).max(seq + Self::ROOM);
		self.0.push(FeedLine {
			id: Tid::now(),
			start,
			end: None,
		});
		start
	}

	/// [`begin_from`](Self::begin_from), all of the one before being known.
	pub fn begin(&mut self, seq: u64) -> u64 { self.begin_from(seq, seq) }

	/// The place `seq` of these, of no line where none has it or the one it was
	/// written in is not known so far.
	pub fn place(&self, seq: u64) -> FeedPlace {
		FeedPlace {
			line: self
				.iter()
				.rev()
				.find(|line| line.start < seq)
				.filter(|line| line.end.is_none_or(|end| seq <= end))
				.map(|line| line.id)
				.unwrap_or_default(),
			seq,
		}
	}

	/// The last place these, come to `seq`, share with `other`, come to
	/// `other_seq`: zero where they have no line in common.
	pub fn shared(&self, seq: u64, other: &Self, other_seq: u64) -> u64 {
		other
			.iter()
			.rev()
			.find_map(|line| {
				let held = self.0.iter().find(|held| held.id == line.id)?;
				let end = |line: &FeedLine, seq: u64| line.end.unwrap_or(seq);
				end(held, seq).min(end(line, other_seq)).xsome()
			})
			.unwrap_or_default()
	}

	/// The lines what is at `place` came through, the last first, each with
	/// how far along it was left: its own, left at that place, and those
	/// before it. None where the place is of none of these.
	pub(super) fn before(&self, place: &FeedPlace) -> Vec<FeedPlace> {
		let Some(index) = self.0.iter().position(|line| line.id == place.line)
		else {
			return Vec::new();
		};
		let earlier = self.0[..index].iter().rev().map(|line| FeedPlace {
			line: line.id,
			seq: line.end.unwrap_or_default(),
		});
		[*place].into_iter().chain(earlier).collect()
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// Two feeds brought back from one copy share it and nothing after, though
	/// each has a place at the same number.
	#[beet_core::test]
	fn shares_only_what_both_came_through() {
		let mut lines = FeedLines::default();
		let start = lines.begin(0);
		let whole = start + 9;
		let (mut first, mut second) = (lines.clone(), lines.clone());
		let first_seq = first.begin(start + 5) + 3;
		let second_seq = second.begin(start + 7) + 3;
		first
			.shared(first_seq, &second, second_seq)
			.xpect_eq(start + 5);
		second
			.shared(second_seq, &first, first_seq)
			.xpect_eq(start + 5);
		lines.shared(whole, &second, second_seq).xpect_eq(start + 7);
		FeedLines::default().shared(0, &lines, whole).xpect_eq(0);
		first
			.place(first_seq)
			.line
			.xpect_not_eq(second.place(second_seq).line);
		first.place(start + 1).xpect_eq(second.place(start + 1));
		let place = second.place(second_seq);
		second
			.before(&place)
			.xpect_eq(vec![place, lines.place(start + 7)]);
		first.before(&place).xpect_empty();
	}
}
