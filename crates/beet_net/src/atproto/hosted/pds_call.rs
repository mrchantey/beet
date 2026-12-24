//! [`PdsCall`]: one request to a host, and the answers it gives.
use crate::prelude::*;
use beet_core::prelude::*;
use bytes::Bytes;

/// A request to a [`PdsHost`], its body read.
pub(super) struct PdsCall {
	pub parts: RequestParts,
	pub body: Bytes,
}

impl PdsCall {
	/// The bytes of a call that uploads nothing.
	pub const MAX_BODY: usize = 2_000_000;

	/// Read `request`'s body, at most `max` bytes.
	pub async fn read(request: Request, max: usize) -> Result<Self> {
		let (parts, body) = request.into_parts();
		let Ok(body) = body.into_bytes_within(max).await else {
			return Err(PdsRefusal::new(
				"PayloadTooLarge",
				format!("this call takes at most {max} bytes"),
			)
			.with_status(StatusCode::CONTENT_TOO_LARGE)
			.into());
		};
		Self { parts, body }.xok()
	}

	/// The header `name`.
	pub fn header(&self, name: &str) -> Option<&str> {
		self.parts.headers().first_raw(name)
	}

	/// The query parameter `name`.
	pub fn param(&self, name: &str) -> Option<&str> {
		self.parts.get_param(name)
	}

	/// The query parameter `name`, which the call needs.
	pub fn required(&self, name: &str) -> Result<&str> {
		self.param(name)
			.ok_or_else(|| Self::missing(name))
	}

	/// The query parameter `name` as `parse` reads it.
	pub fn parsed<T>(
		&self,
		name: &str,
		parse: impl FnOnce(&str) -> Result<T>,
	) -> Result<Option<T>> {
		self.param(name)
			.map(parse)
			.transpose()
			.map_err(|err| Self::malformed(name, err))
	}

	/// The query parameter `name` as `parse` reads it, which the call needs.
	pub fn need<T>(
		&self,
		name: &str,
		parse: impl FnOnce(&str) -> Result<T>,
	) -> Result<T> {
		self.parsed(name, parse)?
			.ok_or_else(|| Self::missing(name))
	}

	/// Whether the query parameter `name` is `true`.
	pub fn is_set(&self, name: &str) -> bool {
		self.param(name) == Some("true")
	}

	/// The number of items a page holds, `limit` within what one may.
	pub fn limit(&self, default: usize, max: usize) -> Result<usize> {
		self.parsed("limit", |limit| limit.parse::<usize>()?.xok())?
			.unwrap_or(default)
			.clamp(1, max)
			.xok()
	}

	/// The json body.
	pub fn input(&self) -> Result<PdsInput> {
		let text = core::str::from_utf8(&self.body)
			.map_err(|_| PdsRefusal::invalid("the body is not json"))?;
		if text.trim().is_empty() {
			return PdsInput(Value::default()).xok();
		}
		match Value::parse_json(text) {
			Ok(value @ Value::Map(_)) => PdsInput(value).xok(),
			_ => {
				Err(PdsRefusal::invalid("the body is not a json object").into())
			}
		}
	}

	/// The form body, as OAuth sends one.
	pub fn form(&self) -> Result<HashMap<String, String>> {
		serde_urlencoded::from_bytes::<Vec<(String, String)>>(&self.body)
			.map_err(|_| {
				PdsRefusal::new("invalid_request", "the body is not a form")
			})?
			.into_iter()
			.collect::<HashMap<_, _>>()
			.xok()
	}

	fn missing(name: &str) -> BevyError {
		PdsRefusal::invalid(format!("`{name}` is required")).into()
	}

	fn malformed(name: &str, err: BevyError) -> BevyError {
		PdsRefusal::invalid(format!("`{name}` is malformed: {err}")).into()
	}
}

/// The json body of a call.
pub(super) struct PdsInput(pub Value);

impl PdsInput {
	/// The text at `name`.
	pub fn text(&self, name: &str) -> Option<&str> {
		self.0[name].as_str().ok()
	}

	/// The text at `name`, which the call needs.
	pub fn required(&self, name: &str) -> Result<&str> {
		self.text(name).ok_or_else(|| PdsCall::missing(name))
	}

	/// The text at `name` as `parse` reads it, which the call needs.
	pub fn need<T>(
		&self,
		name: &str,
		parse: impl FnOnce(&str) -> Result<T>,
	) -> Result<T> {
		parse(self.required(name)?)
			.map_err(|err| PdsCall::malformed(name, err))
	}

	/// The value at `name` as `parse` reads it, which the call needs.
	pub fn read<T>(
		&self,
		name: &str,
		parse: impl FnOnce(&Value) -> Result<T>,
	) -> Result<T> {
		match &self.0[name] {
			Value::Null => Err(PdsCall::missing(name)),
			value => {
				parse(value).map_err(|err| match PdsRefusal::of(&err) {
					Some(_) => err,
					None => PdsCall::malformed(name, err),
				})
			}
		}
	}

	/// The items of the list at `name`, none for one absent.
	pub fn list(&self, name: &str) -> Result<&[Value]> {
		match &self.0[name] {
			Value::Null => Ok(&[]),
			value => value
				.as_list()
				.map(|list| list.as_slice())
				.map_err(|err| PdsCall::malformed(name, err.into())),
		}
	}
}

/// The answers a host gives.
pub(super) struct PdsAnswer;

impl PdsAnswer {
	/// `value` as json.
	pub fn json(value: Value) -> Response {
		Response::ok_text(value.to_json_string())
			.with_content_type(MediaType::Json)
	}

	/// Nothing but that it was done.
	pub fn done() -> Response { Self::json(value!({})) }

	/// Bytes of `media`, whose type a browser is told to take at its word
	/// and never to run or show.
	pub fn bytes(bytes: impl Into<Body>, media: MediaType) -> Response {
		Response::ok_body(bytes, media)
			.with_header("x-content-type-options", "nosniff")
			.with_header(
				"content-security-policy",
				"default-src 'none'; sandbox",
			)
	}

	/// `response` with each header of `headers`.
	pub fn with_headers(
		response: Response,
		headers: Vec<(&'static str, String)>,
	) -> Response {
		headers
			.into_iter()
			.fold(response, |response, (name, value)| {
				response.with_header(name, &value)
			})
	}

	/// The answer `err` is: a refusal under its own name, a lost race under
	/// the protocol's, and anything else as the request's fault where its
	/// message is safe to say.
	pub fn refusal(err: BevyError) -> Response {
		let (status, name, message, headers) = match PdsRefusal::of(&err) {
			Some(refusal) => (
				refusal.status,
				refusal.name.clone(),
				refusal.message.clone(),
				refusal.headers.clone(),
			),
			None => {
				let conflict = RecordConflict::of(&err).is_some();
				if !conflict {
					debug!("a call to the PDS failed: {err}");
				}
				(
					StatusCode::BAD_REQUEST,
					match conflict {
						true => "InvalidSwap",
						false => "InvalidRequest",
					}
					.into(),
					err.to_string(),
					Vec::new(),
				)
			}
		};
		// an OAuth client reads `error_description`, any other `message`
		headers.into_iter().fold(
			Self::json(value!({
				"error": (name.as_str()),
				"error_description": (message.as_str()),
				"message": (message.as_str()),
			}))
			.with_status(status),
			|response, (name, value)| response.with_header(&name, &value),
		)
	}
}
