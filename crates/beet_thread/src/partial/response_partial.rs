use crate::prelude::*;
use beet_core::prelude::*;

/// Represents a section or a whole of a response,
/// unifying both streaming and non-streaming transports
/// for model responses.
#[derive(Debug, Clone, PartialEq)]
pub struct ResponsePartial {
	pub response_id: String,
	/// whether the response was stored, enabling usage of
	/// `previous_response_id` in the next request.
	pub response_stored: bool,
	/// The model that wrote it, where the provider names one other than the
	/// model asked, ie the one a refused request was retried on.
	pub model_slug: Option<SmolStr>,
	pub status: ResponseStatus,
	pub token_usage: Option<TokenUsage>,
	/// list of posts in this partial
	pub posts: Vec<PostPartial>,
}

impl ResponsePartial {
	pub fn is_final(&self) -> bool {
		matches!(
			self.status,
			ResponseStatus::Completed
				| ResponseStatus::Failed { .. }
				| ResponseStatus::Cancelled
		)
	}
	pub fn take_posts(&mut self) -> Vec<PostPartial> {
		std::mem::take(&mut self.posts)
	}
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ResponseStatus {
	Created,
	Queued,
	InProgress,
	Completed,
	Failed {
		code: Option<String>,
		message: Option<String>,
	},
	Incomplete(Option<String>),
	Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TokenUsage {
	/// The number of input tokens used to generate the response.
	pub input_tokens: u32,
	/// The number of output tokens generated.
	pub output_tokens: u32,
	/// The total number of tokens used.
	pub total_tokens: u32,
	/// The number of input tokens that were served from cache.
	pub cached_input_tokens: Option<u32>,
	/// The number of output tokens attributed to reasoning.
	pub reasoning_tokens: Option<u32>,
}
