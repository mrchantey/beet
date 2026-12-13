//! [`AutomergeFiles`]: the structured files a branch holds as Automerge.
use crate::prelude::*;

/// `org.beet.core#automergeFiles`, authored in an entry document: the
/// structured files of its package that its branch holds as Automerge
/// documents, so two devices or two members editing one merge rather than
/// one replacing the other. A held file keeps its path and its format in the
/// source directory, the branch's blob alone being Automerge, so a push
/// applies the file as a change on the heads it last synced at and a pull
/// writes the document's projection back in the file's format.
///
/// Only a structured format is held: printing an edited document back to a
/// text format is out of scope, so a held markup file is refused. A file the
/// branch already holds as Automerge stays held without a declaration.
///
/// ```html
/// <AutomergeFiles paths={["themes/*.json", "board.toml"]}/>
/// ```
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
#[reflect(Component, Default, LexiconDef, Serialize, Deserialize, SceneMeta)]
pub struct AutomergeFiles {
	/// Patterns in `.gitignore`'s grammar, relative to the package's root.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	#[reflect(default)]
	pub paths: Vec<SmolStr>,
}

/// One declaration per entry, hoisted whole onto its scene.
impl SceneMeta for AutomergeFiles {
	fn apply(cx: &mut SceneMetaContext) -> Result {
		let declared = cx.get::<Self>()?.clone();
		if cx.world.entity(cx.meta).contains::<Self>() {
			return Err(cx.error("`AutomergeFiles` is declared twice"));
		}
		cx.insert_meta(declared);
		Ok(())
	}
}
