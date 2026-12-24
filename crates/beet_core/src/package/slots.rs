//! [`Slots`], what a document takes besides its props.
use crate::prelude::*;

/// `org.beet.core#slots`, on scene meta: the name of each slot the document
/// offers an instance's children, `default` for the unnamed one, sorted and
/// each once. Beside its [`DocumentSchema`], so what an instance may pass is read
/// off the record with no body fetched.
///
/// A slot inside a `<template>` belongs to that template's own instances, so
/// it is left out.
#[derive(
	Debug,
	Default,
	Clone,
	PartialEq,
	Eq,
	Component,
	Reflect,
	LexiconDef,
	Serialize,
	Deserialize,
)]
#[reflect(Component, Default, LexiconDef, Serialize, Deserialize)]
pub struct Slots(pub Vec<SmolStr>);

impl Slots {
	/// Add `name`, once.
	pub fn insert(&mut self, name: impl Into<SmolStr>) {
		let name = name.into();
		if let Err(index) = self.0.binary_search(&name) {
			self.0.insert(index, name);
		}
	}
}

impl SceneMeta for SlotTarget {
	fn apply(cx: &mut SceneMetaContext) -> Result {
		if !cx.is_held() {
			let name = SmolStr::new(cx.get::<Self>()?.slot_name());
			cx.meta_mut::<Slots>().insert(name);
		}
		Ok(())
	}
}
