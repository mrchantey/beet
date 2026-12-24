use crate::prelude::*;
use beet_core::prelude::*;

/// The nodes a watch has reported and the text each held, which says what
/// changed between two looks at a page: how a provider that looks again answers
/// [`PageProvider::watch`].
#[derive(Debug, Default)]
pub struct WatchedNodes(HashMap<NodeRef, String>);

impl WatchedNodes {
	/// What changed since the last look, now that these nodes match, in their
	/// order. A node no longer among them is forgotten, so one that returns is
	/// added again.
	pub fn look(&mut self, seen: Vec<(NodeRef, String)>) -> Vec<PageChange> {
		let last = core::mem::take(&mut self.0);
		let changes = seen
			.iter()
			.filter_map(|(node, text)| match last.get(node) {
				None => Some(PageChange::Added(node.clone())),
				Some(last) if last != text => {
					Some(PageChange::TextChanged(node.clone()))
				}
				Some(_) => None,
			})
			.collect();
		self.0 = seen.into_iter().collect();
		changes
	}
}

#[cfg(test)]
mod test {
	use super::*;

	#[beet_core::test]
	fn reports_what_changed() {
		let node = |id: &str| NodeRef::new(id);
		let seen = |nodes: &[(&str, &str)]| {
			nodes
				.iter()
				.map(|(id, text)| (node(id), text.to_string()))
				.collect::<Vec<_>>()
		};
		let mut watched = WatchedNodes::default();
		watched
			.look(seen(&[("a", "one"), ("b", "two")]))
			.xpect_eq(vec![
				PageChange::Added(node("a")),
				PageChange::Added(node("b")),
			]);
		watched
			.look(seen(&[("a", "one"), ("b", "two")]))
			.xpect_empty();
		watched
			.look(seen(&[("b", "changed")]))
			.xpect_eq(vec![PageChange::TextChanged(node("b"))]);
		// one that left and came back is added again
		watched
			.look(seen(&[("a", "one"), ("b", "changed")]))
			.xpect_eq(vec![PageChange::Added(node("a"))]);
	}
}
