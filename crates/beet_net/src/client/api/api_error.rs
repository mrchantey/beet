use crate::prelude::*;
use beet_core::prelude::*;

/// A product's refusal, or its silence.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{product} `{action}`: {failure}")]
pub struct ApiError {
	/// The product called, ie `trello`.
	pub product: SmolStr,
	/// What it was asked, as [`ApiClient::send`] was told.
	pub action: SmolStr,
	/// What it said.
	pub failure: ApiFailure,
}

/// What a product's refusal says, as its [`ReplyReader`] read it.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ApiFailure {
	/// What the refusal means.
	pub kind: ApiFailureKind,
	/// The http status, zero where no reply came.
	pub status: u16,
	/// The vendor's own code, a number as its digits, empty where it has none.
	pub code: SmolStr,
	/// The vendor's explanation, empty where it gave none.
	pub message: String,
	/// The argument the vendor blames, ie `email`.
	pub field: Option<SmolStr>,
	/// When the vendor says to ask again.
	pub retry_at: Option<Timestamp>,
}

impl ApiFailure {
	/// A failure of `kind` explained by `message`.
	pub fn new(kind: ApiFailureKind, message: impl Into<String>) -> Self {
		Self {
			kind,
			message: message.into(),
			..default()
		}
	}

	/// When `headers` say to ask again: their `Retry-After`, in seconds or as
	/// a date (RFC 9110 §10.2.3).
	pub fn retry_after(headers: &HeaderMap) -> Option<Timestamp> {
		let value = headers.first_raw("retry-after")?.trim();
		match value.parse::<u64>() {
			Ok(secs) => (Timestamp::now() + Duration::from_secs(secs)).xsome(),
			Err(_) => Timestamp::parse_http_date(value),
		}
	}
}

impl core::fmt::Display for ApiFailure {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		write!(f, "{}", self.kind)?;
		match (self.status, self.code.as_str()) {
			(0, "") => {}
			(0, code) => write!(f, " ({code})")?,
			(status, "") => write!(f, " ({status})")?,
			(status, code) => write!(f, " ({status} {code})")?,
		}
		if !self.message.is_empty() {
			write!(f, ": {}", self.message)?;
		}
		if let Some(field) = &self.field {
			write!(f, ", at `{field}`")?;
		}
		if let Some(retry_at) = &self.retry_at {
			write!(f, ", ask again at {}", retry_at.format_iso8601_secs())?;
		}
		Ok(())
	}
}

/// What a refusal means, whichever vendor it came from.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ApiFailureKind {
	/// The credential was refused.
	Unauthorized,
	/// The credential lacks a grant that the message names.
	MissingScope,
	/// The credential is good and may not do this, the cause being its
	/// owner's to settle or not stated.
	Forbidden,
	/// There is no such item, or none this credential may know of.
	NotFound,
	/// The item moved on, or already exists.
	Conflict,
	/// Refused for pace, so waiting helps.
	Throttled,
	/// A day's or a month's allowance is spent, so it is never retried.
	QuotaSpent,
	/// The page or change cursor lapsed.
	CursorExpired,
	/// The request is wrong, or an answer was not of the shape expected.
	Invalid,
	/// Down, or still busy with an earlier request under the same key.
	Unavailable,
	/// Sent, never answered, and unsafe to send again. It may have happened.
	OutcomeUnknown,
	/// None of these: read the code.
	#[default]
	Unknown,
}

impl core::fmt::Display for ApiFailureKind {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		match self {
			Self::Unauthorized => "the credential was refused",
			Self::MissingScope => "the credential lacks a scope",
			Self::Forbidden => "forbidden",
			Self::NotFound => "not found",
			Self::Conflict => "conflict",
			Self::Throttled => "throttled",
			Self::QuotaSpent => "the quota is spent",
			Self::CursorExpired => "the cursor expired",
			Self::Invalid => "invalid",
			Self::Unavailable => "unavailable",
			Self::OutcomeUnknown => "the outcome is unknown",
			Self::Unknown => "refused",
		}
		.xmap(|text| f.write_str(text))
	}
}
