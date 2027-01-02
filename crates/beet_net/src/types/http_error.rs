//! HTTP error type for request/response handling.
//!
//! This module provides [`HttpError`], an error type designed for HTTP-style
//! request handling that includes a status code and message, and the
//! [`FailureReport`] an internal error carries to whoever answers for it.
//!
//! # Security
//!
//! An internal error answers its client with one message whatever went wrong
//! ([`HttpError::INTERNAL_MESSAGE`]), and its report is logged on the server.

use super::*;
use beet_core::prelude::*;
use bevy::ecs::system::RegisteredSystemError;
use bevy::ecs::system::RunSystemError;
use bevy::platform::sync::Arc;
use bevy::platform::sync::atomic::AtomicBool;
use bevy::platform::sync::atomic::Ordering;

/// A non-200 response from an HTTP request.
///
/// The message *will be* returned to the client, so ensure that no sensitive
/// information is included. A [`ParamError`] is a `400` carrying its message;
/// any other [`BevyError`] is an internal error, answered with an opaque
/// message and reported through its [`FailureReport`], see
/// [`from_opaque`](Self::from_opaque).
#[derive(Debug, Clone)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct HttpError {
	/// The HTTP status code.
	pub status_code: StatusCode,
	/// The error message.
	pub message: String,
	/// An internal error's unredacted report, which never leaves the process.
	#[cfg_attr(feature = "serde", serde(skip))]
	pub report: Option<FailureReport>,
}

impl HttpError {
	/// What a client is told of an internal error, whose report may hold a path
	/// on the server's disk.
	pub const INTERNAL_MESSAGE: &str = "This can't be shown, something went wrong on the server. Its log says \
		 what.";

	/// Creates an [`HttpError`] with the given status code and an empty message.
	pub fn from_status(status_code: StatusCode) -> Self {
		Self::new(status_code, String::new())
	}

	/// Creates a new [`HttpError`] with the given status code and message.
	pub fn new(status_code: StatusCode, message: impl Into<String>) -> Self {
		Self {
			message: message.into(),
			status_code,
			report: None,
		}
	}

	/// Creates a 404 Not Found error.
	pub fn not_found() -> Self { Self::from_status(StatusCode::NOT_FOUND) }

	/// Creates a 400 Bad Request error with the given message.
	pub fn bad_request(message: impl Into<String>) -> Self {
		Self::new(StatusCode::BAD_REQUEST, message)
	}

	/// Creates a 500 Internal Server Error carrying `report` as its
	/// [`FailureReport`], its client told the
	/// [`INTERNAL_MESSAGE`](Self::INTERNAL_MESSAGE) alone.
	pub fn internal_error(report: impl Into<String>) -> Self {
		Self {
			status_code: StatusCode::INTERNAL_SERVER_ERROR,
			message: Self::INTERNAL_MESSAGE.into(),
			report: Some(FailureReport::new(report)),
		}
	}

	/// What went wrong, for whoever answers for it here: an internal error's
	/// report, which may hold a path on this machine's disk, else the message.
	pub fn reason(&self) -> String {
		match &self.report {
			Some(report) => report.to_string(),
			None => self.message.clone(),
		}
	}

	/// What `error` is for whoever answers for it here: the
	/// [`reason`](Self::reason) of an internal error, else its own words.
	pub fn reason_of(error: &BevyError) -> String {
		match CloneError::find::<Self>(error) {
			Some(error) if error.report.is_some() => error.reason(),
			_ => error.to_string(),
		}
	}

	/// What `error` answers its requester with, `None` for a failure of the
	/// server's own: an [`HttpError`] is itself, a [`ParamError`], a request
	/// param the caller got wrong, a `400` carrying its message, a
	/// `PdsRefusal` the status and reason a PDS gave, and a
	/// `BackgroundUnagreed`, what an account has yet to agree to, a `403` saying
	/// so, as is a `HostRefusal`. Each is found however it was shared ([`CloneError`]), ie by the template build it failed.
	pub fn find(error: &BevyError) -> Option<Self> {
		CloneError::find::<HttpError>(error)
			.cloned()
			.or_else(|| {
				CloneError::find::<ParamError>(error)
					.map(|param| Self::bad_request(param.to_string()))
			})
			.or_else(|| Self::refused(error))
			.or_else(|| Self::unasked(error))
	}

