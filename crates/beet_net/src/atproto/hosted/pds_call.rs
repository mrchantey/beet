//! [`PdsCall`]: one request to a host, and the answers it gives.
use super::pds_host::*;
use crate::prelude::*;
use beet_core::prelude::*;
use bytes::Bytes;
use std::sync::Mutex;

/// A request to a [`PdsHost`].
pub(super) struct PdsCall {
	pub parts: RequestParts,
	/// The body, empty where the call brings an archive or a file.
	pub body: Bytes,
	/// The body of one that does, unread until its caller is known.
	unread: Mutex<Option<Body>>,
}

impl PdsCall {
	/// The bytes of a call that uploads nothing.
	pub const MAX_BODY: usize = 2_000_000;

	/// The bytes of a form, as OAuth sends one.
	pub const MAX_FORM: usize = 32_000;
	/// How long a call's body may take to arrive.
	const BODY_TIMEOUT: Duration = Duration::from_secs(10);
	/// How long an archive or a file may.
	const ARCHIVE_TIMEOUT: Duration = Duration::from_mins(10);

	/// Read `request`'s body, at most `max` bytes.
	pub async fn read(request: Request, max: usize) -> Result<Self> {
		let (parts, body) = request.into_parts();
		Self {
			parts,
			body: Self::read_body(body, max, Self::BODY_TIMEOUT).await?,
			unread: default(),
		}
		.xok()
	}

	/// `request` with its body left for [`archive`](Self::archive), so a
	/// stranger's is never held.
	pub fn unread(request: Request) -> Self {
		let (parts, body) = request.into_parts();
		Self {
			parts,
			body: default(),
			unread: Mutex::new(Some(body)),
		}
	}

	/// The archive or file the call brings, at most `max` bytes, read once
	/// its caller is known to be let bring one.
	pub async fn archive(&self, max: usize) -> Result<Bytes> {
		let unread = lock(&self.unread).take();
		match unread {
			Some(body) => {
				Self::read_body(body, max, Self::ARCHIVE_TIMEOUT).await
			}
			None => self.body.clone().xok(),
		}
	}

	/// Hand the file the call brings to `store` as it arrives, at most `max`
	/// bytes, once its caller is known to be let bring one.
	pub async fn upload<T, Fut>(
		&self,
		max: u64,
		store: impl FnOnce(Body) -> Fut,
	) -> Result<T>
	where
		Fut: Future<Output = Result<T>>,
	{
		let too_large = move || -> BevyError {
			PdsRefusal::new(
				"BlobTooLarge",
				format!("a file here is at most {max} bytes"),
			)
			.with_status(StatusCode::CONTENT_TOO_LARGE)
			.into()
		};
		// one that says so is refused before any of it is read
		if self
			.header("content-length")
			.and_then(|length| length.parse::<u64>().ok())
			.is_some_and(|length| length > max)
		{
			return Err(too_large());
		}
		let unread = lock(&self.unread).take();
		let body = match unread {
			Some(Body::Stream(body)) => {
				let mut arrived = 0;
				Body::stream(body.map(move |chunk| {
					let chunk = chunk?;
					arrived += chunk.len() as u64;
					match arrived > max {
						true => Err(too_large()),
						false => Ok(chunk),
					}
				}))
			}
			Some(body) => body,
			None => self.body.clone().into(),
		};
		async_ext::timeout(Self::ARCHIVE_TIMEOUT, store(body))
			.await
			.map_err(|_| Self::too_slow(Self::ARCHIVE_TIMEOUT))?
	}

	async fn read_body(
		body: Body,
		max: usize,
		timeout: Duration,
	) -> Result<Bytes> {
		async_ext::timeout(timeout, body.into_bytes_within(max))
			.await
			.map_err(|_| Self::too_slow(timeout))?
			.map_err(|_| {
				PdsRefusal::new(
					"PayloadTooLarge",
					format!("this call takes at most {max} bytes"),
				)
				.with_status(StatusCode::CONTENT_TOO_LARGE)
				.into()
			})
	}

	fn too_slow(timeout: Duration) -> BevyError {
		PdsRefusal::new(
			"RequestTimeout",
			format!("the body did not arrive within {timeout:?}"),
		)
		.with_status(StatusCode::REQUEST_TIMEOUT)
		.into()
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
		self.param(name).ok_or_else(|| Self::missing(name))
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
		self.parsed(name, parse)?.ok_or_else(|| Self::missing(name))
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
	/// The whole body as a `T`.
	pub fn whole<T: DeserializeOwned>(&self) -> Result<T> {
		self.0.clone().into_serde().map_err(|err| {
			PdsRefusal::invalid(format!("the body is malformed: {err}")).into()
		})
	}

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
		parse(self.required(name)?).map_err(|err| PdsCall::malformed(name, err))
	}

	/// The value at `name` as `parse` reads it, which the call needs.
	pub fn read<T>(
		&self,
		name: &str,
		parse: impl FnOnce(&Value) -> Result<T>,
	) -> Result<T> {
		match &self.0[name] {
			Value::Null => Err(PdsCall::missing(name)),
			value => parse(value).map_err(|err| match PdsRefusal::of(&err) {
				Some(_) => err,
				None => PdsCall::malformed(name, err),
			}),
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
	/// and never to run or show, a script's among them answered as plain bytes:
	/// a page of this origin may name it, whatever policy these arrive with.
	pub fn bytes(bytes: impl Into<Body>, media: MediaType) -> Response {
		Response::ok_body(bytes, media)
			.without_script()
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

	/// The answer `err` is: a refusal under its own name, a lost race and a
	/// missing file under the protocol's, and anything else as the request's
	/// fault, in its own words.
	pub fn refusal(err: BevyError) -> Response {
		let (status, name, message, headers) = match PdsRefusal::of(&err) {
			Some(refusal) => (
				refusal.status,
				refusal.name.clone(),
				refusal.message.clone(),
				refusal.headers.clone(),
			),
			None => {
				let name = if RecordConflict::of(&err).is_some() {
					"InvalidSwap"
				} else if RecordBlobMissing::of(&err).is_some() {
					"BlobNotFound"
				} else {
					debug!("a call to the PDS failed: {err}");
					"InvalidRequest"
				};
				(
					StatusCode::BAD_REQUEST,
					name.into(),
					BevyhowError::unlocated(&err.to_string()),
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

#[cfg(test)]
mod test {
	use super::*;

	/// Bytes uploaded as a script are none to a page of the host's origin.
	#[beet_core::test]
	fn answers_no_script() {
		let media = |name: &str| {
			PdsAnswer::bytes("run()", MediaType::from_content_type(name))
				.headers
				.get::<header::ContentType>()
				.unwrap()
				.unwrap()
		};
		media("text/javascript").xpect_eq(MediaType::Bytes);
		media("application/javascript").xpect_eq(MediaType::Bytes);
		// a browser reads a type in any case, and the last of a list
		media("Text/JavaScript").xpect_eq(MediaType::Bytes);
		media("farm/plan, text/ecmascript").xpect_eq(MediaType::Bytes);
		media("image/png").xpect_eq(MediaType::Png);
	}
}
