//! [`Operator`]: the person running this process, proven for a request.
use crate::prelude::*;
use beet_core::prelude::*;

/// Marks a request as made by the person running this process, whoever may
/// also be signed in to it: what a route acting as them requires, ie one
/// starting a program.
///
/// Stamped into a request's [`extensions`](Request::extensions) by whoever
/// proved it, the command line for the request it was typed as and a login
/// for the browser holding it, so it is the process's own word and never sent
/// or forged. A request nobody vouched for carries none and is refused,
/// where one built in process is no exception.
///
/// ## Example
///
/// ```
/// # use beet_core::prelude::*;
/// # use beet_net::prelude::*;
/// Operator::assert(&Request::get("start")).unwrap_err();
/// Operator::assert(&Operator::stamp(Request::get("start"))).unwrap();
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Operator;

impl Operator {
	/// `request` as the operator's.
	pub fn stamp(mut request: Request) -> Request {
		request.extensions.insert(Self);
		request
	}

	/// Whether `request` is the operator's.
	pub fn sent(request: &Request) -> bool {
		request.extensions.get::<Self>().is_some()
	}

	/// Refuse `request` unless it is the operator's.
	///
	/// ## Errors
	///
	/// Errors with a `401` [`HttpError`].
	pub fn assert(request: &Request) -> Result {
		match Self::sent(request) {
			true => OK,
			false => Err(HttpError::new(
				StatusCode::UNAUTHORIZED,
				"only the person running this may ask it, and this request \
				 does not say it is theirs",
			)
			.into()),
		}
	}
}