	/// Whether `error` refuses its requester, who would be refused again asking
	/// the same: any answer of the `400`s but one saying to ask later. What is
	/// no answer to a requester is a failure, and may pass.
	pub fn is_refusal(error: &BevyError) -> bool {
		Self::find(error).is_some_and(|error| {
			error.status_code.is_client_error()
				&& ![StatusCode::REQUEST_TIMEOUT, StatusCode::TOO_MANY_REQUESTS]
					.contains(&error.status_code)
		})
	}

	/// What an account has yet to let its package do or its host refuses it,
	/// told to whoever asked that.
	fn unasked(error: &BevyError) -> Option<Self> {
		cfg_if! {
			if #[cfg(feature = "json")] {
				if let Some(refusal) = crate::prelude::HostRefusal::of(error) {
					return Self::new(refusal.status(), refusal.to_string())
						.xsome();
				}
				CloneError::find::<crate::prelude::BackgroundUnagreed>(error)
					.map(|unasked| {
						Self::new(StatusCode::FORBIDDEN, unasked.to_string())
					})
			} else {
				let _ = error;
				None
			}
		}
	}

	/// Converts a [`BevyError`] into an [`HttpError`], the one it answers its
	/// requester with ([`find`](Self::find)), else an
	/// [`internal_error`](Self::internal_error) reporting the error with its
	/// cause ([`ErrorReport`]).
	pub fn from_opaque(error: impl Into<BevyError>) -> Self {
		let error = error.into();
		Self::find(&error).unwrap_or_else(|| {
			Self::internal_error(ErrorReport::new(&error).to_string())
		})
	}

	/// `answer` as an xrpc method gives it: a failure told as json, its `error`
	/// named for its status and its `message` saying why, never where in the
	/// source it was raised, the one form a PDS proxying the call hands on to
	/// whoever made it.
	#[cfg(feature = "json")]
	pub async fn answer_xrpc(answer: Result<Response>) -> Response {
		let error = match answer {
			Ok(answer)
				if answer.status().is_ok()
					|| answer
						.parts
						.headers
						.first_raw("content-type")
						.is_some_and(|media| {
							media.starts_with("application/json")
						}) =>
			{
				return answer;
			}
			Ok(answer) => answer.into_error().await,
			Err(err) => Self::from_opaque(err),
		};
		let name = match error.status_code {
			StatusCode::UNAUTHORIZED => "AuthenticationRequired",
			StatusCode::FORBIDDEN => "Forbidden",
			StatusCode::NOT_FOUND => "NotFound",
			StatusCode::TOO_MANY_REQUESTS => "RateLimitExceeded",
			StatusCode::SERVICE_UNAVAILABLE => "NotEnoughResources",
			status if status.is_server_error() => "InternalServerError",
			_ => "InvalidRequest",
		};
		let message = BevyhowError::unlocated(&error.message);
		let mut answer = Response::from_status_body(
			error.status_code,
			value!({
				"error": name,
				"message": (match message.is_empty() {
					true => error.status_code.message().to_string(),
					false => message,
				})
			})
			.to_json_string(),
			MediaType::Json,
		);
		answer.parts.report = error.report;
		answer
	}

	/// This error saying what the xrpc failure its body is says
	/// ([`answer_xrpc`](Self::answer_xrpc)), itself where that is none.
	#[cfg(feature = "json")]
	pub fn from_xrpc(mut self) -> Self {
		if let Some(message) =
			Value::parse_json(&self.message).ok().and_then(|body| {
				body["message"].as_str().ok().map(ToString::to_string)
			}) {
			self.message = message;
		}
		self
	}

	/// What a PDS in this process refused, told to whoever asked.
	fn refused(error: &BevyError) -> Option<Self> {
		cfg_if! {
			if #[cfg(feature = "dag_cbor")] {
				CloneError::find::<crate::prelude::PdsRefusal>(error).map(
					|refusal| {
						Self::new(refusal.status, refusal.message.clone())
					},
				)
			} else {
				let _ = error;
				None
			}
		}
	}
}

