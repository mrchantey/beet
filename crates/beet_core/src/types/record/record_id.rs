//! [`RecordId`]: which record a [`Record`] is.
use crate::prelude::*;

/// Which record: a named one by collection and key, or an inline one by its
/// place in a scene (see [`Record`]'s module docs). The author is never part
/// of it, as atproto puts an author in the address a record is read through
/// (a public repo's did, a space's member path) and never in the value.
///
/// Written and stored as its name ([`parse`](Self::parse)), so markup binds a
/// named record as `{Record{id:"org.beet.beetmania.todo/self"}}`, or
/// `{Record{id:"org.beet.beetmania.visits"}}` for its `self` record.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Reflect)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(try_from = "SmolStr", into = "SmolStr"))]
#[cfg_attr(feature = "serde", reflect(Serialize, Deserialize))]
pub enum RecordId {
	/// A record of a collection, `org.beet.beetmania.visits/self`.
	Named {
		/// The collection.
		collection: Nsid,
		/// The record key.
		key: Rkey,
	},
	/// A record with no collection of its own, named by where its scene puts
	/// it: `routes/index.md#0/Instance.0>0/org.beet.core#value`.
	Inline {
		/// The document whose scene the place starts in, the one a launch or
		/// a route activated.
		scene: DocPath,
		/// The chain of keys down to it, each after the first entering the
		/// document an instance shows.
		place: Vec<EntityKey>,
	},
}

impl RecordId {
	/// The record keyed `key` of `collection`.
	pub fn named(collection: Nsid, key: Rkey) -> Self {
		Self::Named { collection, key }
	}

	/// The inline record at `place` in `scene`.
	pub fn inline(scene: DocPath, place: Vec<EntityKey>) -> Self {
		Self::Inline { scene, place }
	}

	/// The record [`Display`](core::fmt::Display) wrote: `collection/key` for
	/// a named one, a bare collection its `self` record, a scoped address
	/// ending in [`Record::inline_def`] for an inline one.
	///
	/// ## Errors
	/// Errors when `text` is neither.
	pub fn parse(text: &str) -> Result<Self> {
		if text.contains('#') {
			let address = SceneAddress::parse(text, AddressRoot::Scene)?;
			if address.def() != Some(&Record::inline_def())
				|| !address.field().is_empty()
			{
				bevybail!(
					"`{text}` names no inline record, whose address ends in \
					 `{}`",
					Record::inline_def()
				);
			}
			let scene = address.scene().clone().ok_or_else(|| {
				bevyhow!("the inline record `{text}` names no scene")
			})?;
			return Self::inline(scene, address.place().clone()).xok();
		}
		let (collection, key) = match text.split_once('/') {
			Some((collection, key)) => (collection, Rkey::parse(key)?),
			None => (text, Rkey::SELF),
		};
		let collection = Nsid::parse(collection).map_err(|err| {
			bevyhow!(
				"`{text}` names no record, ie `org.beet.beetmania.visits/self` or \
				 `routes/index.md#0/org.beet.core#value`: {err}"
			)
		})?;
		Self::named(collection, key).xok()
	}

	/// Whether it names a record of no collection.
	pub fn is_inline(&self) -> bool { matches!(self, Self::Inline { .. }) }

	/// The scoped address an inline record is stored under, `None` for a
	/// named one, whose address is its collection and key.
	pub fn target(&self) -> Option<SceneAddress> {
		match self {
			Self::Named { .. } => None,
			Self::Inline { scene, place } => {
				SceneAddress::of_component(Record::inline_def())
					.with_place(place.iter().cloned())
					.with_scene(scene.clone())
					.xsome()
			}
		}
	}
}

impl TryFrom<SmolStr> for RecordId {
	type Error = BevyError;
	fn try_from(text: SmolStr) -> Result<Self> { Self::parse(&text) }
}

impl From<RecordId> for SmolStr {
	fn from(id: RecordId) -> Self { id.to_string().into() }
}

impl core::fmt::Display for RecordId {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		match self {
			Self::Named { collection, key } => write!(f, "{collection}/{key}"),
			Self::Inline { .. } => write!(f, "{}", self.target().unwrap()),
		}
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;

	/// Each kind writes its name and reads it back.
	#[crate::test]
	fn round_trips_through_its_name() {
		for text in [
			"org.beet.beetmania.visits/self",
			"routes/index.md#0/Instance.0>0/org.beet.core#value",
			"main.bsx#kept>0/org.beet.core#value",
		] {
			RecordId::parse(text).unwrap().to_string().xpect_eq(text);
		}
		RecordId::parse("routes/index.md#0/Instance.0>0/org.beet.core#value")
			.unwrap()
			.xpect_eq(RecordId::inline(
				DocPath::parse("routes/index.md").unwrap(),
				vec![
					EntityKey::parse("0/Instance.0").unwrap(),
					EntityKey::ROOT,
				],
			));
	}

	/// An address of anything but the inline record, or no address at all,
	/// is refused.
	#[crate::test]
	fn refuses_what_names_no_record() {
		RecordId::parse("main.bsx#0/org.beet.scene#main")
			.unwrap_err()
			.to_string()
			.xpect_contains("names no inline record");
		RecordId::parse("visits")
			.unwrap_err()
			.to_string()
			.xpect_contains("names no record");
		RecordId::parse("org.beet.beetmania.visits")
			.unwrap()
			.xpect_eq(RecordId::named(
				Nsid::parse("org.beet.beetmania.visits").unwrap(),
				Rkey::SELF,
			));
	}
}
