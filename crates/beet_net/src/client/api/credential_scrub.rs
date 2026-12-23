use super::*;
use crate::prelude::*;
use beet_core::prelude::*;

/// The credential a request was sent with, as a value beside it that never
/// goes on the wire: what a placement that writes it encoded or inside a
/// longer segment leaves for [`CredentialScrub`] to know it by.
#[derive(Clone)]
pub(crate) struct SentCredential(pub SmolStr);

/// Everything secret about one authorized request, removed from whatever its
/// failure says: a vendor may echo a key it refuses, and a transport the url
/// it could not reach.
pub(super) struct CredentialScrub(Vec<String>);

impl CredentialScrub {
	/// What stands in for a credential.
	const REDACTED: &'static str = "[redacted]";
	/// The shortest text taken for a credential, a shorter one being a word a
	/// message may hold for reasons of its own.
	const MIN_LEN: usize = 6;

	/// What `authorized` carries that `plain`, the same request before it was
	/// authorized, does not, and `secrets`.
	pub fn new(
		plain: &RequestParts,
		authorized: &Request,
		secrets: &[SmolStr],
	) -> Self {
		let mut found = secrets
			.iter()
			.map(|secret| secret.to_string())
			.collect::<Vec<_>>();
		if let Some(SentCredential(credential)) = authorized.extensions.get() {
			found.push(credential.to_string());
			// a pair's halves, either of which may be echoed alone
			found.extend(credential.split(':').map(ToString::to_string));
		}
		for (name, values) in authorized.headers().iter_all() {
			let before = plain.headers().get_raw(name);
			for value in values {
				if before.is_some_and(|before| before.contains(value)) {
					continue;
				}
				// the credential after its scheme, ie `Bearer`
				found.extend(value.rsplit(' ').next().map(ToString::to_string));
				found.push(value.clone());
			}
		}
		found.extend(
			authorized
				.path()
				.iter()
				.filter(|segment| !plain.path().contains(segment))
				.map(ToString::to_string),
		);
		found.extend(
			authorized
				.url()
				.params()
				.iter()
				.filter(|entry| {
					!plain.url().params().iter().any(|other| other == *entry)
				})
				.filter_map(|entry| match &entry.input {
					ParamInput::Text(text) => Some(text.to_string()),
					_ => None,
				}),
		);
		let encoded = found
			.iter()
			.flat_map(|text| Self::encoded(text))
			.collect::<Vec<_>>();
		found.extend(encoded);
		found.retain(|text| text.len() >= Self::MIN_LEN);
		// the longest first, so a part never leaves the rest of a whole
		found.sort_by_key(|text| core::cmp::Reverse(text.len()));
		found.dedup();
		Self(found)
	}

	/// `text` as a url's path and as a form or a query write it.
	fn encoded(text: &str) -> [String; 2] {
		[
			Url::default().push(text).path_string(),
			serde_urlencoded::to_string([("", text)])
				.unwrap_or_default()
				.trim_start_matches('=')
				.to_string(),
		]
	}

	/// `failure` with nothing secret in it.
	pub fn failure(&self, failure: ApiFailure) -> ApiFailure {
		ApiFailure {
			code: self.text(&failure.code).into(),
			message: self.text(&failure.message),
			field: failure.field.map(|field| self.text(&field).into()),
			..failure
		}
	}

	/// What a transport's error says, without its url.
	pub fn transport(&self, err: &BevyError) -> String {
		self.text(&err.to_string())
			.split_whitespace()
			.filter(|word| !word.contains("://"))
			.collect::<Vec<_>>()
			.join(" ")
	}

	/// `text` with nothing secret in it.
	pub fn text(&self, text: &str) -> String {
		self.0.iter().fold(text.to_string(), |text, secret| {
			text.replace(secret, Self::REDACTED)
		})
	}
}