/// An internal error's unredacted report, riding its `500` (an [`HttpError`],
/// then its [`Response`]'s parts) to whoever answers for the failure, and
/// reported exactly once.
///
/// Whose failure it is depends on who asked. A local command's caller is the
/// operator, so the CLI [`claim`](Self::claim)s the report and prints it as
/// the command's one failure report. A remote client gets the message
/// instead, which says nothing of it, so nothing claims the report and it is
/// logged at `ERROR` when its last copy drops, ie once the response is sent.
#[derive(Clone)]
pub struct FailureReport(Arc<FailureReportInner>);

/// The shared half of a [`FailureReport`], logging an unclaimed report on drop.
struct FailureReportInner {
	text: String,
	claimed: AtomicBool,
}

impl FailureReport {
	/// A report of `text`, logged on drop unless claimed.
	pub fn new(text: impl Into<String>) -> Self {
		Self(Arc::new(FailureReportInner {
			text: text.into(),
			claimed: AtomicBool::new(false),
		}))
	}

	/// Answer for this failure: the report the first time, after which no
	/// copy logs it, and `None` once claimed.
	pub fn claim(&self) -> Option<&str> {
		(!self.0.claimed.swap(true, Ordering::AcqRel))
			.then_some(self.0.text.as_str())
	}
}

impl Drop for FailureReportInner {
	fn drop(&mut self) {
		if !*self.claimed.get_mut() {
			error!("Internal Error: {}", self.text);
		}
	}
}

impl core::fmt::Display for FailureReport {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.write_str(&self.0.text)
	}
}

impl core::fmt::Debug for FailureReport {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.debug_tuple("FailureReport").field(&self.0.text).finish()
	}
}

impl core::error::Error for HttpError {}

/// The status and what its client is told, so it says no more wherever it is
/// shown: what went wrong is the [`reason`](HttpError::reason).
impl core::fmt::Display for HttpError {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		if self.message.is_empty() {
			write!(f, "{}", self.status_code)
		} else {
			write!(f, "{}: {}", self.status_code, self.message)
		}
	}
}
impl From<BevyError> for HttpError {
	fn from(err: BevyError) -> HttpError { Self::from_opaque(err) }
}
impl From<RunSystemError> for HttpError {
	fn from(err: RunSystemError) -> HttpError {
		Self::internal_error(err.to_string())
	}
}
impl<In, Out> From<RegisteredSystemError<In, Out>> for HttpError
where
	In: 'static + SystemInput,
	Out: 'static,
{
	fn from(err: RegisteredSystemError<In, Out>) -> HttpError {
		Self::from_opaque(err)
	}
}

#[cfg(all(feature = "serde", feature = "std"))]
impl From<serde_urlencoded::de::Error> for HttpError {
	fn from(err: serde_urlencoded::de::Error) -> HttpError {
		Self::from_opaque(err)
	}
}

/// Tells the caller the message, never where in the source it was raised.
impl From<HttpError> for Response {
	fn from(error: HttpError) -> Response {
		let mut message = BevyhowError::unlocated(&error.message);
		if error.message.ends_with('\n') && !message.is_empty() {
			message.push('\n');
		}
		let mut response = if message.is_empty() {
			Response::from_status(error.status_code)
		} else {
			Response::from_status_body(
				error.status_code,
				message.as_bytes(),
				MediaType::Text,
			)
		};
		response.parts.report = error.report;
		response
	}
}

#[cfg(test)]
mod test {
	use crate::prelude::*;
	use beet_core::prelude::*;

	#[derive(Reflect)]
	#[allow(dead_code)]
	struct ServeParams {
		port: u16,
	}

	/// The status of the response a failed parse of `args` answers.
	fn parse_status(args: &str) -> StatusCode {
		Request::from_cli_str(args)
			.parse_params::<ServeParams>()
			.err()
			.unwrap()
			.xmap(Response::from)
			.status()
	}

