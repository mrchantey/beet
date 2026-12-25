//! [`ProviderLack`]: what a sign in needs of an account's provider and it
//! does not have.
use crate::prelude::*;
use beet_core::prelude::*;

/// Why an account's provider cannot sign its user in here, said to them as
/// they typed their handle: any atproto provider may be theirs, and one
/// without what the flow needs is named with what it lacks rather than
/// failing as a request that went wrong.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{provider} cannot sign you in here: it {lack}")]
pub struct ProviderLack {
	/// The provider's host, ie `pds.example`.
	pub provider: SmolStr,
	/// What it lacks, reading on from "it", ie `offers no OAuth sign in`.
	pub lack: SmolStr,
}

impl ProviderLack {
	/// The provider at `url` lacking `lack`.
	pub fn new(url: &str, lack: impl Into<SmolStr>) -> Self {
		Self {
			provider: Self::host(url),
			lack: lack.into(),
		}
	}

	/// The address of the provider a person or a page names, ie
	/// `pds.example`, over https but on this machine.
	///
	/// ## Errors
	/// Errors where `provider` is no address.
	pub(super) fn address(provider: &str) -> Result<SmolStr> {
		let provider = provider.trim().trim_end_matches('/');
		let url = match provider.contains("://") {
			true => Url::parse(provider)?,
			false => {
				let url = Url::parse_absolute(format!("https://{provider}"))?;
				match url.is_loopback() {
					true => Url::parse(format!("http://{provider}"))?,
					false => url,
				}
			}
		};
		if url.host().is_none_or(|host| host.is_empty()) {
			bevybail!("`{provider}` is no address of a provider");
		}
		url.to_string()
			.trim_end_matches('/')
			.xmap(SmolStr::new)
			.xok()
	}

	/// The host of `url`, the whole of one that names none.
	pub(super) fn host(url: &str) -> SmolStr {
		Url::parse(url)
			.ok()
			.and_then(|url| url.authority().map(SmolStr::new))
			.unwrap_or_else(|| url.into())
	}

	/// The provider's answer to `request`, whatever its status.
	///
	/// ## Errors
	/// Errors with a [`ProviderLack`] where a page is told nothing of the
	/// answer, by whether the provider answers at all: a browser says of
	/// both alone that the request failed.
	pub async fn send(request: Request) -> Result<Response> {
		cfg_if! {
			if #[cfg(all(target_arch = "wasm32", feature = "std"))] {
				let url = request.url().to_string();
				let err = match request.send().await {
					Ok(response) => return Ok(response),
					Err(err) => err,
				};
				if !js_runtime::environment().is_browser() {
					return Err(err);
				}
				let path = Url::from(url.as_str()).path_string();
				let lack = match Request::answers_a_page(&url).await {
					true => format!(
						"answers no cross-origin request at `{path}`, which a \
						 sign in from a page makes, so it must allow them"
					),
					false => format!("did not answer at `{path}`"),
				};
				Err(Self::new(&url, lack).into())
			} else {
				request.send().await
			}
		}
	}
}
