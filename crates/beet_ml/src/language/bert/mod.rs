//! Sentence-similarity Bert (MiniLM family) built on Burn.
//!
//! See [`Bert`] for the model + tokenizer container, read from a store and
//! seeded once from HuggingFace, [`BertHandle`] for an agent's loaded model,
//! [`BertConfig`] for its embedding options, and [`nearest_sentence`] for the
//! action that selects the child sentence most similar to the agent's
//! prompt.
mod backend;
pub use self::backend::*;
mod bert_asset;
pub use self::bert_asset::*;
mod bert_config;
pub use self::bert_config::*;
mod bert_embedding;
pub(crate) use self::bert_embedding::*;
mod bert_model;
pub use self::bert_model::*;
mod nearest_sentence;
pub use self::nearest_sentence::*;
mod pooling;
pub(crate) use self::pooling::*;
mod sentence_steer_target;
pub use self::sentence_steer_target::*;
mod tokenize;
pub(crate) use self::tokenize::*;

use beet_core::prelude::*;

/// An agent's [`Bert`] model, a handle a [`StoreAsset`](crate::prelude::StoreAsset)
/// load fills. [`NearestSentence`] cannot carry it: it requires an
/// `Action<(), Entity>`, and one entity holds at most one action, so it would
/// displace the `Action<(), Outcome>` an agent runs.
#[derive(Debug, Clone, Component, Reflect)]
#[reflect(Component)]
pub struct BertHandle(pub Handle<Bert>);
