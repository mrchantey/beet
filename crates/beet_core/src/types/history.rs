//! [`History`], the places something has been and which it is at.
use crate::prelude::*;

/// Places visited in order and the one being shown, as a browser keeps them:
/// going somewhere lets go of what was ahead, and stepping back or forward
/// moves through what is held.
///
/// ```
/// # use beet_core::prelude::*;
/// let mut history = History::default();
/// history.push("/");
/// history.push("/docs");
/// history.back().xpect_eq(Some(&"/"));
/// history.push("/blog");
/// history.current().xpect_eq(Some(&"/blog"));
/// history.can_go_forward().xpect_false();
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Reflect)]
#[reflect(Default)]
pub struct History<T> {
	/// Each place, oldest first.
	#[reflect(default)]
	pub entries: Vec<T>,
	/// Which of them is shown, of no meaning while there are none.
	#[reflect(default)]
	pub position: u32,
}

impl<T> Default for History<T> {
	fn default() -> Self {
		Self {
			entries: Vec::new(),
			position: 0,
		}
	}
}

impl<T> History<T> {
	/// The most entries kept.
	pub const LIMIT: usize = 100;

	/// A history of one place.
	pub fn new(entry: T) -> Self {
		Self {
			entries: vec![entry],
			position: 0,
		}
	}

	/// Goes to `entry`, letting go of what was ahead, and past
	/// [`LIMIT`](Self::LIMIT) of the oldest.
	pub fn push(&mut self, entry: T) {
		self.entries.truncate(self.position as usize + 1);
		self.entries.push(entry);
		let excess = self.entries.len().saturating_sub(Self::LIMIT);
		self.entries.drain(..excess);
		self.position = self.entries.len() as u32 - 1;
	}

	/// The entry shown.
	pub fn current(&self) -> Option<&T> {
		self.entries.get(self.position as usize)
	}

	/// The entry shown, to be edited in place.
	pub fn current_mut(&mut self) -> Option<&mut T> {
		self.entries.get_mut(self.position as usize)
	}

	/// Whether an entry is behind the one shown.
	pub fn can_go_back(&self) -> bool {
		self.position > 0 && !self.entries.is_empty()
	}

	/// Whether an entry is ahead of the one shown.
	pub fn can_go_forward(&self) -> bool {
		self.position as usize + 1 < self.entries.len()
	}

	/// Steps back, answering the entry then shown, `None` where none is behind.
	pub fn back(&mut self) -> Option<&T> {
		if !self.can_go_back() {
			return None;
		}
		self.position -= 1;
		self.current()
	}

	/// Steps forward, answering the entry then shown, `None` where none is
	/// ahead.
	pub fn forward(&mut self) -> Option<&T> {
		if !self.can_go_forward() {
			return None;
		}
		self.position += 1;
		self.current()
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	/// The oldest go first, and the one shown stays the last pushed.
	#[crate::test]
	fn lets_go_of_the_oldest() {
		let mut history = History::default();
		(0..=History::<usize>::LIMIT).for_each(|page| history.push(page));
		history.entries.len().xpect_eq(History::<usize>::LIMIT);
		history.entries[0].xpect_eq(1);
		history.current().xpect_eq(Some(&History::<usize>::LIMIT));
	}

	/// Neither end is stepped past.
	#[crate::test]
	fn stops_at_its_ends() {
		let mut history = History::default();
		history.back().xpect_none();
		history.can_go_forward().xpect_false();
		history.push("a");
		history.push("b");
		history.forward().xpect_none();
		history.back().xpect_eq(Some(&"a"));
		history.back().xpect_none();
		history.forward().xpect_eq(Some(&"b"));
	}
}
