//! What a provider needs to have its own block back, see [`PostReplay`].
use crate::prelude::*;
use beet_core::prelude::*;

/// What the provider of a [`Reasoning`] or [`ModelChanged`] needs to have it
/// back on a later request: opaque to every
/// other provider and view, which read the post's other fields alone.
///
/// Reasoning answers what its model had read, so it stands only behind that
/// same prefix: once a post before it is edited, deleted or folded away by a
/// compaction, or a tool changes, the [`Self::prefix_digest`] a request comes
/// to no longer matches and the reasoning is not sent. A change of model is
/// sent back wherever it stands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Reflect)]
#[reflect(Serialize, Deserialize)]
pub struct PostReplay {
	/// The provider that wrote it.
	pub provider_slug: SmolStr,
	/// The model the request asked, the only one it is sent back to. Another
	/// may have written it, where the one asked refused ([`ModelChanged`]).
	pub requested_model_slug: SmolStr,
	/// The digest of all that had been sent and answered before it.
	pub prefix_digest: SmolStr,
	/// The block exactly as the provider wrote it.
	pub block: Value,
}

impl LoadedPost {
	/// What this post's provider needs to have it back, `None` for a post
	/// holding nothing a provider reads back.
	pub fn replay(&self) -> Option<PostReplay> {
		match self.content::<ModelChanged>() {
			Some(change) => change.replay,
			None => self.content::<Reasoning>()?.replay,
		}
	}

	/// Set what this post's provider needs to have it back.
	pub(crate) fn set_replay(&mut self, replay: &PostReplay) -> Result {
		self.set_field("replay", Value::from_serde(replay)?);
		Ok(())
	}

	/// This post with what its provider needs to have it back.
	pub fn with_replay(mut self, replay: &PostReplay) -> Result<Self> {
		self.set_replay(replay)?;
		self.xok()
	}
}
