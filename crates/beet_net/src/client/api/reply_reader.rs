use crate::prelude::*;
use beet_core::prelude::*;

/// What a reply means, asked of every one, a `200` included, since a vendor
/// may refuse with any status.
pub trait ReplyReader: 'static + Send + Sync {
	/// The refusal a reply is, `None` for an answer. `action` is what
	/// [`ApiClient::send`] was told, for a vendor whose refusal reads the same
	/// for two causes.
	fn read(
		&self,
		action: &str,
		status: StatusCode,
		headers: &HeaderMap,
		body: &[u8],
	) -> Option<ApiFailure>;
}

/// Reads a refusal by its status alone, what a vendor's own reader falls back
/// to:
///
/// | Status | Kind |
/// |---|---|
/// | 400, 422 | [`Invalid`](ApiFailureKind::Invalid) |
/// | 401 | [`Unauthorized`](ApiFailureKind::Unauthorized) |
/// | 403 | [`Forbidden`](ApiFailureKind::Forbidden) |
/// | 404, 410 | [`NotFound`](ApiFailureKind::NotFound) |
/// | 409, 412 | [`Conflict`](ApiFailureKind::Conflict) |
/// | 429 | [`Throttled`](ApiFailureKind::Throttled), with its `Retry-After` |
/// | 5xx | [`Unavailable`](ApiFailureKind::Unavailable), with its `Retry-After` |
/// | 2xx, 304 | an answer |
/// | any other | [`Unknown`](ApiFailureKind::Unknown) |
#[derive(Debug, Default, Clone, Copy)]
pub struct StatusReader;

impl ReplyReader for StatusReader {
	fn read(
		&self,
		_action: &str,
		status: StatusCode,
		headers: &HeaderMap,
		_body: &[u8],
	) -> Option<ApiFailure> {
		let kind = match status.as_u16() {
			200..=299 | 304 => return None,
			400 | 422 => ApiFailureKind::Invalid,
			401 => ApiFailureKind::Unauthorized,
			403 => ApiFailureKind::Forbidden,
			404 | 410 => ApiFailureKind::NotFound,
			409 | 412 => ApiFailureKind::Conflict,
			429 => ApiFailureKind::Throttled,
			500..=599 => ApiFailureKind::Unavailable,
			_ => ApiFailureKind::Unknown,
		};
		ApiFailure {
			status: status.as_u16(),
			retry_at: match kind {
				ApiFailureKind::Throttled | ApiFailureKind::Unavailable => {
					ApiFailure::retry_after(headers)
				}
				_ => None,
			},
			..ApiFailure::new(kind, status.message())
		}
		.xsome()
	}
}

#[cfg(test)]
mod test {
	use super::*;

	/// Each status reads as the kind its table names, and only a wait is
	/// taken from `Retry-After`.
	#[beet_core::test]
	fn reads_by_status() {
		let mut headers = HeaderMap::new();
		headers.set_raw("Retry-After", "30");
		let read = |status: u16| {
			StatusReader.read("list", StatusCode::new(status), &headers, b"")
		};
		read(200).xpect_none();
		read(204).xpect_none();
		read(304).xpect_none();
		for (status, kind) in [
			(302, ApiFailureKind::Unknown),
			(400, ApiFailureKind::Invalid),
			(401, ApiFailureKind::Unauthorized),
			(403, ApiFailureKind::Forbidden),
			(410, ApiFailureKind::NotFound),
			(412, ApiFailureKind::Conflict),
			(418, ApiFailureKind::Unknown),
			(422, ApiFailureKind::Invalid),
		] {
			let failure = read(status).unwrap();
			(failure.kind, failure.retry_at).xpect_eq((kind, None));
		}
		let wait = read(429).unwrap().retry_at.unwrap().millis()
			- Timestamp::now().millis();
		(28_000..=30_000).contains(&wait).xpect_true();
		read(503)
			.unwrap()
			.kind
			.xpect_eq(ApiFailureKind::Unavailable);
	}

	/// A `Retry-After` may be a date.
	#[beet_core::test]
	fn reads_a_retry_date() {
		let mut headers = HeaderMap::new();
		headers.set_raw("retry-after", "Fri, 31 Dec 1999 23:59:59 GMT");
		ApiFailure::retry_after(&headers)
			.unwrap()
			.format_iso8601_secs()
			.xpect_contains("1999-12-31");
	}
}
