//! [`NetworkState`], what a network's user chose to see.
use crate::prelude::*;

/// What a [`NetworkView`]'s user chose to see, each thing named by its key:
/// a node's name as a slug (`ada-lee`), a link's ends and kind
/// (`ada-lee~knows~bo`) and a group's field and value (`street:harbor`).
///
/// A document takes it as a prop, so [`RequestProps`] makes it the page's
/// address and a link opens the same view, ie `?view.select=ada-lee`.
#[derive(
	Debug,
	Default,
	Clone,
	PartialEq,
	Eq,
	Reflect,
	serde::Serialize,
	serde::Deserialize,
)]
#[reflect(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct NetworkState {
	/// The node or link whose detail is shown, or the links from one group
	/// to another.
	pub select: SmolStr,
	/// The groups shown as their members.
	pub open: Vec<SmolStr>,
	/// The one node shown with its direct neighbors alone.
	pub around: SmolStr,
	/// The node imagined gone, to see what is no longer connected.
	pub without: SmolStr,
}

impl NetworkState {
	/// This with `key` selected, or nothing where it already is.
	pub fn selecting(&self, key: &str) -> Self {
		Self {
			select: match self.select == key {
				true => default(),
				false => key.into(),
			},
			..self.clone()
		}
	}

	/// This with the group `key` opened, or closed where it is open.
	pub fn toggling(&self, key: &str) -> Self {
		let mut next = self.clone();
		match next.open.iter().position(|open| open == key) {
			Some(index) => {
				next.open.remove(index);
			}
			None => next.open.push(key.into()),
		}
		next
	}

	/// This with the node `key` and its neighbors shown alone, or everything
	/// where `key` is empty.
	pub fn around(&self, key: &str) -> Self {
		Self {
			around: key.into(),
			..self.clone()
		}
	}

	/// This with the node `key` imagined gone, or none where it is empty.
	pub fn without(&self, key: &str) -> Self {
		Self {
			without: key.into(),
			..self.clone()
		}
	}
}

impl From<&NetworkState> for Value {
	/// The state as its prop holds it.
	fn from(state: &NetworkState) -> Self {
		let open = state.open.iter().map(|open| Value::Str(open.clone()));
		value!({
			"select": state.select.clone(),
			"open": Value::List(open.collect()),
			"around": state.around.clone(),
			"without": state.without.clone(),
		})
	}
}
