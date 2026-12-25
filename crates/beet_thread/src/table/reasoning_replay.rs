//! What a provider needs to read reasoning again, see [`ReasoningReplay`].
use crate::prelude::*;
use beet_core::prelude::*;

/// What the provider that wrote a `reasoning` post needs to read it again,
/// the post's `replay` field: opaque to every other provider and view, which
/// read the post's text alone.
///
/// Reasoning answers what its model had read, so it stands only behind that
/// same prefix: once a post before it is edited, deleted or folded away by a
/// compaction, or a tool changes, the [`Self::prefix`] a request comes to no
/// longer matches and the reasoning is not sent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReasoningReplay {
	/// The provider that wrote it.
	pub provider_slug: SmolStr,
	/// The model the request asked, the only one it is sent back to.
	pub model_slug: SmolStr,
	/// The digest of all the model had been sent before it.
	pub prefix: SmolStr,
	/// The block exactly as the provider wrote it.
	pub block: Value,
}

impl Post {
	const REPLAY: &str = "replay";

	/// What this reasoning's provider needs to read it again, `None` for a
	/// post holding nothing a provider reads back.
	pub fn replay(&self) -> Option<ReasoningReplay> {
		self.body()
			.get(Self::REPLAY)
			.ok()?
			.clone()
			.into_serde()
			.ok()
	}

	/// Set what this reasoning's provider needs to read it again.
	pub(crate) fn set_replay(&mut self, replay: &ReasoningReplay) -> Result {
		self.body_mut()
			.insert(Self::REPLAY, Value::from_serde(replay)?);
		Ok(())
	}

	/// This reasoning with what its provider needs to read it again.
	pub fn with_replay(mut self, replay: &ReasoningReplay) -> Result<Self> {
		self.set_replay(replay)?;
		self.xok()
	}
}