	/// A param the caller got wrong, missing or malformed, is their error, so
	/// a CLI exits with its usage code rather than an internal error's.
	#[beet_core::test]
	fn param_errors_are_bad_requests() {
		parse_status("").xpect_eq(StatusCode::BAD_REQUEST);
		parse_status("--port=abc").xpect_eq(StatusCode::BAD_REQUEST);
		StatusCode::BAD_REQUEST.to_process_exit_code().xpect_eq(64);
		HttpError::from_opaque(bevyhow!("disk on fire"))
			.status_code
			.xpect_eq(StatusCode::INTERNAL_SERVER_ERROR);
	}

	/// An error is what it was however many times it was shared.
	#[beet_core::test]
	fn a_shared_error_keeps_its_status() {
		HttpError::new(StatusCode::NOT_FOUND, "nothing here")
			.xmap(CloneError::new)
			.xmap(CloneError::new)
			.xmap(HttpError::from_opaque)
			.status_code
			.xpect_eq(StatusCode::NOT_FOUND);
	}

	/// Who asked is told what they got wrong, and nothing of the source.
	#[beet_core::test]
	async fn a_response_names_no_source() {
		HttpError::bad_request(bevyhow!("no such size").to_string())
			.xmap(Response::from)
			.text()
			.await
			.unwrap()
			.xpect_eq("no such size\n");
	}

	/// An xrpc method's caller is told why and never where.
	#[cfg(feature = "json")]
	#[beet_core::test]
	async fn an_xrpc_failure_names_no_source() {
		let refused =
			HttpError::bad_request(bevyhow!("no such size").to_string());
		HttpError::answer_xrpc(Err(refused.into()))
			.await
			.into_error()
			.await
			.from_xrpc()
			.message
			.xpect_eq("no such size");
	}

	/// What a PDS refuses is told to who asked, as its own status.
	#[cfg(feature = "dag_cbor")]
	#[beet_core::test]
	fn a_refusal_says_why() {
		let error = HttpError::from_opaque(PdsRefusal::unauthorized(
			"HandleNotAvailable",
			"`ada.pds.example` is taken",
		));
		error.status_code.xpect_eq(StatusCode::UNAUTHORIZED);
		error.message.xpect_eq("`ada.pds.example` is taken");
	}

	/// What went wrong in an xrpc method reads the same once a PDS has handed
	/// it on, which keeps no other form.
	#[cfg(feature = "json")]
	#[beet_core::test]
	async fn an_xrpc_failure_says_why() {
		let kept =
			HttpError::answer_xrpc(Response::ok_text("kept").xok()).await;
		kept.text().await.unwrap().xpect_eq("kept");
		for failure in [
			Err(HttpError::new(StatusCode::FORBIDDEN, "not yours").into()),
			Response::status_text(StatusCode::FORBIDDEN, "not yours").xok(),
		] {
			let told = HttpError::answer_xrpc(failure).await.into_error().await;
			told.message
				.clone()
				.xpect_eq(r#"{"error":"Forbidden","message":"not yours"}"#);
			// and as it is where it is told so already
			let again =
				HttpError::answer_xrpc(Response::from(told).xok()).await;
			let told = again.into_error().await;
			told.status_code.xpect_eq(StatusCode::FORBIDDEN);
			told.from_xrpc().message.xpect_contains("not yours");
		}
	}

	/// The http path: a remote client is told nothing of what went wrong, and
	/// the report is logged once, when the last copy of the response drops.
	#[beet_core::test]
	fn an_unclaimed_report_logs_once() {
		let error = HttpError::from_opaque(bevyhow!("disk on fire"));
		error.message.as_str().xpect_eq(HttpError::INTERNAL_MESSAGE);
		TestLog::of(move || {
			let response = Response::from(error.clone());
			drop(error);
			drop(response);
		})
		.matches("Internal Error: disk on fire")
		.count()
		.xpect_eq(1);
	}

	/// The CLI path: the report is claimed exactly once, and a claimed report
	/// logs nothing, since its claimant prints it.
	#[beet_core::test]
	fn a_claimed_report_is_not_logged() {
		TestLog::of(|| {
			let response = Response::from(HttpError::from_opaque(bevyhow!(
				"disk on fire"
			)));
			let report = response.parts.report.clone().unwrap();
			report.claim().unwrap().xpect_starts_with("disk on fire");
			report.claim().xpect_none();
		})
		.xpect_eq("");
	}
}
