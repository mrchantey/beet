use crate::prelude::*;
use beet_core::prelude::*;
use bytes::Bytes;

/// Whether a call may be sent again when its answer was lost.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Resend {
	/// Reads, or lands on the same result however often it is sent.
	Safe,
	/// The vendor honors a key the request carries, until then.
	Keyed {
		/// When the vendor forgets the key.
		until: Timestamp,
	},
	/// Would act twice.
	Once {
		/// Where its result would show, ie `look in Sent`, which
		/// [`ApiFailureKind::OutcomeUnknown`] says.
		look: &'static str,
	},
}

impl Resend {
	/// Whether a request sent at `time` cannot act a second time.
	pub fn is_safe_at(&self, time: Timestamp) -> bool {
		match self {
			Self::Safe => true,
			Self::Keyed { until } => time < *until,
			Self::Once { .. } => false,
		}
	}

	/// What to do about an outcome nobody knows.
	pub(super) fn look(&self) -> &'static str {
		match self {
			Self::Once { look } => look,
			_ => "check before sending it again",
		}
	}
}

/// A product's answer to [`ApiClient::send`], its body read whole and its
/// [`ReplyReader`] having found no refusal in it.
///
/// Derefs to its [`ResponseParts`], and [`Debug`] prints the body's length
/// alone.
#[derive(Clone)]
pub struct ApiResponse {
	/// The status and headers.
	pub parts: ResponseParts,
	/// The body, whole.
	pub body: Bytes,
	/// What the request it answers was sent under.
	pub resend: Resend,
	/// The product and action an error reading it names.
	pub(super) product: SmolStr,
	pub(super) action: SmolStr,
}

impl core::ops::Deref for ApiResponse {
	type Target = ResponseParts;
	fn deref(&self) -> &Self::Target { &self.parts }
}

impl core::fmt::Debug for ApiResponse {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.debug_struct("ApiResponse")
			.field("product", &self.product)
			.field("action", &self.action)
			.field("status", &self.parts.status)
			.field("body_len", &self.body.len())
			.field("resend", &self.resend)
			.finish_non_exhaustive()
	}
}

impl ApiResponse {
	/// The `T` the body holds, an empty body reading as `null`.
	///
	/// ## Errors
	/// Errors with an [`ApiError`] saying where the body does not fit and
	/// never quoting it: [`ApiFailureKind::Invalid`] for a [`Resend::Safe`]
	/// call, and [`ApiFailureKind::OutcomeUnknown`] for any other, which did
	/// happen.
	pub fn json<T: DeserializeOwned>(&self) -> Result<T> {
		let body = match self.body.trim_ascii().is_empty() {
			true => b"null".as_slice(),
			false => self.body.as_ref(),
		};
		json_ext::from_slice::<T>(body).map_err(|err| {
			let place = Self::place(&err);
			self.error(match self.resend {
				Resend::Safe => ApiFailure::new(
					ApiFailureKind::Invalid,
					format!("the answer does not read: {place}"),
				),
				resend => ApiFailure::new(
					ApiFailureKind::OutcomeUnknown,
					format!(
						"it was done, and the answer does not read: {place}: {}",
						resend.look()
					),
				),
			})
			.into()
		})
	}

	/// The error `failure` is, naming the call this answers.
	pub(super) fn error(&self, failure: ApiFailure) -> ApiError {
		ApiError {
			product: self.product.clone(),
			action: self.action.clone(),
			failure: ApiFailure {
				status: self.parts.status.as_u16(),
				..failure
			},
		}
	}

	/// Where `err` found json that does not fit: the path, line and column,
	/// without the message, which quotes the value there.
	fn place(err: &BevyError) -> String {
		let Some(err) = err.downcast_ref::<JsonError>() else {
			return "it is not utf8 json".into();
		};
		let position = format!("line {} column {}", err.line, err.column);
		let (path, message) = err
			.message
			.strip_prefix('`')
			.and_then(|rest| rest.split_once("`: "))
			.unwrap_or(("", &err.message));
		[
			Some(path).filter(|path| !path.is_empty()),
			// names a field of ours, where the others name a value of theirs
			Some(message).filter(|text| text.starts_with("missing field")),
			Some(position.as_str()),
		]
		.into_iter()
		.flatten()
		.collect::<Vec<_>>()
		.join(", ")
	}
}

#[cfg(test)]
mod test {
	use super::*;

	#[derive(Debug, Deserialize)]
	#[allow(dead_code)]
	struct Card {
		id: SmolStr,
		votes: u32,
	}

	fn response(body: &'static str, resend: Resend) -> ApiResponse {
		ApiResponse {
			parts: ResponseParts::ok(),
			body: Bytes::from_static(body.as_bytes()),
			resend,
			product: "beetmania".into(),
			action: "add card".into(),
		}
	}

	fn failure(body: &'static str, resend: Resend) -> ApiFailure {
		response(body, resend)
			.json::<Card>()
			.unwrap_err()
			.downcast_ref::<ApiError>()
			.unwrap()
			.failure
			.clone()
	}

	/// A body that does not fit is placed and never quoted, and is invalid
	/// for a read, unknown for a write.
	#[beet_core::test]
	fn places_and_never_quotes() {
		let body = r#"{"id": "one", "votes": "hunter2"}"#;
		let failed = failure(body, Resend::Safe);
		failed.kind.xpect_eq(ApiFailureKind::Invalid);
		failed.status.xpect_eq(200);
		failed
			.message
			.as_str()
			.xpect_contains("votes")
			.xpect_contains("line 1")
			.xnot()
			.xpect_contains("hunter2");
		let failed = failure(body, Resend::Once {
			look: "look at the board",
		});
		failed.kind.xpect_eq(ApiFailureKind::OutcomeUnknown);
		failed
			.message
			.as_str()
			.xpect_contains("look at the board")
			.xnot()
			.xpect_contains("hunter2");
		failure(r#"{"id": "one"}"#, Resend::Safe)
			.message
			.xpect_contains("missing field `votes`");
	}

	/// An empty body is nothing, and a response prints its length alone.
	#[beet_core::test]
	fn reads_an_empty_body() {
		let response = response("", Resend::Safe);
		response.json::<Option<Card>>().unwrap().xpect_none();
		response.status().xpect_eq(StatusCode::OK);
		format!("{response:?}").xpect_contains("body_len: 0");
	}
}
