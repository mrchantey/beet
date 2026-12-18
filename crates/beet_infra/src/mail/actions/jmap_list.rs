//! A Stalwart `List` as it travels over JMAP.
use beet_core::prelude::*;

/// A Stalwart `List` as JMAP carries it: an object keyed by each item's
/// index, `{"0": .., "1": ..}`, never an array. Reads back in index order,
/// so a reader works with a plain slice.
#[derive(Debug, Clone, PartialEq, Deref)]
pub struct JmapList<T>(pub Vec<T>);

impl<T> Default for JmapList<T> {
	fn default() -> Self { Self(Vec::new()) }
}

impl<'de, T: serde::Deserialize<'de>> serde::Deserialize<'de> for JmapList<T> {
	fn deserialize<D: serde::Deserializer<'de>>(
		deserializer: D,
	) -> Result<Self, D::Error> {
		let mut items = HashMap::<SmolStr, T>::deserialize(deserializer)?
			.into_iter()
			.map(|(index, item)| {
				index.parse::<usize>().map(|index| (index, item)).map_err(
					|_| {
						serde::de::Error::custom(format!(
							"a list index is a number, found `{index}`"
						))
					},
				)
			})
			.collect::<Result<Vec<_>, D::Error>>()?;
		items.sort_by_key(|(index, _)| *index);
		Self(items.into_iter().map(|(_, item)| item).collect()).xok()
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	/// Keys sort as numbers, so a tenth item never lands between the first two.
	#[beet_core::test]
	fn reads_in_index_order() {
		value!({ "10": "k", "1": "b", "0": "a", "2": "c" })
			.into_serde::<JmapList<SmolStr>>()
			.unwrap()
			.0
			.xpect_eq(vec![
				SmolStr::new("a"),
				SmolStr::new("b"),
				SmolStr::new("c"),
				SmolStr::new("k"),
			]);
	}

	/// An array is not the wire's shape, so it is refused rather than guessed.
	#[beet_core::test]
	fn refuses_an_array() {
		value!(["a"]).into_serde::<JmapList<SmolStr>>().xpect_err();
	}
}
