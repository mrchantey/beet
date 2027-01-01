//! [`PackageDrafts`]: whether a package's production shows its drafts, kept
//! on its package record.
use crate::prelude::*;

/// `org.beet.core#packageDrafts`, hoisted from an entry's [`DraftPolicy`] onto
/// its scene and its package record: whether a production runtime of the
/// package shows its [`draft`](DocMeta::draft) documents, so a release holds
/// them. Absent where no document asks.
#[derive(
	Debug,
	Default,
	Clone,
	Copy,
	PartialEq,
	Eq,
	Component,
	Reflect,
	LexiconDef,
	Serialize,
	Deserialize,
)]
#[reflect(Component, Default, LexiconDef, PackageMeta, Serialize, Deserialize)]
pub struct PackageDrafts {
	/// Whether a production runtime shows them.
	pub in_production: bool,
}

impl SceneMeta for DraftPolicy {
	fn apply(cx: &mut SceneMetaContext) -> Result {
		if cx
			.body_get::<Self>(cx.key)?
			.is_some_and(|policy| policy.in_production)
		{
			cx.meta_mut::<PackageDrafts>().in_production = true;
		}
		OK
	}
}

impl PackageMeta for PackageDrafts {
	fn apply(cx: &mut PackageMetaContext) -> Result {
		if cx
			.carrying::<Self>()?
			.iter()
			.any(|(_, drafts)| drafts.in_production)
		{
			cx.meta_mut::<Self>().in_production = true;
		}
		OK
	}
}
