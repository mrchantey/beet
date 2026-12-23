use crate::prelude::*;
use base64::Engine;
use beet_core::prelude::*;

/// Signs with a stored key, read as each request is sent so that a key rolled
/// in its store is the next one used.
#[derive(Debug, Clone)]
pub struct KeyAuth {
	/// Where the key is kept.
	pub secret: StoredSecret,
	/// Where a request carries it.
	pub placement: KeyPlacement,
}

impl RequestAuth for KeyAuth {
	fn authorize(&self, request: Request) -> SendBoxedFuture<Result<Request>> {
		let this = self.clone();
		Box::pin(async move {
			let Some(key) = this.secret.get().await? else {
				bevybail!("{} holds no key", this.secret.describe());
			};
			this.placement.place(request, key.expose())
		})
	}
}

/// Where a request carries its key or access token.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyPlacement {
	/// `Authorization: Bearer <key>`.
	Bearer,
	/// A header holding `before`, the key and `after`, ie `authorization` with
	/// `Bot ` before, or `x-api-key` with neither.
	Header {
		/// The header's name.
		name: SmolStr,
		/// What comes before the key.
		before: SmolStr,
		/// What comes after it.
		after: SmolStr,
	},
	/// The username of HTTP Basic, its password empty.
	BasicUsername,
	/// The password of HTTP Basic beside a username that is no secret.
	BasicPassword {
		/// The username.
		username: SmolStr,
	},
	/// `username:password` as one secret, sent as HTTP Basic.
	BasicPair,
	/// A path segment between the client's base and the request's path,
	/// `before` then the key, ie Telegram's `/bot<key>/getMe`. The first
	/// segment of a request no [`ApiClient`] sent.
	Path {
		/// What comes before the key in its segment.
		before: SmolStr,
	},
}

/// How many path segments of a request are its client's base, never sent.
#[derive(Clone, Copy)]
pub(super) struct BaseSegments(pub usize);

impl KeyPlacement {
	/// `request` carrying `key`, trimmed, since a pasted key ends in a line
	/// break as often as not.
	pub fn place(&self, mut request: Request, key: &str) -> Result<Request> {
		let key = key.trim();
		if key.is_empty() || key.contains(char::is_control) {
			bevybail!("a key is one line of text, and this is not");
		}
		#[cfg(feature = "json")]
		request
			.extensions
			.insert(super::api::SentCredential(key.into()));
		let basic = |pair: String| {
			format!(
				"Basic {}",
				base64::engine::general_purpose::STANDARD.encode(pair)
			)
		};
		let (name, value) = match self {
			Self::Bearer => ("authorization", format!("Bearer {key}")),
			Self::Header {
				name,
				before,
				after,
			} => (name.as_str(), format!("{before}{key}{after}")),
			Self::BasicUsername => ("authorization", basic(format!("{key}:"))),
			Self::BasicPassword { username } => {
				("authorization", basic(format!("{username}:{key}")))
			}
			Self::BasicPair => ("authorization", basic(key.into())),
			Self::Path { before } => {
				let base = request
					.extensions
					.get::<BaseSegments>()
					.map(|base| base.0)
					.unwrap_or_default();
				let path = request.url_mut().path_mut();
				path.insert(
					base.min(path.len()),
					format!("{before}{key}").into(),
				);
				return request.xok();
			}
		};
		request.headers_mut().remove_raw(name);
		request.with_header_raw(name, &value).xok()
	}
}

#[cfg(test)]
mod test {
	use super::*;

	async fn authorized(placement: KeyPlacement, key: &str) -> Request {
		let label = SecretRef::new("KEY");
		KeyAuth {
			secret: StoredSecret::new(
				SecretStore::new(
					MemorySecretStore::default()
						.with_value(&label, &SecretValue::new(key)),
				),
				label,
			),
			placement,
		}
		.authorize(Request::get("https://api.beet.example/getMe"))
		.await
		.unwrap()
	}

	/// Each placement writes its key where a vendor reads it.
	#[beet_core::test]
	async fn places_a_key() {
		for (placement, header, value) in [
			(KeyPlacement::Bearer, "authorization", "Bearer user:pass"),
			(
				KeyPlacement::Header {
					name: "X-Api-Key".into(),
					before: "key=".into(),
					after: ";".into(),
				},
				"x-api-key",
				"key=user:pass;",
			),
			// `user:pass:`
			(
				KeyPlacement::BasicUsername,
				"authorization",
				"Basic dXNlcjpwYXNzOg==",
			),
			// `beet:user:pass`
			(
				KeyPlacement::BasicPassword {
					username: "beet".into(),
				},
				"authorization",
				"Basic YmVldDp1c2VyOnBhc3M=",
			),
			(
				KeyPlacement::BasicPair,
				"authorization",
				"Basic dXNlcjpwYXNz",
			),
		] {
			authorized(placement, "user:pass\n")
				.await
				.headers()
				.first_raw(header)
				.xpect_eq(Some(value));
		}
		authorized(
			KeyPlacement::Path {
				before: "bot".into(),
			},
			"7:abc",
		)
		.await
		.url()
		.to_string()
		.xpect_eq("https://api.beet.example/bot7:abc/getMe");
	}

	/// A store holding none names itself, and a key of two lines is refused
	/// without being quoted.
	#[beet_core::test]
	async fn refuses_what_is_no_key() {
		KeyAuth {
			secret: StoredSecret::new(
				SecretStore::new(MemorySecretStore::default()),
				SecretRef::new("KEY"),
			),
			placement: KeyPlacement::Bearer,
		}
		.authorize(Request::get("/"))
		.await
		.unwrap_err()
		.to_string()
		.xpect_contains("memory#KEY");
		KeyPlacement::Bearer
			.place(Request::get("/"), "hunter\r\nx-evil: 2")
			.unwrap_err()
			.to_string()
			.xnot()
			.xpect_contains("hunter");
	}
}
