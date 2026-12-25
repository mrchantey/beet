//! [`SignInWindow`]: where a runtime with no page to leave signs its user in.
use beet_core::prelude::*;
use std::sync::Arc;

/// Shows a runtime's user their own server in a window of the browser's and
/// answers the address it was left for, ie a browser extension's, whose
/// background has no page to leave and come back to.
///
/// A resource inserted before the runtime opens its user's account
/// ([`UserSignIn::open`](crate::prelude::UserSignIn::open)), which then signs in
/// by it.
#[derive(Clone, Resource)]
pub struct SignInWindow {
	/// The address that ends it, which the client's metadata lists.
	redirect: SmolStr,
	open: Arc<dyn Send + Sync + Fn(String) -> SendBoxedFuture<Result<String>>>,
}

impl core::fmt::Debug for SignInWindow {
	fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
		f.debug_struct("SignInWindow")
			.field("redirect", &self.redirect)
			.finish_non_exhaustive()
	}
}

impl SignInWindow {
	/// A window `open` shows an address in, answering the whole of the first
	/// it goes to beneath `redirect`.
	pub fn new(
		redirect: impl Into<SmolStr>,
		open: impl 'static
		+ Send
		+ Sync
		+ Fn(String) -> SendBoxedFuture<Result<String>>,
	) -> Self {
		Self {
			redirect: redirect.into(),
			open: Arc::new(open),
		}
	}

	/// The address a sign in by it is sent back to.
	pub fn redirect(&self) -> &SmolStr { &self.redirect }

	/// Show `url`, answering where it ended.
	///
	/// ## Errors
	/// Errors where its user closes it first.
	pub async fn open(&self, url: String) -> Result<String> {
		(self.open)(url).await
	}
}
