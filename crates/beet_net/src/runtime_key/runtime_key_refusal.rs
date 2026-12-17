//! [`RuntimeKeyRefusal`]: why a mount refused a request its runtime key did
//! not verify.
use crate::prelude::*;
use beet_core::prelude::*;

/// Why a mount refused a request its runtime key did not verify, answered
/// `401` with `Accept-Signature` advertising the profile and this as json
/// ([`into_response`](Self::into_response)), which a client reads back typed
/// ([`from_response`](Self::from_response)). Each names the declaration it
/// checked against (its label and where its ring is read, `key`) and the
/// fix, and none names a value.
#[derive(
	Debug, Clone, PartialEq, Eq, thiserror::Error, Serialize, Deserialize,
)]
#[serde(tag = "refusal", rename_all = "snake_case")]
pub enum RuntimeKeyRefusal {
	/// The mount holds no key to verify with.
	#[error("no runtime key verifies this mount: {why}")]
	NoKey {
		/// Why, naming the declaration to add or the deploy to run.
		why: SmolStr,
	},
	/// No signature carries the runtime key's tag.
	#[error(
		"the request carries no signature tagged `{}`: send it through a \
		 client holding {key}, ie a `TableWireClient` over http",
		RuntimeKeySignature::TAG
	)]
	Unsigned {
		/// The declaration checked against.
		key: SmolStr,
	},
	/// A signature carries the tag but cannot be read.
	#[error(
		"the runtime key signature is malformed ({why}), checked against {key}"
	)]
	Malformed {
		/// The declaration checked against.
		key: SmolStr,
		/// What is wrong with it.
		why: SmolStr,
	},
	/// A signature covers other components than the profile's.
	#[error(
		"the runtime key signature covers other components than exactly \
		 {}, checked against {key}",
		RuntimeKeySignature::COMPONENTS_LIST
	)]
	OtherComponents {
		/// The declaration checked against.
		key: SmolStr,
	},
	/// A signature's `created` is outside the window either side of the
	/// request's [`Arrival`].
	#[error(
		"the runtime key signature was created {skew}s from the request's \
		 arrival, at most {}s either side: check both clocks, checked \
		 against {key}",
		RuntimeKeySignature::WINDOW_SECS
	)]
	Stale {
		/// The declaration checked against.
		key: SmolStr,
		/// The signature's `created` less the request's arrival, in seconds.
		skew: i64,
	},
	/// The request waited longer than the hold between its [`Arrival`] and
	/// its verification, ie queued behind a stalled exchange.
	#[error(
		"the request waited {waited}s between arriving and its runtime key \
		 signature's check, at most {}s: the mount stalled, so sign it afresh \
		 and resend, checked against {key}",
		RuntimeKeySignature::HOLD_SECS
	)]
	Held {
		/// The declaration checked against.
		key: SmolStr,
		/// How long the request waited, in seconds.
		waited: i64,
	},
	/// A signature's `nonce` was already used within the window.
	#[error(
		"the runtime key signature's nonce was already used: a request is \
		 signed afresh for every attempt, checked against {key}"
	)]
	Replayed {
		/// The declaration checked against.
		key: SmolStr,
	},
	/// A signature names a key the verifier's ring does not hold.
	#[error(
		"the runtime key signature names key `{key_id}`, which {key} does not \
		 hold (it holds {held}): deploy the stack so both runtimes hold its \
		 ring, or locally set the same record in both launches"
	)]
	UnknownKey {
		/// The declaration checked against.
		key: SmolStr,
		/// The key the signature names.
		key_id: SmolStr,
		/// The keys the verifier holds, comma separated.
		held: SmolStr,
	},
	/// The body is not the one the signed `content-digest` covers.
	#[error(
		"the body is not the one the runtime key signature's \
		 `content-digest` covers, checked against {key}"
	)]
	DigestMismatch {
		/// The declaration checked against.
		key: SmolStr,
	},
	/// The signature does not verify: the request changed after signing.
	#[error(
		"the runtime key signature does not verify under key `{key_id}` of \
		 {key}: the request's method, host, path, query or digest changed \
		 after it was signed"
	)]
	Mismatch {
		/// The declaration checked against.
		key: SmolStr,
		/// The key the signature names.
		key_id: SmolStr,
	},
}

impl RuntimeKeyRefusal {
	/// The refusal as a mount answers it: `401`, `Accept-Signature`
	/// advertising the profile, and this as json.
	pub fn into_response(&self) -> Response {
		let mut response = match Response::with_json(self) {
			Ok(response) => response,
			// a refusal is plain strings, so this is never taken
			Err(err) => Response::from(err),
		}
		.with_status(StatusCode::UNAUTHORIZED);
		if let Ok(accept) = RuntimeKeySignature::accept() {
			response
				.headers_mut()
				.set_raw(HttpSignature::ACCEPT, accept);
		}
		response
	}

	/// The refusal `response` carries, `None` when it is not one: another
	/// status, or a `401` from something else.
	pub async fn from_response(response: Response) -> Option<Self> {
		if response.status() != StatusCode::UNAUTHORIZED {
			return None;
		}
		response.json::<Self>().await.ok()
	}
}
